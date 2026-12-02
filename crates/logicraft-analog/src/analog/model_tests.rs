use super::NonlinearReduction::{DeferredNewton, Diode};
use super::{Integration, Part, Solver, exact::StoragePlan};
use crate::circuit::{Circuit, Kind, Node, Point};
use crate::format::CircuitDocument as _;
use std::f64::consts::TAU;

const GND: Point = Point(0, 120);
const INPUT: Point = Point(0, 0);
const OUTPUT: Point = Point(120, 0);

fn component(part: Part, pins: &[Point]) -> Node {
    let mut node = Node::new(Kind::Analog(part), INPUT, "");
    node.analog.set_geometry(part, pins);
    node
}

fn valued(part: Part, pins: &[Point], value: f64) -> Node {
    let mut node = component(part, pins);
    node.analog.set_value(part, value);
    node
}

fn rail(point: Point, value: f64) -> Node {
    valued(Part::DcRail, &[point], value)
}

fn circuit(parts: Vec<Node>) -> Circuit {
    let mut circuit = Circuit::analog_circuit();
    circuit.nodes = parts;
    circuit.nodes.push(component(Part::Ground, &[GND]));
    circuit
}

fn solve(circuit: &Circuit) -> Solver {
    Solver::new(circuit, circuit.analog.unwrap())
}

fn step(solver: &mut Solver) -> super::Sample {
    assert!(solver.advance(), "{:?}", solver.sample().error);
    solver.sample_with_flow(true)
}

fn near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() < tolerance,
        "{actual} vs {expected}"
    );
}

#[test]
fn additional_sources_generate_their_reference_waveforms() {
    let mut solver = solve(&circuit(vec![
        component(Part::Clock, &[INPUT]),
        component(Part::Am, &[Point(80, 0)]),
        component(Part::Fm, &[Point(160, 0)]),
        component(Part::Antenna, &[Point(240, 0)]),
        component(Part::Noise, &[Point(320, 0)]),
        component(Part::Noise, &[Point(400, 0)]),
        component(Part::AnalogOutput, &[INPUT]),
    ]));
    let initial = step(&mut solver);
    near(initial.voltage(INPUT).unwrap(), 5.0, 1e-12);
    near(initial.voltage(Point(80, 0)).unwrap(), 0.0, 1e-12);
    near(initial.voltage(Point(160, 0)).unwrap(), 0.0, 1e-12);
    near(initial.voltage(Point(240, 0)).unwrap(), 0.0, 1e-12);
    let dt = initial.time;
    let next = step(&mut solver);
    let t = TAU * dt;
    near(
        next.voltage(Point(80, 0)).unwrap(),
        2.5 * (1.0 + (t * 40.0).sin()) * (t * 1000.0).sin(),
        1e-13,
    );
    near(
        next.voltage(Point(160, 0)).unwrap(),
        5.0 * (t * (800.0 + 200.0 * (t * 40.0).sin())).sin(),
        1e-13,
    );
    let stations = [(3000.0, 12.0), (2710.0, 13.0), (2433.0, 14.0)];
    let antenna = stations
        .into_iter()
        .map(|(f, m)| (t * f).sin() * (1.3 + (t * m).sin()))
        .sum::<f64>()
        + (t * 2200.0).sin();
    near(next.voltage(Point(240, 0)).unwrap(), 3.0 * antenna, 1e-13);
    let noise = next.voltage(Point(320, 0)).unwrap();
    assert!((-5.0..=5.0).contains(&noise));
    assert_ne!(noise, initial.voltage(Point(320, 0)).unwrap());
    assert_ne!(noise, next.voltage(Point(400, 0)).unwrap());
    for _ in 0..1000 {
        assert!(solver.advance());
    }
    near(solver.sample().voltage(INPUT).unwrap(), 0.0, 1e-12);
}

#[test]
fn battery_discharge_includes_terminal_resistance_and_charge() {
    let mut battery = valued(Part::Battery, &[INPUT, GND], 1e-6);
    battery.analog.set_extra(Part::Battery, 2, 1e-7);
    let circuit = circuit(vec![battery, valued(Part::Resistor, &[INPUT, GND], 1.0)]);
    let mut solver = solve(&circuit);
    let start = step(&mut solver);
    assert!((4.0..4.2).contains(&start.voltage(INPUT).unwrap()));
    near(
        start.currents[0].unwrap(),
        -start.voltage(INPUT).unwrap(),
        1e-12,
    );
    for _ in 0..100 {
        assert!(solver.advance());
    }
    assert!(solver.sample().voltage(INPUT).unwrap() < start.voltage(INPUT).unwrap());
}

#[test]
fn protective_and_thermal_devices_follow_time_and_thresholds() {
    let mut polar = solve(&circuit(vec![
        rail(INPUT, -2.0),
        component(Part::PolarCapacitor, &[INPUT, GND]),
    ]));
    assert!(!polar.advance());
    assert!(polar.sample().error.unwrap().contains("reverse voltage"));
    let mut fuse = valued(Part::Fuse, &[INPUT, GND], 1.0);
    fuse.analog.set_extra(Part::Fuse, 0, 1e-5);
    let mut gap = valued(Part::SparkGap, &[INPUT, GND], 1.0);
    gap.analog.set_extra(Part::SparkGap, 0, 200.0);
    let mut solver = solve(&circuit(vec![
        rail(INPUT, 5.0),
        fuse,
        gap,
        component(Part::Lamp, &[INPUT, GND]),
        component(Part::Memristor, &[INPUT, GND]),
    ]));
    let before = step(&mut solver);
    near(before.currents[1].unwrap(), 5.0, 1e-12);
    near(before.currents[2].unwrap(), 5e-9, 1e-12);
    near(before.currents[4].unwrap(), 5.0 / 16000.0, 1e-12);
    let triggered = step(&mut solver);
    near(triggered.currents[1].unwrap(), 5e-9, 1e-12);
    near(triggered.currents[2].unwrap(), 0.025, 1e-12);
    assert_eq!(triggered.switches[1], Some(1));
    assert_eq!(triggered.switches[2], Some(1));
    for _ in 0..500 {
        assert!(solver.advance());
    }
    let after = solver.sample();
    assert!(after.currents[3].unwrap() < before.currents[3].unwrap());
    assert!(after.currents[4].unwrap() > before.currents[4].unwrap());
}

#[test]
fn coupled_ports_conserve_current_and_set_output_signs() {
    for (part, expected) in [(Part::Gyrator, 5.0), (Part::Transformer, 9.99)] {
        let mut device = component(part, &[INPUT, GND, OUTPUT, GND]);
        if part == Part::Transformer {
            device.analog.set_extra(part, 0, 2.0);
        }
        let mut nodes = vec![rail(INPUT, 5.0), device];
        if part == Part::Gyrator {
            nodes.push(valued(Part::Resistor, &[OUTPUT, GND], 1000.0));
        }
        let mut solver = solve(&circuit(nodes));
        let sample = step(&mut solver);
        near(sample.voltage(OUTPUT).unwrap(), expected, 1e-11);
        let current = sample.pin_currents[1];
        near(current[0] + current[1], 0.0, 1e-12);
        near(current[2] + current[3], 0.0, 1e-12);
    }
}

#[test]
fn hybrid_transformer_uses_both_winding_voltages_and_preserves_history() {
    let mut transformer = valued(Part::Transformer, &[INPUT, GND, OUTPUT, GND], 2e-6);
    transformer.analog.set_extra(Part::Transformer, 1, 0.5);
    let load = valued(Part::Resistor, &[OUTPUT, GND], 1.0);
    let feed = Point(-120, 0);
    let primary = valued(Part::Resistor, &[feed, INPUT], 1.0);
    let mut circuit = circuit(vec![rail(feed, 5.0), primary, transformer, load]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    for index in 0..32 {
        if index == 3 {
            solver = solver.after_switch(&circuit);
        }
        let sample = step(&mut solver);
        assert!(solver.exact.is_some());
        let common = -2.5 * (-sample.time / 3e-6).exp_m1();
        let differential = -2.5 * (-sample.time / 1e-6).exp_m1();
        near(sample.pin_currents[2][0], common + differential, 1e-13);
        near(sample.pin_currents[2][2], common - differential, 1e-13);
        near(
            sample.voltage(OUTPUT).unwrap(),
            differential - common,
            1e-13,
        );
        near(sample.currents[0].unwrap(), -(common + differential), 1e-13);
    }
}

#[test]
fn hybrid_center_tapped_transformer_recovers_three_winding_currents() {
    let low = Point(220, 80);
    let voltages = [1.5, 0.7, -0.2];
    let mut transformer = valued(
        Part::TappedTransformer,
        &[INPUT, GND, OUTPUT, GND, low],
        2e-3,
    );
    transformer
        .analog
        .set_extra(Part::TappedTransformer, 0, 2.0);
    transformer
        .analog
        .set_extra(Part::TappedTransformer, 1, 0.4);
    let mut circuit = circuit(vec![
        rail(INPUT, voltages[0]),
        rail(OUTPUT, voltages[1]),
        rail(low, -voltages[2]),
        transformer,
    ]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    let average = voltages.iter().sum::<f64>() / 3.0;
    for _ in 0..32 {
        let sample = step(&mut solver);
        assert!(solver.exact.is_some());
        let expected = voltages.map(|voltage| {
            sample.time * (average / (2e-3 * 1.8) + (voltage - average) / (2e-3 * 0.6))
        });
        let pins = sample.pin_currents[3];
        near(pins[0], expected[0], 1e-14);
        near(pins[2], expected[1], 1e-14);
        near(pins[3], expected[2] - expected[1], 1e-14);
        near(pins[4], -expected[2], 1e-14);
    }
}

#[test]
fn hybrid_gyrator_drives_a_constant_capacitor_current() {
    let mut circuit = circuit(vec![
        rail(INPUT, 2.0),
        valued(Part::Gyrator, &[INPUT, GND, OUTPUT, GND], 1000.0),
        valued(Part::Capacitor, &[OUTPUT, GND], 1.0),
    ]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    for _ in 0..32 {
        let sample = step(&mut solver);
        assert!(solver.exact.is_some());
        near(sample.voltage(OUTPUT).unwrap(), sample.time * 2e3, 1e-14);
        near(sample.currents[2].unwrap(), 0.002, 1e-14);
    }
}

#[test]
fn hybrid_open_transformer_secondary_has_induced_voltage_and_zero_current() {
    let mut transformer = valued(Part::Transformer, &[INPUT, GND, OUTPUT, GND], 2e-6);
    transformer.analog.set_extra(Part::Transformer, 0, 2.0);
    transformer.analog.set_extra(Part::Transformer, 1, 0.5);
    let switch = valued(Part::Switch, &[OUTPUT, GND], 1.0);
    let mut circuit = circuit(vec![rail(INPUT, 5.0), transformer, switch]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    let sample = step(&mut solver);
    assert!(solver.exact.is_some());
    near(sample.voltage(OUTPUT).unwrap(), 5.0, 1e-14);
    near(sample.pin_currents[1][0], sample.time * 5.0 / 2e-6, 1e-12);
    assert_eq!(sample.pin_currents[1][2], 0.0);

    circuit.nodes[2].initial = 1;
    solver = solver.after_switch(&circuit);
    assert!(step(&mut solver).pin_currents[1][2].abs() > 0.1);
    assert!(solver.exact.is_some());
    circuit.nodes[2].initial = 0;
    solver = solver.after_switch(&circuit);
    assert!(solver.exact.is_some());
    step(&mut solver);
    assert!(solver.exact.is_none());
}

#[test]
fn current_sense_sources_and_conveyors_match_their_gain() {
    let sense = Point(0, 60);
    for (part, expected) in [(Part::Ccvs, 0.01), (Part::Cccs, 10.0)] {
        let mut solver = solve(&circuit(vec![
            rail(INPUT, 5.0),
            valued(Part::Resistor, &[INPUT, sense], 1000.0),
            component(part, &[sense, GND, OUTPUT, GND]),
            valued(Part::Resistor, &[OUTPUT, GND], 1000.0),
        ]));
        let sample = step(&mut solver);
        near(sample.voltage(OUTPUT).unwrap(), expected, 1e-12);
        near(sample.pin_currents[2][0], 0.005, 1e-12);
        near(sample.pin_currents[2][1], -0.005, 1e-12);
    }
    for (part, expected) in [(Part::CciiPlus, 2.0), (Part::CciiMinus, -2.0)] {
        let mut solver = solve(&circuit(vec![
            rail(sense, 2.0),
            component(part, &[INPUT, sense, OUTPUT]),
            valued(Part::Resistor, &[INPUT, GND], 1000.0),
            valued(Part::Resistor, &[OUTPUT, GND], 1000.0),
        ]));
        let sample = step(&mut solver);
        near(sample.voltage(INPUT).unwrap(), 2.0, 1e-12);
        near(sample.voltage(OUTPUT).unwrap(), expected, 1e-12);
    }
}

#[test]
fn threshold_blocks_switch_throws_and_hold_schmitt_history() {
    let other = Point(120, 80);
    let ctl = Point(60, 80);
    for control in [0.0, 5.0] {
        let mut solver = solve(&circuit(vec![
            rail(INPUT, 5.0),
            rail(ctl, control),
            component(Part::AnalogSwitchSpdt, &[INPUT, OUTPUT, other, ctl]),
            valued(Part::Resistor, &[OUTPUT, GND], 1000.0),
            valued(Part::Resistor, &[other, GND], 1000.0),
            component(Part::Comparator, &[ctl, INPUT, Point(220, 0)]),
            valued(Part::Resistor, &[INPUT, Point(220, 0)], 1000.0),
        ]));
        let sample = step(&mut solver);
        let (on, off) = if control > 2.5 {
            (OUTPUT, other)
        } else {
            (other, OUTPUT)
        };
        near(
            sample.voltage(on).unwrap(),
            5.0 / (1.0 + 20.0 * (0.001 + 1e-10)),
            1e-11,
        );
        near(sample.voltage(off).unwrap(), 0.0, 1e-12);
        if control > 2.5 {
            assert!(sample.voltage(Point(220, 0)).unwrap() > 4.99);
        } else {
            assert!(sample.voltage(Point(220, 0)).unwrap() < 0.1);
        }
    }
    for part in [Part::Schmitt, Part::InvertingSchmitt] {
        let mut input = valued(Part::TriangleVoltage, &[INPUT, GND], 2.5);
        input.analog.set_extra(Part::TriangleVoltage, 0, 2.5);
        input.analog.set_frequency(10000.0);
        let mut solver = solve(&circuit(vec![input, component(part, &[INPUT, OUTPUT])]));
        let inverse = part == Part::InvertingSchmitt;
        for tick in 0..20 {
            let sample = step(&mut solver);
            if [4, 9, 15, 19].contains(&tick) {
                let high = (8..=16).contains(&tick) ^ inverse;
                near(
                    sample.voltage(OUTPUT).unwrap(),
                    if high { 5.0 } else { 0.0 },
                    1e-12,
                );
            }
        }
    }
}

#[test]
fn junction_variants_and_ohmmeter_report_physical_currents() {
    for (part, sign) in [(Part::Njfet, 1.0), (Part::Pjfet, -1.0)] {
        let mut solver = solve(&circuit(vec![
            rail(INPUT, sign),
            component(part, &[GND, INPUT, GND]),
        ]));
        near(
            step(&mut solver).currents[1].unwrap(),
            sign * 0.00125 * 3.5,
            1e-12,
        );
    }
    let mut solver = solve(&circuit(vec![
        rail(INPUT, 0.1),
        component(Part::TunnelDiode, &[INPUT, GND]),
    ]));
    assert!((0.0047..0.0048).contains(&step(&mut solver).currents[1].unwrap()));
    let mut solver = solve(&circuit(vec![
        rail(INPUT, -1.0),
        component(Part::Varactor, &[INPUT, GND]),
    ]));
    let sample = step(&mut solver);
    let expected = -2.0 * 4e-12 / sample.time
        + 1.7143528192808883e-7 * (-1.0_f64 / (2.0 * super::THERMAL_VOLTAGE)).exp_m1();
    near(sample.currents[1].unwrap(), expected, 1e-13);
    let circuit = circuit(vec![
        component(Part::Ohmmeter, &[INPUT, GND]),
        valued(Part::Resistor, &[INPUT, GND], 2200.0),
    ]);
    let mut solver = solve(&circuit);
    near(
        step(&mut solver)
            .part_reading(0, &circuit.nodes[0])
            .unwrap()
            .1,
        2200.0,
        1e-9,
    );
}

#[test]
fn crystal_companion_matches_its_discrete_rlc_network() {
    let a = Point(40, 50);
    let b = Point(80, 50);
    for integration in [Integration::BackwardEuler, Integration::Trapezoidal] {
        let mut crystal = component(Part::Crystal, &[INPUT, GND]);
        crystal.analog.set_extra(Part::Crystal, 1, 3.0);
        let mut source = component(Part::AcRail, &[INPUT]);
        source.analog.set_frequency(8000.0);
        let mut quartz = circuit(vec![source.clone(), crystal]);
        quartz.analog.as_mut().unwrap().integration = integration;
        let mut inductor = valued(Part::Inductor, &[a, b], 2.5e-3);
        inductor.analog.set_series_resistance(0.0);
        let mut discrete = circuit(vec![
            source,
            valued(Part::Capacitor, &[INPUT, GND], 28.7e-6),
            valued(Part::Capacitor, &[INPUT, a], 3e-6),
            inductor,
            valued(Part::Resistor, &[b, GND], 6.4),
        ]);
        discrete.analog.as_mut().unwrap().integration = integration;
        let mut actual = solve(&quartz);
        let mut expected = solve(&discrete);
        for _ in 0..128 {
            let a = step(&mut actual);
            let e = step(&mut expected);
            near(a.currents[1].unwrap(), -e.currents[0].unwrap(), 1e-12);
        }
    }
}

#[test]
fn hybrid_crystal_matches_three_mode_transient_and_preserves_native_history() {
    let mut quartz = valued(Part::Crystal, &[OUTPUT, GND], 1.0);
    quartz.analog.set_extra(Part::Crystal, 0, 1e6);
    quartz.analog.set_extra(Part::Crystal, 1, 1e6);
    quartz.analog.set_extra(Part::Crystal, 2, 0.001);
    let mut circuit = circuit(vec![
        rail(INPUT, 5.0),
        valued(Part::Resistor, &[INPUT, OUTPUT], 0.5),
        quartz,
        component(Part::Switch, &[INPUT, OUTPUT]),
    ]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    for index in 0..16 {
        if index == 3 {
            solver = solver.after_switch(&circuit);
        }
        let sample = step(&mut solver);
        assert!(solver.exact.is_some());
        let z = sample.time * 1e6;
        // The transfer denominator is (s+1)((s+1)^2+1) in units of 1/µs.
        let voltage = 5.0 * (1.0 + (-z).exp() * (-2.0 + z.cos() + z.sin()));
        let current = 2.0 * (5.0 - voltage);
        near(sample.voltage(OUTPUT).unwrap(), voltage, 2e-13);
        near(sample.currents[2].unwrap(), current, 2e-13);
        near(sample.pin_currents[2][0], current, 2e-13);
        near(sample.pin_currents[2][1], -current, 2e-13);
    }
    let state = solver.branches[2].unwrap().state;
    circuit.nodes[3].initial = 1;
    solver = solver.after_switch(&circuit);
    assert!(solver.exact.is_none());
    assert_eq!(solver.branches[2].unwrap().state, state);
    assert_eq!(step(&mut solver).voltage(OUTPUT), Some(5.0));
}

#[test]
fn hybrid_crystal_directly_driven_at_resonance_reports_both_currents() {
    let mut quartz = valued(Part::Crystal, &[INPUT, GND], 1.0);
    quartz.analog.set_extra(Part::Crystal, 0, 1e6);
    quartz.analog.set_extra(Part::Crystal, 1, 1e6);
    quartz.analog.set_extra(Part::Crystal, 2, 0.001);
    let mut source = valued(Part::AcRail, &[INPUT], 5.0);
    source.analog.set_frequency(1e6 / TAU);
    let mut circuit = circuit(vec![source, quartz]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    for index in 0..40 {
        if index == 7 {
            solver = solver.after_switch(&circuit);
        }
        let sample = step(&mut solver);
        assert!(solver.exact.is_some() && solver.factor.is_none());
        let z = sample.time * 1e6;
        let beta = 3.0_f64.sqrt() * 0.5;
        let series = 5.0 * (z.sin() - (-0.5 * z).exp() * (beta * z).sin() / beta);
        let shunt = 5.0 * z.cos();
        near(sample.currents[1].unwrap(), series + shunt, 8e-13);
        near(sample.pin_currents[1][0], series + shunt, 8e-13);
        near(sample.currents[0].unwrap(), -series - shunt, 8e-13);
    }
}

#[test]
fn hybrid_default_crystal_agrees_with_an_independent_fine_step_reference() {
    for modulated in [false, true] {
        let mut source = rail(INPUT, 5.0);
        if modulated {
            source = valued(Part::Am, &[INPUT], 5.0);
            source.analog.set_frequency(100_000.0);
            source.analog.set_extra(Part::Am, 0, 100_000.0);
        }
        let source_at = |time: f64| {
            if modulated {
                let carrier = (TAU * time * 100_000.0).sin();
                2.5 * (1.0 + carrier) * carrier
            } else {
                5.0
            }
        };
        let mut circuit = circuit(vec![
            source,
            valued(Part::Resistor, &[INPUT, OUTPUT], 1000.0),
            component(Part::Crystal, &[OUTPUT, GND]),
        ]);
        let settings = circuit.analog.as_mut().unwrap();
        settings.integration = Integration::ExactRcRl;
        settings.step_ns = 500;
        let mut solver = solve(&circuit);
        let mut state = [0.0; 3];
        let derivative = |time, [series_voltage, series_current, terminal_voltage]: [f64; 3]| {
            [
                series_current / 0.1e-12,
                (terminal_voltage - series_voltage - 6.4 * series_current) / 2.5e-3,
                ((source_at(time) - terminal_voltage) / 1000.0 - series_current) / 28.7e-12,
            ]
        };
        let h = 1e-10;
        let mut steps = 0;
        for _ in 0..12 {
            for _ in 0..5000 {
                let time = f64::from(steps) * h;
                let a = derivative(time, state);
                let b = derivative(
                    time + h * 0.5,
                    std::array::from_fn(|i| state[i] + a[i] * h * 0.5),
                );
                let c = derivative(
                    time + h * 0.5,
                    std::array::from_fn(|i| state[i] + b[i] * h * 0.5),
                );
                let d = derivative(time + h, std::array::from_fn(|i| state[i] + c[i] * h));
                for i in 0..3 {
                    state[i] += h * (a[i] + 2.0 * b[i] + 2.0 * c[i] + d[i]) / 6.0;
                }
                steps += 1;
            }
            let sample = step(&mut solver);
            assert!(solver.exact.is_some());
            near(
                sample.voltage(INPUT).unwrap(),
                source_at(sample.time),
                1e-13,
            );
            near(sample.voltage(OUTPUT).unwrap(), state[2], 2e-9);
            near(
                sample.currents[2].unwrap(),
                (source_at(sample.time) - state[2]) * 1e-3,
                2e-12,
            );
        }
    }
}

#[test]
fn hybrid_am_source_integrates_the_carrier_and_both_sidebands() {
    let carrier = 4_000.0;
    for modulation in [1_300.0, carrier, 7_000.0] {
        let mut source = valued(Part::Am, &[INPUT], 5.0);
        source.analog.set_frequency(carrier);
        source.analog.set_extra(Part::Am, 0, modulation);
        let mut circuit = circuit(vec![
            source,
            valued(Part::Resistor, &[INPUT, OUTPUT], 1000.0),
            valued(Part::Capacitor, &[OUTPUT, GND], 0.01),
        ]);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut solver = solve(&circuit);
        let particular = |time: f64| {
            let z = TAU * carrier * 1e-5;
            let low = TAU * (carrier - modulation) * 1e-5;
            let high = TAU * (carrier + modulation) * 1e-5;
            let sin =
                |angle: f64| (angle * time / 1e-5 - angle.atan()).sin() / 1.0_f64.hypot(angle);
            let cos =
                |angle: f64| (angle * time / 1e-5 - angle.atan()).cos() / 1.0_f64.hypot(angle);
            2.5 * sin(z) + 1.25 * (cos(low) - cos(high))
        };
        for _ in 0..80 {
            let sample = step(&mut solver);
            assert!(solver.exact.is_some());
            let expected = particular(sample.time) - (-sample.time / 1e-5).exp() * particular(0.0);
            near(sample.voltage(OUTPUT).unwrap(), expected, 1e-13);
        }
    }
}

#[test]
fn packaged_transistors_preserve_gain_and_input_isolation() {
    let collector = Point(120, 80);
    for (part, sign) in [(Part::Ndarlington, 1.0), (Part::Pdarlington, -1.0)] {
        let mut solver = solve(&circuit(vec![
            rail(collector, sign * 5.0),
            valued(Part::Current, &[GND, INPUT], sign * 0.01),
            component(part, &[INPUT, collector, GND]),
        ]));
        let frame = step(&mut solver);
        let power = frame.currents[2].unwrap() * sign;
        assert!((0.05..0.2).contains(&power), "{}: {power}", part.name());
        near(frame.pin_currents[2][0], sign * 1e-5, 1e-12);
        near(frame.pin_currents[2].iter().sum(), 0.0, 1e-10);
        assert_eq!(frame.currents.len(), 4);
    }
    let isolated_return = Point(240, 80);
    for input in [0.0, 5.0] {
        let mut solver = solve(&circuit(vec![
            valued(Part::Current, &[isolated_return, INPUT], input),
            rail(collector, 5.0),
            valued(Part::Resistor, &[collector, OUTPUT], 1000.0),
            component(Part::Optocoupler, &[INPUT, isolated_return, OUTPUT, GND]),
        ]));
        let frame = step(&mut solver);
        let pins = frame.pin_currents[3];
        near(pins[0] + pins[1], 0.0, 1e-10);
        near(pins[2] + pins[3], 0.0, 1e-10);
        if input > 0.0 {
            assert!(frame.voltage(OUTPUT).unwrap() < 4.0);
        } else {
            near(frame.voltage(OUTPUT).unwrap(), 5.0, 1e-5);
        }
    }
}

#[test]
fn amplifier_packages_use_transistor_and_current_mirror_networks() {
    let negative = Point(80, 80);
    let positive = Point(80, 120);
    for (resistance, expected_high) in [(5000.0, true), (20000.0, false)] {
        let mut solver = solve(&circuit(vec![
            rail(INPUT, 5.0),
            valued(Part::Resistor, &[INPUT, positive], resistance),
            valued(Part::Resistor, &[INPUT, negative], 10000.0),
            component(Part::Norton, &[positive, negative, OUTPUT]),
            valued(Part::Resistor, &[OUTPUT, GND], 1000.0),
        ]));
        let frame = step(&mut solver);
        assert_eq!(frame.voltage(OUTPUT).unwrap() > 6.0, expected_high);
    }
    let supply_positive = Point(320, 0);
    let supply_negative = Point(320, 80);
    let mut solver = solve(&circuit(vec![
        rail(INPUT, 1.0),
        rail(supply_positive, 15.0),
        rail(supply_negative, -15.0),
        component(
            Part::OpAmp741,
            &[OUTPUT, INPUT, OUTPUT, supply_positive, supply_negative],
        ),
        valued(Part::Resistor, &[OUTPUT, GND], 10000.0),
    ]));
    for _ in 0..40 {
        step(&mut solver);
    }
    near(solver.sample().voltage(OUTPUT).unwrap(), 1.0, 0.1);
    let bias = Point(260, 80);
    let reference = Point(240, 60);
    let ota = component(Part::Ota, &[GND, INPUT, reference, bias, OUTPUT]);
    let mut solver = solve(&circuit(vec![
        rail(INPUT, 0.02),
        valued(Part::Current, &[GND, bias], 0.5),
        ota,
        valued(Part::Resistor, &[OUTPUT, GND], 1000.0),
    ]));
    let output = step(&mut solver).voltage(OUTPUT).unwrap();
    assert!(output.abs() > 0.02 && output.abs() < 2.0, "{output}");
}

#[test]
fn triode_uses_plate_and_grid_bias() {
    let plate = Point(120, 80);
    let mut solver = solve(&circuit(vec![
        rail(plate, 93.0),
        rail(INPUT, -0.5),
        component(Part::Triode, &[INPUT, plate, GND]),
    ]));
    let sample = step(&mut solver);
    near(
        sample.currents[2].unwrap(),
        0.5_f64.powf(1.5) / 680.0,
        1e-12,
    );
    near(sample.pin_currents[2].iter().sum(), 0.0, 1e-12);
}

#[test]
fn mechanical_switches_change_all_contacts_together() {
    let high = Point(60, -80);
    let low = Point(60, 80);
    let a = Point(120, -80);
    let b = Point(120, 80);
    let a2 = Point(200, -80);
    let b2 = Point(200, 80);
    for (part, pins, states) in [
        (
            Part::Dpdt,
            vec![high, a, a2, low, b, b2],
            vec![[5., 2., 0., 0.], [0., 0., 5., 2.]],
        ),
        (
            Part::CrossSwitch,
            vec![high, a, low, b],
            vec![[5., 2., 0., 0.], [2., 5., 0., 0.]],
        ),
        (
            Part::MakeBeforeBreak,
            vec![high, a, b],
            vec![
                [5., 0., 0., 0.],
                [5., 5., 0., 0.],
                [0., 5., 0., 0.],
                [5., 5., 0., 0.],
            ],
        ),
    ] {
        let mut circuit = circuit(vec![
            component(part, &pins),
            rail(high, 5.0),
            rail(low, 2.0),
        ]);
        circuit
            .nodes
            .extend([a, b, a2, b2].map(|pin| valued(Part::Resistor, &[pin, GND], 1000.0)));
        let mut solver = solve(&circuit);
        for (position, voltages) in states.into_iter().enumerate() {
            circuit.nodes[0].initial = position as u64;
            solver = solver.after_switch(&circuit);
            let sample = step(&mut solver);
            assert_eq!(sample.switches[0], Some(position as u64));
            for (pin, expected) in [a, b, a2, b2].into_iter().zip(voltages) {
                near(sample.voltage(pin).unwrap(), expected, 1e-12);
            }
            near(sample.pin_currents[0].iter().sum(), 0.0, 1e-12);
        }
    }
}

#[test]
fn terminated_transmission_line_delays_a_wave_without_reflection() {
    let mut line = component(Part::TransmissionLine, &[INPUT, GND, OUTPUT, GND]);
    line.analog.set_extra(Part::TransmissionLine, 0, 100.0);
    let mut solver = solve(&circuit(vec![
        rail(INPUT, 2.0),
        line,
        valued(Part::Resistor, &[OUTPUT, GND], 75.0),
    ]));
    for _ in 0..20 {
        let sample = step(&mut solver);
        near(sample.voltage(OUTPUT).unwrap(), 0.0, 1e-12);
    }
    for _ in 0..40 {
        let sample = step(&mut solver);
        near(sample.voltage(OUTPUT).unwrap(), 2.0, 1e-12);
        near(sample.pin_currents[1][0], 2.0 / 75.0, 1e-12);
        near(sample.pin_currents[1][2], -2.0 / 75.0, 1e-12);
    }
}

#[test]
fn hybrid_line_preserves_reflections_and_storage_across_a_load_switch() {
    let left = Point(60, 0);
    let right = OUTPUT;
    let impedance = 75.0;
    let mut line = valued(Part::TransmissionLine, &[left, GND, right, GND], impedance);
    line.analog.set_extra(Part::TransmissionLine, 0, 20.0);
    let mut circuit = circuit(vec![
        rail(INPUT, 5.0),
        valued(Part::Resistor, &[INPUT, left], 75.0),
        line,
        valued(Part::Capacitor, &[left, GND], 0.02),
        valued(Part::Capacitor, &[right, GND], 0.04),
        valued(Part::Resistor, &[right, GND], 100.0),
        valued(Part::Switch, &[right, GND], 100.0),
    ]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    let mut waves = [[0.0; 2]; 4];
    let mut voltage = [0.0; 2];
    let step_seconds = solver.settings.step();
    for index in 0..28 {
        if index == 7 {
            circuit.nodes[6].initial = 1;
            solver = solver.after_switch(&circuit);
        }
        let slot = index % waves.len();
        let incoming = [waves[slot][1], waves[slot][0]];
        for (port, (resistance, capacitance, source)) in [
            (75.0, 0.02e-6, 5.0),
            (if index < 7 { 100.0 } else { 50.0 }, 0.04e-6, 0.0),
        ]
        .into_iter()
        .enumerate()
        {
            let conductance = 1.0 / resistance + 1.0 / impedance;
            let target = (source / resistance + incoming[port] / impedance) / conductance;
            voltage[port] = target
                + (voltage[port] - target) * (-step_seconds * conductance / capacitance).exp();
            waves[slot][port] = 2.0 * voltage[port] - incoming[port];
        }
        let sample = step(&mut solver);
        assert!(solver.exact.is_some() && solver.factor.is_none());
        for (port, point) in [left, right].into_iter().enumerate() {
            near(sample.voltage(point).unwrap(), voltage[port], 4e-14);
            near(
                sample.pin_currents[2][2 * port],
                (voltage[port] - incoming[port]) / impedance,
                1e-15,
            );
        }
    }
}

#[test]
fn hybrid_noise_holds_each_sample_during_the_exact_rc_step() {
    let mut source = valued(Part::Noise, &[INPUT], 3.0);
    source.analog.set_extra(Part::Noise, 0, 1.0);
    let mut circuit = circuit(vec![
        source,
        valued(Part::Resistor, &[INPUT, OUTPUT], 1000.0),
        valued(Part::Capacitor, &[OUTPUT, GND], 0.004),
    ]);
    let mut numerical = solve(&circuit);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    let gain = -(-solver.settings.step() / 4e-6).exp_m1();
    let mut expected = 0.0;
    for index in 0..128 {
        if index == 35 {
            solver = solver.after_switch(&circuit);
        }
        let held = step(&mut numerical).voltage(INPUT).unwrap();
        let sample = step(&mut solver);
        assert!(solver.exact.is_some());
        expected += gain * (held - expected);
        near(sample.voltage(INPUT).unwrap(), held, 1e-14);
        near(sample.voltage(OUTPUT).unwrap(), expected, 4e-14);
        near(
            sample.currents[2].unwrap(),
            (held - expected) / 1000.0,
            1e-16,
        );
    }
}

#[test]
fn tapped_transformer_has_two_secondary_voltages_and_one_return() {
    let tap = Point(150, 80);
    let low = Point(220, 80);
    let mut transformer = component(Part::TappedTransformer, &[INPUT, GND, OUTPUT, tap, low]);
    transformer
        .analog
        .set_extra(Part::TappedTransformer, 0, 2.0);
    let mut circuit = circuit(vec![
        rail(INPUT, 5.0),
        transformer,
        component(Part::Ground, &[tap]),
    ]);
    for integration in [Integration::Trapezoidal, Integration::ExactRcRl] {
        circuit.analog.as_mut().unwrap().integration = integration;
        let mut solver = solve(&circuit);
        let frame = step(&mut solver);
        assert_eq!(
            solver.exact.is_some(),
            integration == Integration::ExactRcRl
        );
        near(frame.voltage(OUTPUT).unwrap(), 4.95, 1e-11);
        near(frame.voltage(low).unwrap(), -4.95, 1e-11);
        if integration == Integration::ExactRcRl {
            assert_eq!(&frame.pin_currents[1][2..5], &[0.0; 3]);
        }
    }
}

#[test]
fn relay_waits_for_coil_current_then_travels_between_contacts() {
    let coil = Point(60, -80);
    let nc = Point(220, 0);
    let no = Point(220, 80);
    let mut relay = valued(Part::Relay, &[coil, GND, INPUT, nc, no], 1e-6);
    relay.analog.set_extra(Part::Relay, 3, 0.02);
    let mut solver = solve(&circuit(vec![
        rail(INPUT, 5.0),
        rail(coil, 1.0),
        relay,
        valued(Part::Resistor, &[nc, GND], 1000.0),
        valued(Part::Resistor, &[no, GND], 1000.0),
    ]));
    let initial = step(&mut solver);
    assert_eq!(initial.switches[2], Some(0));
    assert!(initial.voltage(nc).unwrap() > 4.99);
    let moving = step(&mut solver);
    assert_eq!(moving.switches[2], Some(2));
    assert!(moving.voltage(nc).unwrap() < 0.01 && moving.voltage(no).unwrap() < 0.01);
    for _ in 0..5 {
        step(&mut solver);
    }
    let final_state = solver.sample();
    assert_eq!(final_state.switches[2], Some(1));
    assert!(final_state.voltage(no).unwrap() > 4.99);
}

#[test]
fn analog_buffers_respect_delay_enable_and_output_loading() {
    let enable = Point(120, 80);
    let tri = Point(220, 80);
    for control in [0.0, 5.0] {
        let mut solver = solve(&circuit(vec![
            rail(INPUT, 5.0),
            rail(enable, control),
            valued(Part::DelayBuffer, &[INPUT, OUTPUT], 20.0),
            component(Part::TriStateBuffer, &[OUTPUT, tri, enable]),
            valued(Part::Resistor, &[tri, GND], 1000.0),
        ]));
        for _ in 0..4 {
            let sample = step(&mut solver);
            near(sample.voltage(OUTPUT).unwrap(), 0.0, 1e-12);
        }
        let sample = step(&mut solver);
        near(sample.voltage(OUTPUT).unwrap(), 5.0, 1e-12);
        let resistance: f64 = if control == 0.0 { 1e10 } else { 0.1 };
        let expected = 5.0 / (1.0 + resistance * (1e-3 + 1e-8));
        near(sample.voltage(tri).unwrap(), expected, 1e-12);
    }
}

#[test]
fn multi_throw_switch_routes_only_the_selected_contact() {
    let common = Point(200, 0);
    let outputs: Vec<_> = (0..10).map(|i| Point(300, i * 20)).collect();
    let mut switch = Node::new(Kind::Analog(Part::Spdt), INPUT, "");
    switch.analog.set_throw_count(10);
    let pins: Vec<_> = std::iter::once(common)
        .chain(outputs.iter().copied())
        .collect();
    switch.analog.set_geometry(Part::Spdt, &pins);

    for resistance in [0.0, 100.0] {
        switch.analog.set_value(Part::Spdt, resistance);
        switch.initial = 9;
        let mut parts = vec![switch.clone(), rail(common, 5.0)];
        parts.extend(
            outputs
                .iter()
                .map(|&out| valued(Part::Resistor, &[out, GND], 1000.0)),
        );
        let original = circuit(parts);
        let mut reopened = Circuit::from_json(&original.to_json()).unwrap();
        assert_eq!(reopened.nodes[0].analog, switch.analog);
        assert_eq!(reopened.nodes[0].initial, 9);
        assert_eq!(reopened.nodes[0].pins().len(), 11);
        let mut solver = solve(&reopened);
        for selected in (0..10).rev() {
            reopened.nodes[0].initial = selected as u64;
            solver = solver.after_switch(&reopened);
            let sample = step(&mut solver);
            assert_eq!(sample.switches[0], Some(selected as u64));
            let expected_current = 5.0 / (1000.0 + resistance);
            near(sample.currents[0].unwrap(), expected_current, 1e-12);
            near(sample.pin_currents[0][0], expected_current, 1e-12);
            for (i, &out) in outputs.iter().enumerate() {
                let current = if i == selected { expected_current } else { 0.0 };
                near(sample.voltage(out).unwrap(), 1000.0 * current, 1e-9);
                near(sample.pin_currents[0][i + 1], -current, 1e-12);
            }
        }
    }
}

#[test]
fn analog_catalog_settings_and_pin_positions_survive_save_and_reload() {
    let mut circuit = Circuit::analog_circuit();
    for (index, &part) in Part::ALL.iter().enumerate() {
        let mut component = Node::new(Kind::Analog(part), Point(index as i32 * 160, 40), "Model");
        component.rotation = (index % 4) as u8;
        for (slot, field) in part.extras().iter().enumerate() {
            component.analog.set_extra(part, slot, field.max);
        }
        if part.mechanical() {
            component.initial = component.analog.max_switch_position(part);
        }
        if part.has_series_resistance() {
            component.analog.set_series_resistance(12.0);
        }
        circuit.nodes.push(component);
    }
    let reopened = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(reopened.nodes.len(), circuit.nodes.len());
    for (actual, expected) in reopened.nodes.iter().zip(&circuit.nodes) {
        assert_eq!(actual.kind, expected.kind);
        assert_eq!(actual.initial, expected.initial, "{:?}", actual.kind);
        assert_eq!(actual.analog, expected.analog, "{:?}", actual.kind);
        assert_eq!(
            actual
                .positioned_pins()
                .map(|(pin, point)| (pin.name, point))
                .collect::<Vec<_>>(),
            expected
                .positioned_pins()
                .map(|(pin, point)| (pin.name, point))
                .collect::<Vec<_>>(),
            "{:?}",
            actual.kind
        );
    }
}

fn configurable_op_amp(
    settings: super::op_amp::OpAmpSettings,
    input: f64,
    load: f64,
    supplies: bool,
    feedback: bool,
) -> Circuit {
    let positive = Point(180, -80);
    let negative = Point(180, 80);
    let inverting = if feedback { OUTPUT } else { GND };
    let mut amplifier = component(
        Part::ConfigurableOpAmp,
        &[inverting, INPUT, OUTPUT, positive, negative],
    );
    amplifier.analog.set_op_amp(settings);
    let mut circuit = circuit(vec![
        amplifier,
        rail(INPUT, input),
        valued(Part::Resistor, &[OUTPUT, GND], load),
    ]);
    if supplies {
        circuit
            .nodes
            .extend([rail(positive, 12.0), rail(negative, -12.0)]);
    }
    circuit
}

#[test]
fn configurable_op_amp_follower_uses_exact_linear_transient() {
    use super::op_amp::{Effect, OpAmpSettings, Parameter, Preset};
    for (settings, gain) in [
        (OpAmpSettings::default(), 1.0),
        (
            {
                let mut model = OpAmpSettings::from_preset(Preset::Generic);
                model.set_enabled(Effect::OutputSwing, false);
                model.set_enabled(Effect::CurrentLimit, false);
                model.set_value(Parameter::Gain, 9.0).unwrap();
                model
            },
            0.9,
        ),
    ] {
        let loaded = Point(220, 0);
        let mut circuit = configurable_op_amp(settings, 20.0, 1e3, false, true);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        circuit.nodes.extend([
            valued(Part::Resistor, &[OUTPUT, loaded], 1e3),
            valued(Part::Capacitor, &[loaded, GND], 0.01),
        ]);
        let mut solver = solve(&circuit);
        for index in 1..=5 {
            let sample = step(&mut solver);
            assert!(solver.exact.is_some() && solver.factor.is_none());
            let target = 20.0 * gain;
            let expected = -target * (-f64::from(index) / 2.0).exp_m1();
            near(sample.voltage(OUTPUT).unwrap(), target, 1e-12);
            near(sample.voltage(loaded).unwrap(), expected, 1e-12);
            near(
                sample.currents[0].unwrap(),
                (2.0 * target - expected) / 1e3,
                1e-14,
            );
            let pins = sample.pin_currents[0];
            assert_eq!([pins[0], pins[1], pins[3], pins[4]], [0.0; 4]);
        }
    }
}

#[test]
fn configurable_op_amp_load_line_agrees_with_preview_in_both_directions() {
    use super::op_amp::{
        Effect, OpAmpSettings, Parameter, Preset, Region, SwingConditions, SwingStatus,
        output_swing,
    };
    let mut settings = OpAmpSettings::from_preset(Preset::Generic);
    settings.set_value(Parameter::SourceLimit, 0.03).unwrap();
    settings.set_value(Parameter::SinkLimit, 0.02).unwrap();
    settings.set_value(Parameter::LowHeadroom, 2.0).unwrap();
    let conditions = SwingConditions {
        positive_rail_v: 12.0,
        negative_rail_v: -12.0,
        temperature_c: 25.0,
    };
    let preview = output_swing(&settings, conditions, 0.04, 8);
    for (rail, current_limit, input, series, region) in [
        (10.5, 0.03, 20.0, &preview.source, Region::SourceLimit),
        (-10.0, -0.02, -20.0, &preview.sink, Region::SinkLimit),
    ] {
        let knee = series
            .iter()
            .find(|sample| sample.region == region && sample.status == SwingStatus::Bounded)
            .unwrap();
        near(knee.output_current_a, current_limit, 1e-16);
        near(knee.output_voltage_v.unwrap(), rail, 1e-14);
        assert!(
            series
                .iter()
                .any(|sample| sample.status == SwingStatus::Infeasible)
        );
        for integration in [Integration::Trapezoidal, Integration::ExactRcRl] {
            for (swing, current) in [(true, true), (true, false), (false, true), (false, false)] {
                let mut configured = settings;
                configured.set_enabled(Effect::OutputSwing, swing);
                configured.set_enabled(Effect::CurrentLimit, current);
                for load in [1000.0, 100.0, rail / current_limit] {
                    let mut circuit = configurable_op_amp(configured, input, load, swing, true);
                    circuit.analog.as_mut().unwrap().integration = integration;
                    let mut solver = solve(&circuit);
                    let sample = step(&mut solver);
                    let mut expected = input * (100_000.0 / 100_001.0);
                    if swing {
                        expected = rail.signum() * expected.abs().min(rail.abs());
                    }
                    if current {
                        expected = rail.signum() * expected.abs().min((load * current_limit).abs());
                    }
                    near(sample.voltage(OUTPUT).unwrap(), expected, 1e-11);
                    near(sample.currents[0].unwrap(), expected / load, 1e-13);
                }
            }
        }
    }
}

#[test]
fn configurable_op_amp_ideal_open_loop_and_missing_supplies_diagnose() {
    use super::op_amp::{Effect, OpAmpSettings, Preset};
    let circuit = configurable_op_amp(OpAmpSettings::default(), 1.0, 1e3, false, false);
    assert!(
        solve(&circuit)
            .sample()
            .error
            .unwrap()
            .contains("Ideal configurable op-amp")
    );
    let mut settings = OpAmpSettings::from_preset(Preset::Generic);
    let circuit = configurable_op_amp(settings, 1.0, 1e3, false, true);
    assert!(
        solve(&circuit)
            .sample()
            .error
            .unwrap()
            .contains("positive supply")
    );
    settings.set_enabled(Effect::FiniteGain, false);
    for sign in [-1.0, 1.0] {
        let circuit = configurable_op_amp(settings, sign * 0.01, 1e3, true, false);
        near(
            step(&mut solve(&circuit)).voltage(OUTPUT).unwrap(),
            sign * 10.5,
            1e-12,
        );
    }
}

#[test]
fn configurable_op_amp_recovers_from_both_limits_when_the_load_changes() {
    use super::op_amp::{OpAmpSettings, Preset};
    let input = Point(-80, 0);
    let switch_terminal = Point(180, 0);
    let positive = Point(180, -80);
    let negative = Point(180, 80);
    let mut source = valued(Part::SquareRail, &[input], 20.0);
    source.analog.set_frequency(31_250.0);
    let mut amplifier = component(
        Part::ConfigurableOpAmp,
        &[OUTPUT, input, OUTPUT, positive, negative],
    );
    amplifier
        .analog
        .set_op_amp(OpAmpSettings::from_preset(Preset::Generic));
    let mut circuit = circuit(vec![
        source,
        amplifier,
        rail(positive, 12.0),
        rail(negative, -12.0),
        valued(Part::Resistor, &[OUTPUT, GND], 1000.0),
        valued(Part::Resistor, &[OUTPUT, switch_terminal], 100.0),
        component(Part::Switch, &[switch_terminal, GND]),
    ]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    for closed in [false, true, false] {
        circuit.nodes[6].initial = u64::from(closed);
        solver = solver.after_switch(&circuit);
        let expected = if closed { 0.025 / 0.011 } else { 10.5 };
        let mut seen = [false; 2];
        for _ in 0..16 {
            let sample = step(&mut solver);
            let drive = sample.voltage(input).unwrap();
            seen[usize::from(drive > 0.0)] = true;
            near(
                sample.voltage(OUTPUT).unwrap(),
                drive.signum() * expected,
                1e-12,
            );
        }
        assert_eq!(seen, [true, true]);
    }
}

#[test]
fn configurable_op_amp_ideal_inverter_keeps_its_input_current_zero() {
    use super::op_amp::OpAmpSettings;
    let inverting = Point(60, 0);
    let mut amplifier = component(
        Part::ConfigurableOpAmp,
        &[inverting, GND, OUTPUT, Point(180, -80), Point(180, 80)],
    );
    amplifier.analog.set_op_amp(OpAmpSettings::default());
    let circuit = circuit(vec![
        amplifier,
        rail(INPUT, 5.0),
        valued(Part::Resistor, &[INPUT, inverting], 1000.0),
        valued(Part::Resistor, &[inverting, OUTPUT], 4000.0),
    ]);
    let sample = step(&mut solve(&circuit));
    near(sample.voltage(OUTPUT).unwrap(), -20.0, 1e-12);
    near(sample.voltage(inverting).unwrap(), 0.0, 1e-14);
    assert_eq!(&sample.pin_currents[0][..2], &[0.0; 2]);
}

#[test]
fn configurable_op_amp_common_mode_checks_rails_and_both_input_edges() {
    use super::op_amp::{
        Effect, OpAmpSettings, Parameter, SwingConditions, SwingStatus, output_swing,
    };
    let mut settings = OpAmpSettings::default();
    settings.set_enabled(Effect::CommonMode, true);
    settings
        .set_value(Parameter::HighCommonModeHeadroom, 3.0)
        .unwrap();
    settings
        .set_value(Parameter::LowCommonModeHeadroom, 1.0)
        .unwrap();

    for (supply, label) in [(5, "negative supply"), (4, "positive supply")] {
        let mut circuit = configurable_op_amp(settings, 1.0, 1e3, true, true);
        circuit.nodes.remove(supply);
        let disconnected = Point(180, if supply == 4 { -80 } else { 80 });
        circuit.wires.push(crate::circuit::Wire(
            disconnected,
            disconnected + Point(80, 0),
        ));
        assert!(solve(&circuit).sample().error.unwrap().contains(label));
    }

    let mut wired = configurable_op_amp(settings, 5.0, 1e3, true, true);
    wired.nodes[4] = rail(Point(260, -80), 12.0);
    wired
        .wires
        .push(crate::circuit::Wire(Point(180, -80), Point(260, -80)));
    near(
        step(&mut solve(&wired)).voltage(OUTPUT).unwrap(),
        5.0,
        1e-12,
    );

    let storage = Point(240, 0);
    for integration in [Integration::Trapezoidal, Integration::ExactRcRl] {
        for (input, fault) in [
            (-11.001, Some("below the lower limit")),
            (-11.0, None),
            (-2.0, None),
            (9.0, None),
            (9.001, Some("above the upper limit")),
        ] {
            let mut circuit = configurable_op_amp(settings, input, 1e3, true, true);
            circuit.analog.as_mut().unwrap().integration = integration;
            circuit.nodes.extend([
                valued(Part::Resistor, &[OUTPUT, storage], 1e3),
                valued(Part::Capacitor, &[storage, GND], 0.01),
            ]);
            let mut solver = solve(&circuit);
            assert_eq!(
                solver.exact.is_some(),
                integration == Integration::ExactRcRl
            );
            if let Some(fault) = fault {
                assert!(!solver.advance());
                let error = solver.sample().error.unwrap();
                assert!(error.contains(fault), "{error}");
            } else {
                near(step(&mut solver).voltage(OUTPUT).unwrap(), input, 1e-12);
            }
        }
    }
    let conditions = SwingConditions {
        positive_rail_v: 1.0,
        negative_rail_v: -1.0,
        temperature_c: 25.0,
    };
    let preview = output_swing(&settings, conditions, 0.1, 4);
    assert!(
        preview
            .source
            .iter()
            .all(|sample| sample.status == SwingStatus::Unsupported)
    );
    let mut circuit = configurable_op_amp(settings, 0.0, 1e3, true, true);
    circuit.nodes[4] = rail(Point(180, -80), conditions.positive_rail_v);
    circuit.nodes[5] = rail(Point(180, 80), conditions.negative_rail_v);
    let mut solver = solve(&circuit);
    assert!(!solver.advance());
    assert!(
        solver
            .sample()
            .error
            .unwrap()
            .contains("no valid common-mode")
    );

    settings.set_enabled(Effect::CommonMode, false);
    let circuit = configurable_op_amp(settings, 20.0, 1e3, false, true);
    near(
        step(&mut solve(&circuit)).voltage(OUTPUT).unwrap(),
        20.0,
        1e-12,
    );
}

#[test]
fn configurable_op_amp_hybrid_crosses_slew_boundary_inside_step() {
    use super::op_amp::{Effect, OpAmpSettings, Parameter};
    let mut model = OpAmpSettings::default();
    model.set_enabled(Effect::Bandwidth, true);
    model.set_enabled(Effect::SlewRate, true);
    model
        .set_value(Parameter::UnityGainBandwidth, 1e6 / TAU)
        .unwrap();
    model.set_value(Parameter::PositiveSlewRate, 1.5).unwrap();
    model.set_value(Parameter::NegativeSlewRate, 1.0).unwrap();
    for (sign, rate) in [(-1.0, 1.0), (1.0, 1.5)] {
        let mut circuit = configurable_op_amp(model, sign * 3.0, 1e3, false, true);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut solver = solve(&circuit);
        assert!(solver.exact_op_amp.is_some());
        for _ in 0..12 {
            let sample = step(&mut solver);
            let t = sample.time * 1e6;
            let crossing = (3.0 - rate) / rate;
            let expected = sign * (3.0 - rate * (crossing - t).exp());
            near(sample.voltage(OUTPUT).unwrap(), expected, 1e-14);
        }
        // Change the held input and rebuild the exact plan from its accepted state.
        let prior = solver.sample().voltage(OUTPUT).unwrap();
        circuit.nodes[1].analog.set_value(Part::DcRail, -sign * 3.0);
        solver = solver.after_switch(&circuit);
        let sample = step(&mut solver);
        let opposite_rate = if sign < 0.0 { 1.5 } else { 1.0 };
        let crossing = (prior.abs() + 3.0 - opposite_rate) / opposite_rate;
        let expected = -sign * (3.0 - opposite_rate * (crossing - 5.0).exp());
        near(sample.voltage(OUTPUT).unwrap(), expected, 1e-13);
    }
}

#[test]
fn configurable_op_amp_bandwidth_falls_back_with_a_dynamic_nonlinear_load() {
    use super::op_amp::{Effect, OpAmpSettings, Parameter};
    let mut model = OpAmpSettings::default();
    model.set_enabled(Effect::Bandwidth, true);
    model
        .set_value(Parameter::UnityGainBandwidth, 1e6 / TAU)
        .unwrap();
    let mut circuit = configurable_op_amp(model, 0.65, 1e3, false, true);
    circuit.nodes.extend([
        component(Part::Diode, &[OUTPUT, GND]),
        valued(Part::Capacitor, &[OUTPUT, GND], 0.001),
    ]);
    let mut fallback = solve(&circuit);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut hybrid = solve(&circuit);
    assert!(hybrid.exact_op_amp.is_none() && hybrid.exact.is_none());
    for index in 1..=10 {
        let left = step(&mut fallback);
        let right = step(&mut hybrid);
        let expected = 0.65 * (1.0 - (1.0 / 6.0_f64).powi(index));
        near(left.voltage(OUTPUT).unwrap(), expected, 1e-13);
        near(right.voltage(OUTPUT).unwrap(), expected, 1e-13);
        assert!(super::current_agrees(
            left.currents[0].unwrap(),
            right.currents[0].unwrap()
        ));
    }
}

#[test]
fn configurable_op_amp_slew_only_reaches_target_without_a_pole() {
    use super::op_amp::{Effect, OpAmpSettings, Parameter};
    let mut model = OpAmpSettings::default();
    model.set_enabled(Effect::SlewRate, true);
    model.set_value(Parameter::PositiveSlewRate, 0.1).unwrap();
    for integration in [Integration::ExactRcRl, Integration::Trapezoidal] {
        let mut circuit = configurable_op_amp(model, 0.75, 1000.0, false, true);
        circuit.analog.as_mut().unwrap().integration = integration;
        let mut solver = solve(&circuit);
        for expected in [0.5, 0.75, 0.75] {
            near(step(&mut solver).voltage(OUTPUT).unwrap(), expected, 1e-12);
        }
        // An open-loop ideal slew-only drive has no finite target.
        let mut circuit = configurable_op_amp(model, 1.0, 1000.0, false, false);
        circuit.analog.as_mut().unwrap().integration = integration;
        let mut solver = solve(&circuit);
        assert!(solver.exact_op_amp.is_none());
        for expected in [0.5, 1.0, 1.5, 2.0] {
            near(step(&mut solver).voltage(OUTPUT).unwrap(), expected, 1e-12);
        }
    }
}

#[test]
fn configurable_op_amp_frequency_envelope_matches_both_dynamic_bounds() {
    use super::op_amp::{
        Effect, FrequencyConditions, OpAmpSettings, Parameter, Preset, Region, SwingStatus,
        maximum_undistorted_swing,
    };
    let mut model = OpAmpSettings::from_preset(Preset::Generic);
    model.set_enabled(Effect::Bandwidth, true);
    model.set_enabled(Effect::SlewRate, true);
    model.set_value(Parameter::PositiveSlewRate, 0.8).unwrap();
    model.set_value(Parameter::NegativeSlewRate, 0.5).unwrap();
    let mut conditions = FrequencyConditions {
        positive_rail_v: 12.0,
        negative_rail_v: -12.0,
        temperature_c: 25.0,
        load_ohms: 200.0,
        closed_loop_gain: 2.0,
        output_bias_v: 1.0,
    };
    let [low, high, invalid] = maximum_undistorted_swing(&model, conditions, &[1e3, 1e5, 0.0])
        .try_into()
        .unwrap();
    assert_eq!(low.region, Region::SourceLimit);
    near(low.output_peak_to_peak_v.unwrap(), 8.0, 1e-14);
    assert_eq!(high.region, Region::NegativeSlew);
    near(
        high.output_peak_to_peak_v.unwrap(),
        1e6 / (TAU * 1e5),
        1e-14,
    );
    assert_eq!(invalid.status, SwingStatus::Unsupported);
    conditions.output_bias_v = 6.0;
    assert_eq!(
        maximum_undistorted_swing(&model, conditions, &[1e3])[0].status,
        SwingStatus::Infeasible
    );
    model.disable_all();
    assert_eq!(
        maximum_undistorted_swing(&model, conditions, &[1e3])[0].status,
        SwingStatus::Unbounded
    );
}

#[test]
fn configurable_op_amp_frequency_fixture_predicts_slew_onset_in_simulation() {
    use super::op_amp::{
        Effect, FrequencyConditions, OpAmpSettings, Parameter, Region, maximum_undistorted_swing,
    };
    let mut model = OpAmpSettings::default();
    model.set_enabled(Effect::Bandwidth, true);
    model.set_enabled(Effect::SlewRate, true);
    model
        .set_value(Parameter::UnityGainBandwidth, 50_000.0)
        .unwrap();
    model.set_value(Parameter::PositiveSlewRate, 0.2).unwrap();
    model.set_value(Parameter::NegativeSlewRate, 0.1).unwrap();
    let frequency = 10_000.0;
    let preview = maximum_undistorted_swing(
        &model,
        FrequencyConditions {
            positive_rail_v: 12.0,
            negative_rail_v: -12.0,
            temperature_c: 25.0,
            load_ohms: 1000.0,
            closed_loop_gain: 1.0,
            output_bias_v: 0.0,
        },
        &[frequency],
    )[0];
    assert_eq!(preview.region, Region::NegativeSlew);
    let boundary = 0.5 * preview.output_peak_to_peak_v.unwrap();
    let mut linear = model;
    linear.set_enabled(Effect::SlewRate, false);
    let dt = 0.5e-6;
    for (scale, distorted) in [(0.85, false), (1.15, true)] {
        // The one-pole small-signal response needs a larger input than output.
        let amplitude = scale * boundary * 1.0_f64.hypot(frequency / 50_000.0);
        let make_circuit = |settings| {
            let mut circuit = configurable_op_amp(settings, 0.0, 1000.0, false, true);
            let mut rail = valued(Part::AcRail, &[INPUT], amplitude);
            rail.analog.set_frequency(frequency);
            circuit.nodes[1] = rail;
            circuit.analog.as_mut().unwrap().step_ns = 500;
            circuit
        };
        let mut limited_solver = solve(&make_circuit(model));
        let mut linear_solver = solve(&make_circuit(linear));
        let mut previous = 0.0;
        let mut difference = 0.0_f64;
        for index in 0..1000 {
            assert!(limited_solver.advance() && linear_solver.advance());
            let limited = limited_solver
                .sample_with_flow(false)
                .voltage(OUTPUT)
                .unwrap();
            let linear = linear_solver
                .sample_with_flow(false)
                .voltage(OUTPUT)
                .unwrap();
            assert!(limited - previous >= -0.1e6 * dt - 1e-12);
            assert!(limited - previous <= 0.2e6 * dt + 1e-12);
            previous = limited;
            if index >= 800 {
                difference = difference.max((limited - linear).abs());
            }
        }
        if distorted {
            assert!(difference > 0.01, "{difference} V");
        } else {
            assert!(difference < 1e-10, "{difference} V");
        }
    }
}

#[test]
fn configurable_op_amp_hybrid_resumes_after_output_limit_fallback() {
    use super::op_amp::{Effect, OpAmpSettings, Parameter, Preset};
    let mut model = OpAmpSettings::from_preset(Preset::Generic);
    model.set_enabled(Effect::FiniteGain, false);
    model.set_enabled(Effect::Bandwidth, true);
    model.set_enabled(Effect::SlewRate, true);
    model
        .set_value(Parameter::UnityGainBandwidth, 1e6 / TAU)
        .unwrap();
    model.set_value(Parameter::PositiveSlewRate, 1.0).unwrap();
    model.set_value(Parameter::NegativeSlewRate, 1.0).unwrap();
    let mut circuit = configurable_op_amp(model, 20.0, 1000.0, true, true);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    let allows_step = |solver: &Solver| {
        let mut candidate = vec![0.0; solver.solution.len()];
        solver.exact_op_amp.as_ref().unwrap().advance(
            &solver.branches,
            &mut candidate,
            solver.settings.step(),
        )
    };
    for expected in [5.0, 10.0] {
        assert!(allows_step(&solver));
        near(step(&mut solver).voltage(OUTPUT).unwrap(), expected, 1e-12);
    }
    assert!(!allows_step(&solver));
    near(step(&mut solver).voltage(OUTPUT).unwrap(), 10.5, 1e-12);
    near(solver.branches[0].as_ref().unwrap().state[0], 15.0, 1e-12);
    circuit.nodes[1].analog.set_value(Part::DcRail, 0.0);
    solver = solver.after_switch(&circuit);
    assert!(!allows_step(&solver));
    near(step(&mut solver).voltage(OUTPUT).unwrap(), 10.0, 1e-12);
    assert!(allows_step(&solver));
    near(step(&mut solver).voltage(OUTPUT).unwrap(), 5.0, 1e-12);
    near(
        step(&mut solver).voltage(OUTPUT).unwrap(),
        (-1.0_f64).exp(),
        1e-12,
    );
}

#[test]
fn configurable_op_amp_small_signal_settling_uses_gain_and_bandwidth() {
    use super::op_amp::{Effect, OpAmpSettings, Parameter};
    let mut model = OpAmpSettings::default();
    model.set_enabled(Effect::Bandwidth, true);
    model.set_enabled(Effect::FiniteGain, true);
    model.set_value(Parameter::Gain, 9.0).unwrap();
    model
        .set_value(Parameter::UnityGainBandwidth, 0.9e6 / TAU)
        .unwrap();
    let mut circuit = configurable_op_amp(model, 2.0, 1000.0, false, true);
    let exact = 1.8 * (1.0 - (-5.0_f64).exp());
    let settings = circuit.analog.as_mut().unwrap();
    settings.integration = Integration::ExactRcRl;
    near(
        step(&mut solve(&circuit)).voltage(OUTPUT).unwrap(),
        exact,
        1e-14,
    );

    let mut previous_error = f64::INFINITY;
    for dt_nanos in [5000, 1000, 100] {
        let settings = circuit.analog.as_mut().unwrap();
        settings.integration = Integration::Trapezoidal;
        settings.step_ns = dt_nanos;
        let count = 5000 / dt_nanos;
        let mut solver = solve(&circuit);
        for _ in 0..count {
            assert!(solver.advance());
        }
        let value = solver.sample_with_flow(false).voltage(OUTPUT).unwrap();
        let expected = 1.8 * (1.0 - (1.0 + f64::from(dt_nanos) / 1000.0).powi(-(count as i32)));
        near(value, expected, 1e-14);
        let error = (value - exact).abs();
        assert!(error < previous_error);
        previous_error = error;
    }
}

#[test]
fn hybrid_controlled_sources_drive_a_two_pole_response() {
    let sense = Point(40, 80);
    let driver = Point(60, 0);
    let buffer = Point(180, 0);
    let last = Point(240, 0);
    for (kind, value, equilibrium, voltage_output) in [
        (Part::Vcvs, 1.5, 3.0, true),
        (Part::Vccs, 0.0015, -3.0, false),
        (Part::Ccvs, 1500.0, 3.0, true),
        (Part::Cccs, 1.5, 3.0, false),
        (Part::CciiPlus, 0.0, 2.0, false),
        (Part::CciiMinus, 0.0, -2.0, false),
    ] {
        let drive_point = if voltage_output { driver } else { OUTPUT };
        let device = match kind {
            Part::Vcvs | Part::Vccs => valued(kind, &[INPUT, GND, drive_point, GND], value),
            Part::Cccs | Part::Ccvs => valued(kind, &[sense, GND, drive_point, GND], value),
            _ => component(kind, &[sense, INPUT, drive_point]),
        };
        let sense_feed = if matches!(kind, Part::CciiPlus | Part::CciiMinus) {
            [sense, GND]
        } else {
            [INPUT, sense]
        };
        let first_resistor = if voltage_output {
            [driver, OUTPUT]
        } else {
            [OUTPUT, GND]
        };
        let mut circuit = circuit(vec![
            rail(INPUT, 2.0),
            device,
            valued(Part::Resistor, &sense_feed, 1000.0),
            valued(Part::Resistor, &first_resistor, 1000.0),
            valued(Part::Capacitor, &[OUTPUT, GND], 0.004),
            valued(Part::Vcvs, &[OUTPUT, GND, buffer, GND], 1.0),
            valued(Part::Resistor, &[buffer, last], 1000.0),
            valued(Part::Capacitor, &[last, GND], 0.004),
        ]);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut solver = solve(&circuit);
        assert!(solver.exact.is_some(), "{kind:?}");
        for _ in 0..12 {
            let sample = step(&mut solver);
            let z = sample.time / 4e-6;
            let decay = (-z).exp();
            near(
                sample.voltage(OUTPUT).unwrap(),
                equilibrium * (1.0 - decay),
                1e-13,
            );
            near(
                sample.voltage(last).unwrap(),
                equilibrium * (1.0 - (1.0 + z) * decay),
                1e-13,
            );
            near(
                sample.currents[7].unwrap(),
                equilibrium * z * decay / 1000.0,
                1e-15,
            );
        }
    }
}

#[test]
fn hybrid_ohmmeter_keeps_its_test_current_in_the_exact_rhs() {
    let mut circuit = circuit(vec![
        valued(Part::Ohmmeter, &[OUTPUT, GND], 10.0),
        valued(Part::Resistor, &[OUTPUT, GND], 1000.0),
        valued(Part::Capacitor, &[OUTPUT, GND], 0.004),
    ]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    assert!(solver.exact.is_some());
    for _ in 0..10 {
        let sample = step(&mut solver);
        near(
            sample.voltage(OUTPUT).unwrap(),
            10.0 * (-sample.time / 4e-6).exp_m1(),
            1e-13,
        );
        near(sample.currents[0].unwrap(), 0.01, 1e-15);
    }
}

#[test]
fn hybrid_integrates_the_existing_sampled_sweep_fm_and_antenna_signals() {
    for kind in [Part::Sweep, Part::Fm, Part::Antenna] {
        let mut source = component(kind, &[INPUT]);
        source.analog.set_frequency(17_000.0);
        if kind == Part::Sweep {
            source.analog.set_extra(kind, 2, 0.0001);
        }
        let mut circuit = circuit(vec![
            source,
            valued(Part::Resistor, &[INPUT, OUTPUT], 1000.0),
            valued(Part::Capacitor, &[OUTPUT, GND], 0.004),
        ]);
        let mut numerical = solve(&circuit);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut hybrid = solve(&circuit);
        assert!(hybrid.exact.is_some(), "{kind:?}");
        let gain = -(-hybrid.settings.step() / 4e-6).exp_m1();
        let mut expected = 0.0;
        for index in 0..200 {
            if index == 37 {
                hybrid = hybrid.after_switch(&circuit);
            }
            let drive = step(&mut numerical).voltage(INPUT).unwrap();
            let sample = step(&mut hybrid);
            expected += gain * (drive - expected);
            near(sample.voltage(INPUT).unwrap(), drive, 1e-14);
            near(sample.voltage(OUTPUT).unwrap(), expected, 1e-13);
            near(
                sample.currents[2].unwrap(),
                (drive - expected) / 1000.0,
                1e-15,
            );
        }
    }
}

#[test]
fn hybrid_battery_polarization_and_load_capacitance_settle_in_two_modes() {
    let mut battery = valued(Part::Battery, &[INPUT, GND], 0.0);
    for (field, value) in [(0, 1.0), (1, 1.0), (2, 1e-6)] {
        battery.analog.set_extra(Part::Battery, field, value);
    }
    let mut circuit = circuit(vec![battery, valued(Part::Capacitor, &[INPUT, GND], 1.0)]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    assert!(solver.exact.is_some());
    let open_circuit = 4.2;
    let slow = (-3.0 + 5.0_f64.sqrt()) / 2.0;
    let fast = (-3.0 - 5.0_f64.sqrt()) / 2.0;
    let a = open_circuit * (1.0 + fast) / (slow - fast);
    let b = -open_circuit - a;
    for _ in 0..12 {
        let sample = step(&mut solver);
        let elapsed = sample.time * 1e6;
        let slow_response = a * (slow * elapsed).exp();
        let fast_response = b * (fast * elapsed).exp();
        let voltage_deviation = slow_response + fast_response;
        let slope = slow * slow_response + fast * fast_response;
        let branch = solver.branches[0].as_ref().unwrap();
        near(
            sample.voltage(INPUT).unwrap(),
            open_circuit + voltage_deviation,
            1e-13,
        );
        near(sample.currents[0].unwrap(), -slope, 1e-13);
        near(sample.currents[1].unwrap(), slope, 1e-13);
        near(branch.state[1], voltage_deviation + slope, 1e-13);
        assert_eq!(branch.state[0], 1.0);
    }
}

#[test]
fn hybrid_finite_battery_holds_open_circuit_voltage_and_updates_charge_at_step_end() {
    let capacity = 2e-7;
    let mut battery = valued(Part::Battery, &[INPUT, GND], capacity);
    for (field, value) in [(0, 0.2), (1, 1.0), (2, 4e-6)] {
        battery.analog.set_extra(Part::Battery, field, value);
    }
    let mut circuit = circuit(vec![battery, valued(Part::Resistor, &[INPUT, GND], 1.8)]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    let dt = solver.settings.step();
    let mut polarization = 0.0;
    let mut charge = 1.0;
    let mut load = 1.8;
    let mut below_knee = false;
    for index in 0..10 {
        if index == 6 {
            load = 4.8;
            circuit.nodes[1].analog.set_value(Part::Resistor, load);
            solver = solver.after_switch(&circuit);
        }
        assert!((0.9..=1.0).contains(&charge));
        let open_circuit = if charge >= 0.95 {
            4.15 + (charge - 0.95)
        } else {
            below_knee = true;
            4.08 + 1.4 * (charge - 0.9)
        };
        let combined = 0.2 + load;
        let target = -open_circuit / (combined + 1.0);
        let tau = 4e-6 / (1.0 + combined.recip());
        polarization = target + (polarization - target) * (-dt / tau).exp();
        let current = -(open_circuit + polarization) / combined;
        charge += current * dt / (3600.0 * capacity);
        let sample = step(&mut solver);
        assert!(solver.exact.is_some() && solver.factor.is_none());
        let branch = solver.branches[0].as_ref().unwrap();
        near(sample.voltage(INPUT).unwrap(), -load * current, 1e-13);
        near(sample.currents[0].unwrap(), current, 1e-13);
        near(branch.state[1], polarization, 1e-13);
        near(branch.state[2], current - polarization, 1e-13);
        near(branch.state[0], charge, 1e-14);
    }
    assert!(below_knee);
}

#[test]
fn hybrid_battery_restores_the_numerical_companion_when_exact_setup_fails() {
    let other = Point(80, 80);
    let mut battery = valued(Part::Battery, &[INPUT, GND], 1e-6);
    battery.analog.set_extra(Part::Battery, 2, 1e-6);
    let mut circuit = circuit(vec![
        battery,
        valued(Part::Resistor, &[INPUT, GND], 1.0),
        valued(Part::SquareRail, &[other], 1.0),
        valued(Part::Capacitor, &[other, GND], 0.01),
    ]);
    let mut numerical = solve(&circuit);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut hybrid = solve(&circuit);
    assert!(hybrid.exact.is_none());
    for _ in 0..10 {
        let left = step(&mut numerical);
        let right = step(&mut hybrid);
        near(
            left.voltage(INPUT).unwrap(),
            right.voltage(INPUT).unwrap(),
            1e-14,
        );
        near(left.currents[0].unwrap(), right.currents[0].unwrap(), 1e-14);
    }
}

#[test]
fn hybrid_fuse_latches_and_carries_capacitor_state_into_the_open_region() {
    let limit = 6e-6;
    let mut fuse = valued(Part::Fuse, &[INPUT, OUTPUT], 1.0);
    fuse.analog.set_extra(Part::Fuse, 0, limit);
    let mut circuit = circuit(vec![
        rail(INPUT, 2.0),
        fuse,
        valued(Part::Resistor, &[OUTPUT, GND], 1.0),
        valued(Part::Capacitor, &[OUTPUT, GND], 1.0),
    ]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    assert!(matches!(solver.exact, Some(StoragePlan::Switched(_))));
    let dt = solver.settings.step();
    let mut voltage = 0.0;
    let mut current: f64 = 0.0;
    let mut heat = 0.0;
    let mut opened = false;
    for _ in 0..16 {
        heat = (heat + dt * (current * current - limit / 3.0)).max(0.0);
        opened |= heat > limit;
        let g = if opened { 1e-9 } else { 1.0 };
        let target = 2.0 * g / (1.0 + g);
        voltage = target + (voltage - target) * (-dt * (1.0 + g) / 1e-6).exp();
        current = g * (2.0 - voltage);
        let sample = step(&mut solver);
        near(sample.voltage(OUTPUT).unwrap(), voltage, 1e-13);
        near(sample.currents[1].unwrap(), current, 1e-13);
        near(solver.branches[1].as_ref().unwrap().state[0], heat, 1e-15);
        assert_eq!(sample.switches[1], Some(u64::from(opened)));
    }
    assert!(opened);
}

#[test]
fn hybrid_spark_gap_reuses_regions_without_reusing_old_periodic_state() {
    let other = Point(220, 0);
    for two_states in [false, true] {
        let mut source = valued(Part::SquareRail, &[INPUT], 0.25);
        source.analog.set_frequency(50_000.0);
        source.analog.set_extra(Part::SquareRail, 0, 5.0);
        let mut gap = valued(Part::SparkGap, &[OUTPUT, GND], 1.0);
        gap.analog.set_extra(Part::SparkGap, 0, 100.0);
        gap.analog.set_extra(Part::SparkGap, 2, 0.01);
        let mut circuit = circuit(vec![
            source,
            valued(Part::Resistor, &[INPUT, OUTPUT], 1000.0),
            gap,
            valued(Part::Capacitor, &[OUTPUT, GND], 0.005),
        ]);
        if two_states {
            circuit.nodes.extend([
                valued(Part::Resistor, &[INPUT, other], 1000.0),
                valued(Part::Capacitor, &[other, GND], 0.005),
            ]);
        }
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut solver = solve(&circuit);
        assert!(matches!(solver.exact, Some(StoragePlan::Switched(_))));
        let mut voltage: f64 = 0.0;
        let mut other_voltage = 0.0;
        let mut closed = false;
        let mut current: f64 = 0.0;
        let dt = solver.settings.step();
        for index in 0..32 {
            closed = voltage.abs() > 1.0 || (closed && current.abs() >= 0.01);
            assert_eq!(closed, index % 2 != 0);
            let g = if closed { 0.01 } else { 1e-9 };
            let drive = if index % 4 < 2 { 5.25 } else { 4.75 };
            let target = drive * 0.001 / (0.001 + g);
            voltage = target + (voltage - target) * (-dt * (0.001 + g) / 5e-9).exp();
            other_voltage = drive + (other_voltage - drive) * (-dt / 5e-6).exp();
            current = g * voltage;
            let sample = step(&mut solver);
            assert_eq!(sample.switches[2], Some(u64::from(closed)));
            near(sample.voltage(OUTPUT).unwrap(), voltage, 1e-13);
            near(sample.currents[2].unwrap(), current, 1e-15);
            if two_states {
                near(sample.voltage(other).unwrap(), other_voltage, 1e-13);
            }
        }
    }
}

#[test]
fn hybrid_protection_fallback_updates_fuse_heat_only_once() {
    let other = Point(80, 80);
    let mut fuse = valued(Part::Fuse, &[INPUT, GND], 1.0);
    fuse.analog.set_extra(Part::Fuse, 0, 1e-4);
    let mut circuit = circuit(vec![
        rail(INPUT, 2.0),
        fuse,
        valued(Part::SquareRail, &[other], 1.0),
        valued(Part::Capacitor, &[other, GND], 0.01),
    ]);
    let mut numerical = solve(&circuit);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut hybrid = solve(&circuit);
    assert!(matches!(hybrid.exact, Some(StoragePlan::Switched(_))));
    for _ in 0..12 {
        let expected = step(&mut numerical);
        let actual = step(&mut hybrid);
        assert_eq!(actual.switches[1], expected.switches[1]);
        assert_eq!(
            hybrid.branches[1].as_ref().unwrap().state,
            numerical.branches[1].as_ref().unwrap().state
        );
    }
}

#[test]
fn hybrid_voltage_controlled_switches_integrate_sampled_contacts_and_report_pin_currents() {
    let control = Point(220, 0);
    let alternate = Point(320, 0);
    let frequency = 19_000.0;
    for kind in [Part::AnalogSwitch, Part::AnalogSwitchSpdt] {
        for inverted in [false, true] {
            let mut gate = valued(Part::SquareVoltage, &[GND, control], 2.5);
            gate.analog.set_extra(Part::SquareVoltage, 0, 2.5);
            gate.analog.set_frequency(frequency);
            let pins = if kind == Part::AnalogSwitch {
                vec![INPUT, OUTPUT, control]
            } else {
                vec![OUTPUT, INPUT, alternate, control]
            };
            let mut switch = valued(kind, &pins, 100.0);
            switch.analog.set_extra(kind, 0, 1000.0);
            switch.analog.set_extra(kind, 1, -2.5);
            switch.analog.set_extra(kind, 2, f64::from(inverted));
            switch.analog.set_extra(kind, 3, 0.0);
            let mut circuit = circuit(vec![
                gate,
                rail(INPUT, 5.0),
                rail(alternate, 1.0),
                switch,
                valued(Part::Resistor, &[OUTPUT, GND], 200.0),
                valued(Part::Capacitor, &[OUTPUT, GND], 0.035),
            ]);
            circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
            let mut solver = solve(&circuit);
            assert!(matches!(solver.exact, Some(StoragePlan::Switched(_))));
            let dt = solver.settings.step();
            let mut voltage = 0.0;
            let mut time = 0.0;
            let mut crossed_edge = false;
            let selected = |time: f64| ((frequency * time).rem_euclid(1.0) > 0.5) ^ inverted;
            for _ in 0..128 {
                let first = selected(time);
                let g1 = if first { 0.01 } else { 0.001 };
                let g2 = if kind == Part::AnalogSwitchSpdt {
                    if first { 0.001 } else { 0.01 }
                } else {
                    0.0
                };
                let total = g1 + g2 + 0.005;
                let target = (5.0 * g1 + g2) / total;
                voltage = target + (voltage - target) * (-dt * total / 35e-9).exp();
                time += dt;
                crossed_edge |= first != selected(time);
                let sample = step(&mut solver);
                assert_eq!(sample.time, time);
                assert!(matches!(solver.nonlinear_reduction, DeferredNewton));
                near(sample.voltage(OUTPUT).unwrap(), voltage, 2e-12);
                let i1 = g1 * (voltage - 5.0);
                let i2 = g2 * (voltage - 1.0);
                if kind == Part::AnalogSwitchSpdt {
                    assert_eq!(sample.switches[3], Some(u64::from(!first)));
                    near(sample.currents[3].unwrap(), i1 + i2, 2e-14);
                    near(sample.pin_currents[3][1], -i1, 2e-14);
                    near(sample.pin_currents[3][2], -i2, 2e-14);
                } else {
                    near(sample.currents[3].unwrap(), -i1, 2e-14);
                    near(sample.pin_currents[3][1], i1, 2e-14);
                }
                near(sample.pin_currents[3].iter().sum(), 0.0, 1e-17);
            }
            assert!(crossed_edge);
        }
    }
}

#[test]
fn hybrid_voltage_controlled_switch_uses_numerical_solver_for_dynamic_control() {
    let control = Point(220, 0);
    let mut circuit = circuit(vec![
        rail(INPUT, 5.0),
        valued(Part::Resistor, &[INPUT, control], 100.0),
        valued(Part::Resistor, &[control, GND], 200.0),
        valued(Part::AnalogSwitch, &[INPUT, OUTPUT, control], 100.0),
        valued(Part::Capacitor, &[OUTPUT, GND], 0.01),
        valued(Part::Capacitor, &[control, GND], 0.02),
    ]);
    let mut numerical = solve(&circuit);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut hybrid = solve(&circuit);
    assert!(!matches!(hybrid.exact, Some(StoragePlan::Switched(_))));
    for _ in 0..16 {
        step(&mut numerical);
        step(&mut hybrid);
        assert_eq!(hybrid.solution, numerical.solution);
    }
}

#[test]
fn hybrid_divider_control_resumes_after_a_threshold_ambiguous_sample() {
    let gate = Point(220, 0);
    let bias = Point(320, 0);
    let middle = Point(420, 0);
    let control = Point(520, 0);
    let frequency = 19_000.0;
    let mut clock = valued(Part::SquareRail, &[gate], 2.5);
    clock.analog.set_frequency(frequency);
    clock.analog.set_extra(Part::SquareRail, 0, 2.5);
    let mut switch = valued(Part::AnalogSwitch, &[INPUT, OUTPUT, control], 100.0);
    switch.analog.set_extra(Part::AnalogSwitch, 1, -0.6);
    let mut circuit = circuit(vec![
        clock,
        rail(bias, -3.0),
        rail(INPUT, 5.0),
        valued(Part::Resistor, &[gate, middle], 100.0),
        valued(Part::Resistor, &[bias, middle], 100.0),
        valued(Part::Resistor, &[middle, control], 100.0),
        valued(Part::Resistor, &[control, GND], 100.0),
        switch,
        valued(Part::Capacitor, &[OUTPUT, GND], 0.05),
    ]);
    let mut numerical = solve(&circuit);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut hybrid = solve(&circuit);
    assert!(
        matches!(hybrid.exact, Some(StoragePlan::Switched(_)))
            && matches!(hybrid.nonlinear_reduction, DeferredNewton)
    );
    let dt = hybrid.settings.step();
    let on = 0.01;
    let bleed = 1e-10;
    let equilibrium = 5.0 * on / (on + bleed);
    let decay = (-dt * (on + bleed) / 50e-9).exp();
    let mut previous = 0.0;
    let mut fallback = false;
    let mut resumed = false;
    for _ in 0..64 {
        if (frequency * hybrid.time).rem_euclid(1.0) <= 0.5 {
            let actual = step(&mut hybrid);
            near(
                actual.voltage(OUTPUT).unwrap(),
                equilibrium + (previous - equilibrium) * decay,
                3e-12,
            );
            previous = actual.voltage(OUTPUT).unwrap();
            resumed |= fallback;
        } else {
            numerical.branches.clone_from(&hybrid.branches);
            numerical.solution.clone_from(&hybrid.solution);
            numerical.time = hybrid.time;
            let expected = step(&mut numerical);
            let actual = step(&mut hybrid);
            assert!(!matches!(hybrid.nonlinear_reduction, DeferredNewton));
            near(
                actual.voltage(OUTPUT).unwrap(),
                expected.voltage(OUTPUT).unwrap(),
                1e-12,
            );
            near(actual.voltage(control).unwrap(), -0.6, 1e-13);
            previous = actual.voltage(OUTPUT).unwrap();
            fallback = true;
        }
    }
    assert!(fallback && resumed);
}

#[test]
fn hybrid_tri_state_buffer_integrates_both_enable_regions_and_data_levels() {
    let enable = Point(220, 0);
    let control = Point(320, 0);
    let drive = Point(420, 0);
    let gate_frequency = 19_000.0;
    let data_frequency = 29_000.0;
    let clock = |pin, frequency| {
        let mut source = valued(Part::SquareRail, &[pin], 2.5);
        source.analog.set_extra(Part::SquareRail, 0, 2.5);
        source.analog.set_frequency(frequency);
        source
    };
    let mut buffer = valued(Part::TriStateBuffer, &[control, drive, enable], 100.0);
    buffer.analog.set_extra(Part::TriStateBuffer, 0, 5000.0);
    buffer.analog.set_extra(Part::TriStateBuffer, 1, 1000.0);
    let mut circuit = circuit(vec![
        clock(INPUT, data_frequency),
        clock(enable, gate_frequency),
        valued(Part::Resistor, &[INPUT, control], 1000.0),
        valued(Part::Resistor, &[control, GND], 3000.0),
        buffer,
        valued(Part::Resistor, &[drive, OUTPUT], 1000.0),
        valued(Part::Capacitor, &[OUTPUT, GND], 0.005),
    ]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut hybrid = solve(&circuit);
    assert!(matches!(hybrid.exact, Some(StoragePlan::Switched(_))));
    let dt = hybrid.settings.step();
    let mut time = 0.0_f64;
    let mut capacitor = 0.0;
    let mut observed = [false; 4];
    for _ in 0..128 {
        let enabled = (gate_frequency * time).rem_euclid(1.0) <= 0.5;
        let high = (data_frequency * time).rem_euclid(1.0) <= 0.5;
        observed[usize::from(enabled) | (usize::from(high) << 1)] = true;
        let resistance: f64 = if enabled { 100.0 } else { 5000.0 };
        let output_resistance = 1.0 / (resistance.recip() + 0.001);
        let drive = if high { 5.0 } else { 0.0 };
        let equilibrium = drive * output_resistance / resistance;
        let load_resistance = 1000.0 + output_resistance;
        capacitor =
            equilibrium + (capacitor - equilibrium) * (-dt / (5e-9 * load_resistance)).exp();
        let current = (equilibrium - capacitor) / load_resistance;
        time += dt;
        let sample = step(&mut hybrid);
        assert_eq!(sample.time, time);
        assert!(matches!(hybrid.nonlinear_reduction, DeferredNewton));
        near(sample.voltage(OUTPUT).unwrap(), capacitor, 2e-12);
        near(sample.pin_currents[4][1], -current, 2e-14);
    }
    assert_eq!(observed, [true; 4]);
}

#[test]
fn hybrid_tri_state_buffer_falls_back_for_storage_coupled_data() {
    let mut circuit = circuit(vec![
        rail(INPUT, 5.0),
        valued(Part::Resistor, &[INPUT, OUTPUT], 100.0),
        valued(Part::Capacitor, &[OUTPUT, GND], 0.05),
        valued(Part::TriStateBuffer, &[OUTPUT, Point(320, 0), INPUT], 100.0),
    ]);
    let mut numerical = solve(&circuit);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut hybrid = solve(&circuit);
    assert!(!matches!(hybrid.exact, Some(StoragePlan::Switched(_))));
    for _ in 0..16 {
        step(&mut numerical);
        step(&mut hybrid);
        assert_eq!(hybrid.solution, numerical.solution);
    }
}

#[test]
fn hybrid_feed_forward_buffers_match_delay_history_and_closed_form_load() {
    let trigger_output = Point(220, 0);
    let divider = Point(320, 0);
    let drive = Point(420, 0);
    for resistive_link in [false, true] {
        let mut clock = valued(Part::SquareRail, &[INPUT], 2.5);
        clock.analog.set_extra(Part::SquareRail, 0, 2.5);
        clock.analog.set_frequency(12_000.0);
        let delay_input = if resistive_link {
            divider
        } else {
            trigger_output
        };
        let mut circuit = circuit(vec![
            clock,
            // Deliberately put the consumer before its driver in the netlist.
            valued(Part::DelayBuffer, &[delay_input, drive], 20.0),
            valued(Part::Schmitt, &[INPUT, trigger_output], 0.0004),
            valued(Part::Resistor, &[drive, OUTPUT], 1000.0),
            valued(Part::Capacitor, &[OUTPUT, GND], 0.005),
        ]);
        if resistive_link {
            circuit.nodes.extend([
                valued(Part::Resistor, &[trigger_output, divider], 1000.0),
                valued(Part::Resistor, &[divider, GND], 3000.0),
            ]);
        }
        let mut numerical = solve(&circuit);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut hybrid = solve(&circuit);
        assert!(matches!(hybrid.exact, Some(StoragePlan::Switched(_))));
        let decay = (-hybrid.settings.step() / 5e-6).exp();
        let mut load = 0.0;
        let mut levels = [false; 2];
        for _ in 0..96 {
            let expected = step(&mut numerical);
            let actual = step(&mut hybrid);
            let output = expected.voltage(drive).unwrap();
            load = output + (load - output) * decay;
            levels[usize::from(output > 0.0)] = true;
            assert!(matches!(hybrid.nonlinear_reduction, DeferredNewton));
            assert_eq!(actual.time, expected.time);
            near(
                actual.voltage(trigger_output).unwrap(),
                expected.voltage(trigger_output).unwrap(),
                1e-13,
            );
            near(actual.voltage(drive).unwrap(), output, 1e-13);
            near(actual.voltage(OUTPUT).unwrap(), load, 2e-12);
            assert_eq!(
                hybrid.branches[1].as_ref().unwrap().state[..3],
                numerical.branches[1].as_ref().unwrap().state[..3]
            );
        }
        assert_eq!(levels, [true; 2]);
    }
}

#[test]
fn hybrid_sampled_control_cycle_stays_on_the_numerical_solver() {
    let drive = Point(220, 0);
    let feedback = Point(320, 0);
    let mut circuit = circuit(vec![
        valued(Part::DelayBuffer, &[drive, feedback], 20.0),
        valued(Part::Schmitt, &[feedback, drive], 0.0004),
        valued(Part::Resistor, &[drive, OUTPUT], 1000.0),
        valued(Part::Capacitor, &[OUTPUT, GND], 0.005),
    ]);
    let mut numerical = solve(&circuit);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut hybrid = solve(&circuit);
    assert!(!matches!(hybrid.exact, Some(StoragePlan::Switched(_))));
    for _ in 0..16 {
        step(&mut numerical);
        step(&mut hybrid);
        assert_eq!(hybrid.solution, numerical.solution);
    }
}

#[test]
fn hybrid_delay_buffer_rejects_short_pulses_and_preserves_pending_delay_on_rebuild() {
    let drive = Point(220, 0);
    let divider = Point(320, 0);
    for duty in [20.0, 50.0] {
        let mut clock = valued(Part::SquareRail, &[INPUT], 2.5);
        clock.analog.set_extra(Part::SquareRail, 0, 2.5);
        clock.analog.set_extra(Part::SquareRail, 2, duty);
        clock.analog.set_frequency(12_000.0);
        let mut buffer = valued(Part::DelayBuffer, &[divider, drive], 20.0);
        buffer.analog.set_extra(Part::DelayBuffer, 0, 1.25);
        let mut circuit = circuit(vec![
            clock,
            valued(Part::Resistor, &[INPUT, divider], 1000.0),
            valued(Part::Resistor, &[divider, GND], 1000.0),
            buffer,
            valued(Part::Resistor, &[drive, OUTPUT], 100.0),
            valued(Part::Capacitor, &[OUTPUT, GND], 0.05),
        ]);
        let mut numerical = solve(&circuit);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut hybrid = solve(&circuit);
        assert!(matches!(hybrid.exact, Some(StoragePlan::Switched(_))));
        let decay = (-hybrid.settings.step() / 5e-6).exp();
        let mut capacitor = 0.0;
        let mut high_seen = false;
        let mut fell_after_high = false;
        for index in 0..96 {
            if index == 3 {
                // Rebuild between the initial input edge and the propagation deadline.
                let before = hybrid.branches[3].as_ref().unwrap().state;
                hybrid = hybrid.after_switch(&circuit);
                assert_eq!(hybrid.branches[3].as_ref().unwrap().state, before);
            }
            let reference = step(&mut numerical);
            let actual = step(&mut hybrid);
            assert!(matches!(hybrid.nonlinear_reduction, DeferredNewton));
            assert_eq!(actual.time, reference.time);
            let output = reference.voltage(drive).unwrap();
            capacitor = output + (capacitor - output) * decay;
            fell_after_high |= high_seen && output == 0.0;
            high_seen |= output > 0.0;
            near(actual.voltage(drive).unwrap(), output, 1e-13);
            near(actual.voltage(OUTPUT).unwrap(), capacitor, 2e-12);
            near(
                actual.pin_currents[3][1],
                (capacitor - output) / 100.0,
                2e-14,
            );
        }
        assert_eq!(high_seen, duty == 50.0);
        assert_eq!(fell_after_high, duty == 50.0);
    }
}

#[test]
fn hybrid_schmitt_preserves_hysteresis_and_slew_in_a_loaded_output() {
    let drive = Point(220, 0);
    let frequency = 19_000.0;
    for kind in [Part::Schmitt, Part::InvertingSchmitt] {
        let mut input = valued(Part::TriangleVoltage, &[INPUT, GND], 2.5);
        input.analog.set_frequency(frequency);
        input.analog.set_extra(Part::TriangleVoltage, 0, 2.5);
        let mut circuit = circuit(vec![
            input,
            valued(kind, &[INPUT, drive], 0.00012),
            valued(Part::Resistor, &[drive, OUTPUT], 100.0),
            valued(Part::Capacitor, &[OUTPUT, GND], 0.05),
        ]);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut solver = solve(&circuit);
        assert!(matches!(solver.exact, Some(StoragePlan::Switched(_))));
        let dt = solver.settings.step();
        let mut time = 0.0_f64;
        let mut latch = false;
        let mut levels_in_band = [false; 2];
        let mut voltage = 0.0;
        let mut output = 0.0_f64;
        for _ in 0..128 {
            let phase = (frequency * time).rem_euclid(1.0);
            let input = 5.0 - 10.0 * (phase - 0.5).abs();
            latch = if latch { input <= 3.33 } else { input < 1.66 };
            if (1.66..3.33).contains(&input) {
                levels_in_band[usize::from(latch)] = true;
            }
            let target: f64 = if latch ^ (kind == Part::Schmitt) {
                5.0
            } else {
                0.0
            };
            let step_limit = 0.00012 * dt * 1e9;
            output = target.clamp(output - step_limit, output + step_limit);
            voltage = output + (voltage - output) * (-dt / 5e-6).exp();
            time += dt;
            let sample = step(&mut solver);
            assert_eq!(sample.time, time);
            assert!(matches!(solver.nonlinear_reduction, DeferredNewton));
            assert_eq!(solver.branches[1].as_ref().unwrap().state[0] != 0.0, latch);
            near(sample.voltage(drive).unwrap(), output, 1e-13);
            near(sample.voltage(OUTPUT).unwrap(), voltage, 2e-12);
            near(sample.pin_currents[1][1], (voltage - output) / 100.0, 2e-14);
        }
        assert_eq!(levels_in_band, [true, true]);
    }
}

#[test]
fn hybrid_schmitt_uses_the_numerical_companion_for_an_imposed_capacitor_voltage() {
    let mut circuit = circuit(vec![
        rail(INPUT, 5.0),
        valued(Part::Schmitt, &[INPUT, OUTPUT], 0.00012),
        valued(Part::Capacitor, &[OUTPUT, GND], 0.05),
    ]);
    let mut reference = solve(&circuit);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut hybrid = solve(&circuit);
    assert!(matches!(hybrid.exact, Some(StoragePlan::Switched(_))));
    for _ in 0..16 {
        step(&mut reference);
        step(&mut hybrid);
        assert_eq!(hybrid.solution, reference.solution);
    }
    assert!(!matches!(hybrid.nonlinear_reduction, DeferredNewton));
}

#[test]
fn hybrid_open_collector_comparator_integrates_the_sampled_differential_region() {
    let clock = Point(220, 0);
    let positive = Point(320, 0);
    let negative = Point(420, 0);
    let frequency = 19_000.0;
    let mut gate = valued(Part::SquareRail, &[clock], 2.5);
    gate.analog.set_extra(Part::SquareRail, 0, 2.5);
    gate.analog.set_frequency(frequency);
    let mut comparator = valued(Part::Comparator, &[negative, positive, OUTPUT], 100.0);
    comparator.analog.set_extra(Part::Comparator, 0, 1e9);
    let mut circuit = circuit(vec![
        gate,
        rail(INPUT, 5.0),
        valued(Part::Resistor, &[clock, positive], 1000.0),
        valued(Part::Resistor, &[positive, GND], 1000.0),
        valued(Part::Resistor, &[INPUT, negative], 3000.0),
        valued(Part::Resistor, &[negative, GND], 1000.0),
        comparator,
        valued(Part::Resistor, &[INPUT, OUTPUT], 1000.0),
        valued(Part::Capacitor, &[OUTPUT, GND], 0.005),
    ]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    assert!(matches!(solver.exact, Some(StoragePlan::Switched(_))));
    let dt = solver.settings.step();
    let mut voltage = 0.0;
    let mut time = 0.0;
    let mut crossed_edge = false;
    let clock_high = |time: f64| (frequency * time).rem_euclid(1.0) <= 0.5;
    for _ in 0..96 {
        let high = clock_high(time);
        let g = if high { 0.01 } else { 1e-9 };
        let target = 0.005 / (0.001 + g);
        voltage = target + (voltage - target) * (-dt * (0.001 + g) / 5e-9).exp();
        time += dt;
        crossed_edge |= high != clock_high(time);
        let sample = step(&mut solver);
        assert_eq!(sample.time, time);
        assert!(matches!(solver.nonlinear_reduction, DeferredNewton));
        near(sample.voltage(OUTPUT).unwrap(), voltage, 2e-12);
        near(sample.currents[6].unwrap(), g * voltage, 2e-14);
        near(sample.pin_currents[6][2], g * voltage, 2e-14);
        near(sample.voltage(negative).unwrap(), 1.25, 2e-13);
    }
    assert!(crossed_edge);
}

#[test]
fn hybrid_comparator_uses_numerical_solver_for_an_input_with_storage() {
    let control = Point(220, 0);
    let mut circuit = circuit(vec![
        rail(INPUT, 5.0),
        valued(Part::Resistor, &[INPUT, control], 1000.0),
        valued(Part::Capacitor, &[control, GND], 0.05),
        valued(Part::Resistor, &[INPUT, OUTPUT], 1000.0),
        valued(Part::Comparator, &[GND, control, OUTPUT], 100.0),
        valued(Part::Capacitor, &[OUTPUT, GND], 0.005),
    ]);
    let mut numerical = solve(&circuit);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut hybrid = solve(&circuit);
    assert!(!matches!(hybrid.exact, Some(StoragePlan::Switched(_))));
    for _ in 0..16 {
        step(&mut numerical);
        step(&mut hybrid);
        assert_eq!(hybrid.solution, numerical.solution);
    }
}

#[test]
fn hybrid_reduces_zener_breakdown_and_the_certified_tunnel_load_line() {
    for (kind, drive, resistance, lower, upper) in [
        (Part::Zener, -8.0, 150.0, -6.5, -5.0),
        (Part::Zener, -3.0, 150.0, -3.0, -2.9),
        (Part::Zener, 1.0, 150.0, 0.3, 0.7),
        (Part::TunnelDiode, 0.26, 25.0, 0.15, 0.23),
    ] {
        let mut circuit = circuit(vec![
            rail(INPUT, drive),
            valued(Part::Resistor, &[INPUT, OUTPUT], resistance),
            component(kind, &[OUTPUT, GND]),
        ]);
        let mut numerical = solve(&circuit);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut hybrid = solve(&circuit);
        assert!(matches!(hybrid.nonlinear_reduction, Diode(_)));
        let expected = step(&mut numerical);
        let actual = step(&mut hybrid);
        assert!(hybrid.solve_reduced(), "{kind:?}, {drive} V");
        let voltage = actual.voltage(OUTPUT).unwrap();
        assert!((lower..upper).contains(&voltage), "{kind:?}: {voltage} V");
        near(voltage, expected.voltage(OUTPUT).unwrap(), 2e-9);
        near(
            actual.currents[2].unwrap(),
            (drive - voltage) / resistance,
            2e-14,
        );
    }
}

#[test]
fn hybrid_junction_reduction_rejects_a_reverse_gap_and_an_uncertified_tunnel_load() {
    let mut circuit = circuit(vec![
        rail(INPUT, -1e-6),
        valued(Part::Resistor, &[INPUT, OUTPUT], 150.0),
        valued(Part::Zener, &[OUTPUT, GND], 0.1),
    ]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut hybrid = solve(&circuit);
    assert!(matches!(hybrid.nonlinear_reduction, Diode(_)));
    let source = hybrid.branches[0].as_ref().unwrap().source.unwrap();
    hybrid.rhs[source] = -1e-6;
    assert!(!hybrid.solve_reduced());

    circuit.nodes[0] = rail(INPUT, 0.0);
    circuit.nodes[2] = component(Part::TunnelDiode, &[OUTPUT, GND]);
    let mut hybrid = solve(&circuit);
    assert!(!matches!(hybrid.nonlinear_reduction, Diode(_)));
    near(step(&mut hybrid).voltage(OUTPUT).unwrap(), 0.0, 1e-14);
}

#[test]
fn hybrid_varactor_reduces_the_changing_capacitance_and_preserves_history() {
    let frequency = 850_000.0;
    let mut source = valued(Part::AcRail, &[INPUT], 1.2);
    source.analog.set_frequency(frequency);
    source.analog.set_extra(Part::AcRail, 0, -0.35);
    let circuit = circuit(vec![
        source,
        valued(Part::Resistor, &[INPUT, OUTPUT], 150.0),
        valued(Part::Varactor, &[OUTPUT, GND], 30.0),
    ]);
    for integration in [Integration::Trapezoidal, Integration::BackwardEuler] {
        let settings = super::Settings {
            integration,
            step_ns: 5,
        };
        let mut numerical = Solver::new(&circuit, settings);
        let mut reduced = Solver::experimental_diode_reduction(&circuit, settings);
        assert!(matches!(reduced.nonlinear_reduction, Diode(_)));
        let mut min_voltage = 0.0_f64;
        let mut max_voltage = 0.0_f64;
        let mut min_conductance = f64::INFINITY;
        let mut max_conductance = 0.0_f64;
        for index in 0..512 {
            let expected = step(&mut numerical);
            let actual = step(&mut reduced);
            // The prepared conductance and the latest companion RHS remain
            // available after acceptance. Check the reduction can certify them.
            assert!(reduced.solve_reduced(), "sample {index}");
            let voltage = actual.voltage(OUTPUT).unwrap();
            near(voltage, expected.voltage(OUTPUT).unwrap(), 3e-9);
            near(
                actual.currents[2].unwrap(),
                expected.currents[2].unwrap(),
                1e-10,
            );
            near(
                actual.currents[2].unwrap(),
                (actual.voltage(INPUT).unwrap() - voltage) / 150.0,
                1e-13,
            );
            let conductance = reduced.branches[2].as_ref().unwrap().conductance;
            min_conductance = min_conductance.min(conductance);
            max_conductance = max_conductance.max(conductance);
            min_voltage = min_voltage.min(voltage);
            max_voltage = max_voltage.max(voltage);
        }
        assert!(min_voltage < -1.0 && max_voltage > 0.4);
        assert!(min_conductance < 0.7 * max_conductance);
        let mut rebuilt = reduced.after_switch(&circuit);
        let old = step(&mut reduced);
        let rebuilt = step(&mut rebuilt);
        near(
            rebuilt.voltage(OUTPUT).unwrap(),
            old.voltage(OUTPUT).unwrap(),
            1e-13,
        );
        near(
            rebuilt.currents[2].unwrap(),
            old.currents[2].unwrap(),
            1e-13,
        );
    }
}

#[test]
fn hybrid_varactor_falls_back_when_the_companion_dominates_the_open_port() {
    let mut circuit = circuit(vec![
        rail(INPUT, -2.0),
        valued(Part::Resistor, &[INPUT, OUTPUT], 1e6),
        valued(Part::Varactor, &[OUTPUT, GND], 1e6),
    ]);
    circuit.analog.as_mut().unwrap().step_ns = 1;
    let mut numerical = solve(&circuit);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut hybrid = solve(&circuit);
    assert!(matches!(hybrid.nonlinear_reduction, Diode(_)));
    for _ in 0..16 {
        step(&mut numerical);
        step(&mut hybrid);
        assert_eq!(hybrid.solution, numerical.solution);
        assert!(!hybrid.solve_reduced());
    }
}

#[test]
fn hybrid_variable_resistors_follow_their_sampled_state_and_exact_rc_response() {
    let load = 100.0;
    for (kind, rating) in [(Part::Lamp, 5.0), (Part::Memristor, 10.0)] {
        let mut device = valued(kind, &[INPUT, OUTPUT], rating);
        if kind == Part::Lamp {
            device.analog.set_extra(kind, 0, 5.0);
            device.analog.set_extra(kind, 1, 0.001);
            device.analog.set_extra(kind, 2, 0.2);
        } else {
            device.analog.set_extra(kind, 0, 200.0);
            device.analog.set_extra(kind, 2, 1.0);
        }
        let mut circuit = circuit(vec![
            rail(INPUT, 5.0),
            device,
            valued(Part::Resistor, &[OUTPUT, GND], load),
            valued(Part::Capacitor, &[OUTPUT, GND], 1.0),
        ]);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut solver = solve(&circuit);
        assert!(
            matches!(solver.exact, Some(StoragePlan::Variable(_))),
            "{kind:?}"
        );
        let dt = solver.settings.step();
        let mut state: f64 = if kind == Part::Lamp { 300.0 } else { 0.0 };
        let first_state = state;
        let mut capacitor = 0.0;
        let mut current = 0.0;
        let mut terminal_voltage = 0.0;
        for _ in 0..100 {
            let resistance = if kind == Part::Lamp {
                let temp = state.clamp(300.0, 5390.0);
                let resistance = 5.0
                    * (1.26104
                        - 4.90662 * (17.1839 / temp - 0.00318794).max(0.0).sqrt()
                        - 7.8569 / (temp - 187.56));
                let capacity = 1.57e-4 * rating;
                let heat = terminal_voltage * current / (capacity * 0.001 / 0.4);
                let cooling = (state - 300.0) / (0.2 * capacity / 0.4 * (2600.0 / rating));
                state = (state + dt * (heat - cooling)).max(300.0);
                resistance
            } else {
                let resistance = 200.0 + (rating - 200.0) * state;
                state = (state + dt * 1e5 * current).clamp(0.0, 1.0);
                resistance
            };
            let target = 5.0 * load / (load + resistance);
            let rate = (resistance.recip() + load.recip()) / 1e-6;
            capacitor = target + (capacitor - target) * (-dt * rate).exp();
            terminal_voltage = 5.0 - capacitor;
            current = terminal_voltage / resistance;
            let sample = step(&mut solver);
            near(sample.voltage(OUTPUT).unwrap(), capacitor, 1e-12);
            near(sample.currents[1].unwrap(), current, 1e-13);
            near(solver.branches[1].as_ref().unwrap().state[0], state, 5e-12);
            assert!(matches!(solver.nonlinear_reduction, DeferredNewton));
        }
        assert!(state > first_state);
    }
}

#[test]
fn hybrid_variable_resistors_integrate_two_poles_with_sine_and_triangle_drives() {
    for (waveform, frequency) in [
        (Part::AcRail, 19_000.0),
        (Part::TriangleVoltage, 19_000.0),
        (Part::TriangleVoltage, 800_000.0),
    ] {
        let second = Point(220, 0);
        let phase_offset = if frequency == 800_000.0 { 0.5 } else { 0.0 };
        let source = |time: f64| {
            let phase = (frequency * time + phase_offset).rem_euclid(1.0);
            3.0 + 2.0
                * if waveform == Part::AcRail {
                    (TAU * phase).sin()
                } else {
                    1.0 - 4.0 * (phase - 0.5).abs()
                }
        };
        for kind in [Part::Lamp, Part::Memristor] {
            let mut input = if waveform == Part::AcRail {
                valued(waveform, &[INPUT], 2.0)
            } else {
                valued(waveform, &[INPUT, GND], 2.0)
            };
            input.analog.set_frequency(frequency);
            input.analog.set_extra(waveform, 0, 3.0);
            input.analog.set_extra(waveform, 1, phase_offset * 360.0);
            let rating = if kind == Part::Lamp { 5.0 } else { 10.0 };
            let mut device = valued(kind, &[INPUT, OUTPUT], rating);
            if kind == Part::Lamp {
                device.analog.set_extra(kind, 0, 5.0);
                device.analog.set_extra(kind, 1, 0.001);
                device.analog.set_extra(kind, 2, 0.2);
            } else {
                device.analog.set_extra(kind, 0, 200.0);
                device.analog.set_extra(kind, 2, 1.0);
            }
            let mut circuit = circuit(vec![
                input,
                device,
                valued(Part::Capacitor, &[OUTPUT, GND], 0.05),
                valued(Part::Resistor, &[OUTPUT, second], 100.0),
                valued(Part::Capacitor, &[second, GND], 0.03),
                valued(Part::Resistor, &[second, GND], 150.0),
            ]);
            circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
            let mut solver = solve(&circuit);
            assert!(
                matches!(solver.exact, Some(StoragePlan::Variable(_))),
                "{kind:?}"
            );
            let dt = solver.settings.step();
            let first_state = if kind == Part::Lamp { 300.0 } else { 0.0 };
            let mut state = first_state;
            let mut voltage = [0.0; 2];
            let mut current = 0.0;
            let mut terminal_voltage = 0.0;
            for sample in 0..64 {
                let resistance = if kind == Part::Lamp {
                    let temp = f64::clamp(state, 300.0, 5390.0);
                    let resistance = 5.0
                        * (1.26104
                            - 4.90662 * (17.1839 / temp - 0.00318794).max(0.0).sqrt()
                            - 7.8569 / (temp - 187.56));
                    let capacity = 1.57e-4 * rating;
                    let heat = terminal_voltage * current / (capacity * 0.001 / 0.4);
                    let cooling = (state - 300.0) / (0.2 * capacity / 0.4 * (2600.0 / rating));
                    state = (state + dt * (heat - cooling)).max(300.0);
                    resistance
                } else {
                    let resistance = 200.0 - 190.0 * state;
                    state = (state + dt * 1e5 * current).clamp(0.0, 1.0);
                    resistance
                };
                let rates = |time, [first, second]: [f64; 2]| {
                    let transfer = (first - second) / 100.0;
                    [
                        ((source(time) - first) / resistance - transfer) / 50e-9,
                        (transfer - second / 150.0) / 30e-9,
                    ]
                };
                // Resolve the lamp's low cold resistance even at a 5 µs step.
                let count = 16_384;
                let h = dt / f64::from(count);
                let start = f64::from(sample) * dt;
                for index in 0..count {
                    let time = start + f64::from(index) * h;
                    let offset = |slope: [f64; 2], factor| {
                        std::array::from_fn(|i| slope[i].mul_add(factor * h, voltage[i]))
                    };
                    let a = rates(time, voltage);
                    let b = rates(time + h / 2.0, offset(a, 0.5));
                    let c = rates(time + h / 2.0, offset(b, 0.5));
                    let d = rates(time + h, offset(c, 1.0));
                    for i in 0..2 {
                        voltage[i] += h / 6.0 * (a[i] + 2.0 * (b[i] + c[i]) + d[i]);
                    }
                }
                terminal_voltage = source(start + dt) - voltage[0];
                current = terminal_voltage / resistance;
                let actual = step(&mut solver);
                near(actual.voltage(OUTPUT).unwrap(), voltage[0], 2e-10);
                near(actual.voltage(second).unwrap(), voltage[1], 2e-10);
                near(actual.currents[1].unwrap(), current, 2e-11);
                near(solver.branches[1].as_ref().unwrap().state[0], state, 2e-9);
                assert!(matches!(solver.nonlinear_reduction, DeferredNewton));
            }
            assert!(state > first_state);
        }
    }
}

#[test]
fn hybrid_variable_resistor_uses_numerical_fallback_for_large_rank_one_updates() {
    let mut device = valued(Part::Memristor, &[OUTPUT, GND], 0.001);
    device.analog.set_extra(Part::Memristor, 0, 0.002);
    let mut circuit = circuit(vec![
        rail(INPUT, 5.0),
        valued(Part::Resistor, &[INPUT, OUTPUT], 1e6),
        device,
        valued(Part::Inductor, &[OUTPUT, GND], 1e-3),
    ]);
    let mut numerical = solve(&circuit);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut hybrid = solve(&circuit);
    assert!(
        matches!(hybrid.exact, Some(StoragePlan::Variable(_)))
            && matches!(hybrid.nonlinear_reduction, DeferredNewton)
    );
    for _ in 0..16 {
        let expected = step(&mut numerical);
        let actual = step(&mut hybrid);
        near(
            actual.voltage(OUTPUT).unwrap(),
            expected.voltage(OUTPUT).unwrap(),
            1e-16,
        );
        near(
            actual.currents[3].unwrap(),
            expected.currents[3].unwrap(),
            1e-15,
        );
        near(
            hybrid.branches[2].as_ref().unwrap().state[0],
            numerical.branches[2].as_ref().unwrap().state[0],
            1e-15,
        );
        assert!(!matches!(hybrid.nonlinear_reduction, DeferredNewton));
    }
}

#[test]
fn hybrid_coupled_variable_resistor_restarts_after_a_numerical_step() {
    let first = Point(220, 0);
    let second = Point(320, 0);
    let mut device = valued(Part::Memristor, &[OUTPUT, GND], 0.001);
    device.analog.set_extra(Part::Memristor, 0, 200.0);
    let mut input = valued(Part::TriangleVoltage, &[INPUT, GND], 1.0);
    input.analog.set_extra(Part::TriangleVoltage, 0, 5.0);
    input.analog.set_frequency(19_000.0);
    let mut circuit = circuit(vec![
        input,
        valued(Part::Resistor, &[INPUT, OUTPUT], 1e6),
        device,
        valued(Part::Resistor, &[OUTPUT, first], 1e6),
        valued(Part::Resistor, &[first, second], 100.0),
        valued(Part::Capacitor, &[first, GND], 0.05),
        valued(Part::Capacitor, &[second, GND], 0.03),
    ]);
    let mut numerical = solve(&circuit);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut hybrid = solve(&circuit);
    assert!(matches!(hybrid.exact, Some(StoragePlan::Variable(_))));
    step(&mut hybrid);
    assert!(matches!(hybrid.nonlinear_reduction, DeferredNewton));

    hybrid.branches[2].as_mut().unwrap().state[0] = 1.0;
    numerical.branches.clone_from(&hybrid.branches);
    numerical.solution.clone_from(&hybrid.solution);
    numerical.time = hybrid.time;
    let expected = step(&mut numerical);
    let actual = step(&mut hybrid);
    assert!(!matches!(hybrid.nonlinear_reduction, DeferredNewton));
    for point in [INPUT, OUTPUT, first, second] {
        near(
            actual.voltage(point).unwrap(),
            expected.voltage(point).unwrap(),
            1e-15,
        );
    }

    hybrid.branches[2].as_mut().unwrap().state[0] = 0.0;
    let mut restarted = solve(&circuit);
    restarted.branches.clone_from(&hybrid.branches);
    restarted.solution.clone_from(&hybrid.solution);
    restarted.time = hybrid.time;
    let expected = step(&mut restarted);
    let actual = step(&mut hybrid);
    assert!(matches!(restarted.nonlinear_reduction, DeferredNewton));
    assert!(hybrid.time > numerical.time);
    for point in [INPUT, OUTPUT, first, second] {
        near(
            actual.voltage(point).unwrap(),
            expected.voltage(point).unwrap(),
            1e-15,
        );
    }
}

#[test]
fn hybrid_series_memristor_and_inductor_use_a_finite_reference_resistance() {
    let mut device = valued(Part::Memristor, &[INPUT, OUTPUT], 10.0);
    device.analog.set_extra(Part::Memristor, 0, 200.0);
    device.analog.set_extra(Part::Memristor, 2, 0.1);
    let mut inductor = valued(Part::Inductor, &[OUTPUT, GND], 1e-3);
    inductor.analog.set_series_resistance(0.0);
    let mut circuit = circuit(vec![rail(INPUT, 2.0), device, inductor]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    assert!(matches!(solver.exact, Some(StoragePlan::Variable(_))));
    let dt = solver.settings.step();
    let mut fraction: f64 = 0.0;
    let mut current: f64 = 0.0;
    for _ in 0..128 {
        let resistance = 200.0 - 190.0 * fraction;
        fraction = (fraction + dt * 1e4 * current).clamp(0.0, 1.0);
        let equilibrium = 2.0 / resistance;
        current = equilibrium + (current - equilibrium) * (-dt * resistance / 1e-3).exp();
        let sample = step(&mut solver);
        near(sample.currents[1].unwrap(), current, 1e-13);
        near(sample.currents[2].unwrap(), current, 1e-13);
        near(
            sample.voltage(OUTPUT).unwrap(),
            2.0 - resistance * current,
            1e-12,
        );
        near(
            solver.branches[1].as_ref().unwrap().state[0],
            fraction,
            1e-13,
        );
        assert!(matches!(solver.nonlinear_reduction, DeferredNewton));
    }
    assert!(fraction > 0.01);
}

#[test]
fn transistor_floating_diagnostics_follow_the_control_junction() {
    for (part, floating) in [
        (Part::Npn, 0),
        (Part::ConfigurableBjt, 0),
        (Part::Njfet, 0),
        (Part::Triode, 0),
        (Part::Nmos, 1),
        (Part::ConfigurableMosfet, 1),
    ] {
        let circuit = circuit(vec![
            component(part, &[INPUT, OUTPUT, GND]),
            rail(OUTPUT, 1.0),
        ]);
        let sample = solve(&circuit).sample();
        assert!(sample.error.is_none(), "{part:?}: {:?}", sample.error);
        assert_eq!(sample.floating, floating, "{part:?}");
    }
}

#[test]
fn configurable_semiconductor_generic_dc_matches_legacy_terminal_currents() {
    use super::semiconductor::Settings;
    let drain = Point(80, 40);
    for (part, legacy, negative, voltage) in [
        (Part::ConfigurableDiode, Part::Diode, false, 0.50),
        (Part::ConfigurableBjt, Part::Npn, false, 0.62),
        (Part::ConfigurableBjt, Part::Pnp, true, -0.62),
        (Part::ConfigurableMosfet, Part::Nmos, false, 3.5),
        (Part::ConfigurableMosfet, Part::Pmos, true, -3.5),
    ] {
        let two_terminal = part == Part::ConfigurableDiode;
        let pins = if two_terminal {
            vec![INPUT, GND]
        } else {
            vec![INPUT, drain, GND]
        };
        let mut device = component(part, &pins);
        let mut settings = Settings::new(part.semiconductor_family().unwrap());
        settings.set_negative(negative);
        device.set_semiconductor_settings(settings).unwrap();
        let supply = if voltage > 0.0 { 2.0 } else { -2.0 };
        let mut candidate = circuit(vec![device, rail(INPUT, voltage), rail(drain, supply)]);
        let mut expected = candidate.clone();
        expected.nodes[0] = component(legacy, &pins);
        let reference = step(&mut solve(&expected));
        for integration in [Integration::Trapezoidal, Integration::ExactRcRl] {
            candidate.analog.as_mut().unwrap().integration = integration;
            let measured = step(&mut solve(&candidate));
            for (&actual, &expected) in measured.pin_currents[0]
                .iter()
                .zip(&reference.pin_currents[0])
            {
                near(actual, expected, 2e-11);
            }
            let main = if two_terminal { 0 } else { 1 };
            near(
                measured.currents[0].unwrap(),
                measured.pin_currents[0][main],
                1e-15,
            );
            near(measured.pin_currents[0].iter().sum(), 0.0, 1e-15);
        }
    }
}

#[test]
fn configurable_diode_load_line_preserves_charge_history_in_both_companions() {
    use super::semiconductor::{Family, Preset, Settings};
    let mut input = valued(Part::AcRail, &[INPUT], 1.2);
    input.analog.set_frequency(850_000.0);
    input.analog.set_extra(Part::AcRail, 0, -0.35);
    let mut device = component(Part::ConfigurableDiode, &[OUTPUT, GND]);
    device
        .set_semiconductor_settings(Settings::from_preset(Family::Diode, Preset::N4148).unwrap())
        .unwrap();
    let circuit = circuit(vec![
        input,
        valued(Part::Resistor, &[INPUT, OUTPUT], 150.0),
        device,
    ]);
    for integration in [Integration::Trapezoidal, Integration::BackwardEuler] {
        let settings = super::Settings {
            integration,
            step_ns: 5,
        };
        let mut reference = Solver::new(&circuit, settings);
        let mut hybrid = if integration == Integration::Trapezoidal {
            Solver::new(
                &circuit,
                super::Settings {
                    integration: Integration::ExactRcRl,
                    ..settings
                },
            )
        } else {
            Solver::experimental_diode_reduction(&circuit, settings)
        };
        assert!(matches!(hybrid.nonlinear_reduction, Diode(_)));
        for index in 0..512 {
            if index == 96 {
                hybrid = hybrid.after_switch(&circuit);
                reference = reference.after_switch(&circuit);
            }
            let source = hybrid.branches[0].as_ref().unwrap();
            hybrid.rhs[source.source.unwrap()] = source.source_voltage(hybrid.time);
            let rhs = hybrid.rhs.clone();
            assert!(hybrid.solve_reduced(), "{integration:?}, sample {index}");
            assert_eq!(hybrid.rhs, rhs);
            let Diode(plan) = &mut hybrid.nonlinear_reduction else {
                unreachable!();
            };
            assert!(plan.take_sample().is_some());
            let expected = step(&mut reference);
            let actual = step(&mut hybrid);
            let voltage = actual.voltage(OUTPUT).unwrap();
            let current = actual.currents[2].unwrap();
            near(voltage, expected.voltage(OUTPUT).unwrap(), 4e-9);
            near(current, expected.currents[2].unwrap(), 4e-10);
            near(
                current,
                (actual.voltage(INPUT).unwrap() - voltage) / 150.0,
                2e-14,
            );
            near(
                actual.pin_currents[2][0] + actual.pin_currents[2][1],
                0.0,
                1e-18,
            );
        }
    }
}

#[test]
fn configurable_semiconductor_charge_is_conservative_across_solver_rebuilds() {
    use super::semiconductor::{Effect, Model, Settings};
    let drain = Point(80, 40);
    for (part, drive, next_drive) in [
        (Part::ConfigurableDiode, 0.4, 0.25),
        (Part::ConfigurableBjt, 0.58, 0.48),
        (Part::ConfigurableMosfet, 2.9, 1.6),
    ] {
        let two_terminal = part == Part::ConfigurableDiode;
        let pins = if two_terminal {
            vec![INPUT, GND]
        } else {
            vec![INPUT, drain, GND]
        };
        let mut device = component(part, &pins);
        let mut settings = Settings::new(part.semiconductor_family().unwrap());
        settings.set_enabled(Effect::Capacitance, true);
        device.set_semiconductor_settings(settings).unwrap();
        let model = Model::new(&settings);
        assert!(model.has_charge());
        let mut circuit = circuit(vec![device, rail(INPUT, drive), rail(drain, 2.0)]);
        for integration in [Integration::BackwardEuler, Integration::ExactRcRl] {
            circuit.nodes[1] = rail(INPUT, drive);
            circuit.analog.as_mut().unwrap().integration = integration;
            let mut solver = solve(&circuit);
            assert!(solver.active());
            let trapezoidal = integration == Integration::ExactRcRl;
            let coefficient = if trapezoidal { 2.0 } else { 1.0 } / solver.settings.step();
            let mut prior = model.charge([0.0; 3]).values;
            let mut previous_current = [0.0; 3];
            for voltage in [drive, next_drive, next_drive] {
                circuit.nodes[1] = rail(INPUT, voltage);
                solver = solver.after_switch(&circuit);
                let sample = step(&mut solver);
                let terminal_voltages = [voltage, if two_terminal { 0.0 } else { 2.0 }, 0.0];
                let dc = model.dc(terminal_voltages).values;
                let charge = model.charge(terminal_voltages).values;
                let mut expected = [0.0; 3];
                for i in 0..3 {
                    let history = if trapezoidal {
                        previous_current[i]
                    } else {
                        0.0
                    };
                    previous_current[i] = coefficient * (charge[i] - prior[i]) - history;
                    expected[i] = dc[i] + previous_current[i];
                    near(sample.pin_currents[0][i], expected[i], 1e-11);
                }
                prior = charge;
                near(sample.pin_currents[0].iter().sum(), 0.0, 1e-14);
            }
        }
    }
}

#[test]
fn configurable_mosfet_gate_charge_converges_at_nanosecond_steps() {
    use super::semiconductor::{Effect, Family, Parameter, Settings};
    let mut model = Settings::new(Family::Mosfet);
    model.set_enabled(Effect::Capacitance, true);
    model
        .set_value(Parameter::GateSourceCapacitance, 1e-9)
        .unwrap();
    model
        .set_value(Parameter::GateSourceOffCapacitance, 1e-9)
        .unwrap();
    model
        .set_value(Parameter::GateDrainCapacitance, 0.0)
        .unwrap();
    model
        .set_value(Parameter::DrainSourceCapacitance, 0.0)
        .unwrap();
    let mut mosfet = component(Part::ConfigurableMosfet, &[OUTPUT, GND, GND]);
    mosfet.set_semiconductor_settings(model).unwrap();
    let mut circuit = circuit(vec![
        rail(INPUT, 1.0),
        valued(Part::Resistor, &[INPUT, OUTPUT], 10.0),
        mosfet,
    ]);
    let expected = 1.0 - (-2.0_f64).exp();
    let mut previous_error = f64::INFINITY;
    for step_ns in [4, 2, 1] {
        let settings = circuit.analog.as_mut().unwrap();
        settings.step_ns = step_ns;
        settings.integration = Integration::BackwardEuler;
        let circuit = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(circuit.analog.unwrap().step_ns, step_ns);
        let mut solver = solve(&circuit);
        let count = 20 / step_ns;
        for _ in 0..count {
            assert!(solver.advance());
        }
        let voltage = solver.sample().voltage(OUTPUT).unwrap();
        let discrete = 1.0 - (1.0 + f64::from(step_ns) / 10.0).powi(-(count as i32));
        near(voltage, discrete, 1e-13);
        let error = (voltage - expected).abs();
        assert!(error < previous_error);
        previous_error = error;
    }
}

#[test]
fn hybrid_relay_integrates_coil_and_both_contact_loads_across_pull_in_and_release() {
    let coil = Point(60, -80);
    let nc = Point(220, 0);
    let no = Point(220, 80);
    for (delay, make, release) in [
        (0.0, [0, 1, 1, 1, 1, 1, 1, 1], [1, 0, 0, 0, 0, 0, 0, 0]),
        (0.018, [0, 2, 2, 2, 2, 1, 1, 1], [1, 1, 2, 2, 2, 2, 0, 0]),
    ] {
        let mut relay = valued(Part::Relay, &[coil, GND, INPUT, nc, no], 100e-6);
        for (field, value) in [(1, 0.03), (2, 0.015), (3, delay), (4, 100.0)] {
            relay.analog.set_extra(Part::Relay, field, value);
        }
        let mut circuit = circuit(vec![
            rail(INPUT, 5.0),
            rail(coil, 1.0),
            relay,
            valued(Part::Resistor, &[nc, GND], 1000.0),
            valued(Part::Resistor, &[no, GND], 1000.0),
            valued(Part::Capacitor, &[nc, GND], 0.04),
            valued(Part::Capacitor, &[no, GND], 0.04),
        ]);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut solver = solve(&circuit);
        let dt = solver.settings.step();
        let coil_decay = (-dt / 5e-6).exp();
        let mut expected_coil = 0.0;
        let mut voltage = [0.0; 2];
        for (drive, positions) in [(1.0, make), (0.0, release)] {
            if drive == 0.0 {
                circuit.nodes[1] = rail(coil, drive);
                solver = solver.after_switch(&circuit);
            }
            assert!(matches!(solver.exact, Some(StoragePlan::Switched(_))));
            for position in positions {
                expected_coil = drive / 20.0 + (expected_coil - drive / 20.0) * coil_decay;
                let sample = step(&mut solver);
                assert!(matches!(solver.nonlinear_reduction, DeferredNewton));
                assert_eq!(sample.switches[2], Some(position));
                near(sample.currents[2].unwrap(), expected_coil, 1e-14);
                near(
                    solver.branches[2].as_ref().unwrap().last_voltage,
                    drive,
                    1e-13,
                );
                let mut common_current = 0.0;
                for (index, point) in [nc, no].into_iter().enumerate() {
                    let contact = if position == 2 {
                        1e-6
                    } else if position as usize == index {
                        0.01
                    } else {
                        0.0
                    };
                    let conductance = contact + 0.001001;
                    let target = 5.0 * contact / conductance;
                    voltage[index] =
                        target + (voltage[index] - target) * (-dt * conductance / 40e-9).exp();
                    common_current += contact * (5.0 - voltage[index]);
                    near(sample.voltage(point).unwrap(), voltage[index], 2e-13);
                }
                near(sample.pin_currents[2][2], common_current, 1e-14);
            }
        }
    }
}

#[test]
fn hybrid_saturating_transformer_matches_frozen_inductance_reference() {
    for (drive, variable) in [
        (Part::AcRail, false),
        (Part::TriangleVoltage, false),
        (Part::TriangleVoltage, true),
    ] {
        let secondary = Point(0, 200);
        let primary = Point(80, 0);
        let mut source = if drive == Part::AcRail {
            valued(drive, &[INPUT], 0.4)
        } else {
            valued(drive, &[INPUT, GND], 0.4)
        };
        source.analog.set_frequency(19_000.0);
        source.analog.set_extra(drive, 0, 0.08);
        let mut transformer = valued(Part::Transformer, &[primary, GND, secondary, GND], 20e-6);
        for (field, value) in [(0, 1.4), (1, 0.65), (2, 1.0), (3, 0.12)] {
            transformer
                .analog
                .set_extra(Part::Transformer, field, value);
        }
        let feed = if variable {
            let mut device = valued(Part::Memristor, &[INPUT, primary], 0.5);
            device.analog.set_extra(Part::Memristor, 0, 2.5);
            device.analog.set_extra(Part::Memristor, 2, 1.0);
            device
        } else {
            valued(Part::Resistor, &[INPUT, primary], 2.5)
        };
        let mut circuit = circuit(vec![
            source,
            feed,
            transformer,
            valued(Part::Resistor, &[secondary, GND], 3.0),
            valued(Part::Capacitor, &[secondary, GND], 0.004),
        ]);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut solver = solve(&circuit);
        if variable {
            assert!(matches!(solver.exact, Some(StoragePlan::Variable(_))));
        } else {
            assert!(solver.exact.is_some());
        }
        let dt = solver.settings.step();
        let mut reference: [f64; 3] = [0.0; 3];
        let mut initial_time = 0.0;
        let mut fraction = 0.0_f64;
        let mut max_fraction = 0.0_f64;
        for _ in 0..56 {
            let feed_resistance = 2.5 - 2.0 * fraction;
            if variable {
                fraction = (fraction + dt * 5000.0 * reference[0]).clamp(0.0, 1.0);
                max_fraction = max_fraction.max(fraction);
            }
            let lp = 20e-6 / (1.0 + (reference[0] / 0.12).powi(2));
            let ls = 20e-6 * 1.4_f64.powi(2) / (1.0 + (reference[1] / (0.12 * 1.4)).powi(2));
            let mutual = -0.65 * (lp * ls).sqrt();
            let determinant = lp * ls - mutual * mutual;
            let rate = |time: f64, [ip, is, vs]: [f64; 3]| {
                let phase = (19_000.0 * time).rem_euclid(1.0);
                let amplitude = if drive == Part::AcRail {
                    (TAU * phase).sin()
                } else {
                    1.0 - 4.0 * (phase - 0.5).abs()
                };
                let vp = 0.08 + 0.4 * amplitude - feed_resistance * ip;
                [
                    (ls * vp - mutual * vs) / determinant,
                    (lp * vs - mutual * vp) / determinant,
                    (-is - vs / 3.0) / 4e-9,
                ]
            };
            let h = dt / 4096.0;
            for substep in 0..4096 {
                let time = initial_time + f64::from(substep) * h;
                let offset = |slope: [f64; 3], span: f64| {
                    std::array::from_fn(|i| reference[i] + span * slope[i])
                };
                let k1 = rate(time, reference);
                let k2 = rate(time + h / 2.0, offset(k1, h / 2.0));
                let k3 = rate(time + h / 2.0, offset(k2, h / 2.0));
                let k4 = rate(time + h, offset(k3, h));
                for i in 0..3 {
                    reference[i] += h / 6.0 * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]);
                }
            }
            initial_time += dt;
            let sample = step(&mut solver);
            assert!(matches!(solver.nonlinear_reduction, DeferredNewton));
            near(sample.currents[2].unwrap(), reference[0], 2e-10);
            near(sample.pin_currents[2][2], reference[1], 2e-10);
            near(sample.voltage(secondary).unwrap(), reference[2], 2e-9);
            if variable {
                near(sample.currents[1].unwrap(), reference[0], 2e-10);
                near(
                    solver.branches[1].as_ref().unwrap().state[0],
                    fraction,
                    2e-9,
                );
            }
        }
        assert!(!variable || max_fraction > 0.01);
    }
}

#[test]
fn hybrid_saturating_transformer_falls_back_from_last_accepted_currents() {
    let secondary = Point(0, 200);
    let primary = Point(80, 0);
    let mut transformer = valued(Part::Transformer, &[primary, GND, secondary, GND], 20e-6);
    transformer.analog.set_extra(Part::Transformer, 1, 0.5);
    transformer.analog.set_extra(Part::Transformer, 3, 1e-8);
    let mut circuit = circuit(vec![
        rail(INPUT, 0.4),
        valued(Part::Resistor, &[INPUT, primary], 2.5),
        transformer,
        valued(Part::Resistor, &[secondary, GND], 3.0),
    ]);
    let mut reference = solve(&circuit);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    assert!(solver.exact.is_some());
    step(&mut solver);
    assert!(solver.exact.is_some());
    reference.branches.clone_from(&solver.branches);
    reference.solution.clone_from(&solver.solution);
    reference.time = solver.time;
    let reference = step(&mut reference);
    let actual = step(&mut solver);
    assert!(solver.exact.is_none());
    near(
        actual.currents[2].unwrap(),
        reference.currents[2].unwrap(),
        1e-13,
    );
    near(
        actual.pin_currents[2][2],
        reference.pin_currents[2][2],
        1e-13,
    );
    near(
        actual.voltage(secondary).unwrap(),
        reference.voltage(secondary).unwrap(),
        1e-13,
    );
}

const INPUT_B: Point = Point(0, 40);

fn logic_input(point: Point, high: bool) -> Node {
    let mut node = component(Part::LogicInput, &[point]);
    node.initial = u64::from(high);
    node
}

fn gate(part: Part, pins: &[Point], family: super::logic::Family, start_high: bool) -> Node {
    let mut node = component(part, pins);
    node.analog.set_extra(part, 0, family.field());
    node.analog.set_extra(part, 2, f64::from(start_high));
    node
}

#[test]
fn ideal_gates_follow_their_truth_tables_one_step_after_the_inputs() {
    use super::logic::Family::Ideal;
    for (part, table) in [
        (Part::AndGate, [false, false, false, true]),
        (Part::NandGate, [true, true, true, false]),
        (Part::OrGate, [false, true, true, true]),
        (Part::NorGate, [true, false, false, false]),
        (Part::XorGate, [false, true, true, false]),
    ] {
        for (inputs, expected) in table.into_iter().enumerate() {
            let (a, b) = (inputs & 1 != 0, inputs & 2 != 0);
            let mut solver = solve(&circuit(vec![
                logic_input(INPUT, a),
                logic_input(INPUT_B, b),
                gate(part, &[INPUT, INPUT_B, OUTPUT], Ideal, false),
            ]));
            // The first step holds the starting level.
            near(step(&mut solver).voltage(OUTPUT).unwrap(), 0.0, 1e-12);
            let settled = step(&mut solver).voltage(OUTPUT).unwrap();
            near(settled, if expected { 5.0 } else { 0.0 }, 1e-12);
        }
    }
    for high in [false, true] {
        let mut solver = solve(&circuit(vec![
            logic_input(INPUT, high),
            gate(Part::NotGate, &[INPUT, OUTPUT], Ideal, false),
        ]));
        step(&mut solver);
        let settled = step(&mut solver).voltage(OUTPUT).unwrap();
        near(settled, if high { 0.0 } else { 5.0 }, 1e-12);
    }
}

#[test]
fn logic_families_set_thresholds_levels_and_output_resistance() {
    use super::logic::Family::{Ac, Hc, Hct, Ls};
    // A 2 V input is high for TTL-compatible inputs and low at half supply.
    for (family, reads_high) in [(Hc, false), (Hct, true), (Ls, true), (Ac, false)] {
        let mut solver = solve(&circuit(vec![
            rail(INPUT, 2.0),
            gate(Part::NotGate, &[INPUT, OUTPUT], family, false),
        ]));
        step(&mut solver);
        let output = step(&mut solver).voltage(OUTPUT).unwrap();
        assert_eq!(output < 1.0, reads_high, "{family:?} gave {output} V");
    }
    // A 1 kΩ load divides the high level against the output resistance.
    for (family, level, resistance) in [(Hc, 5.0, 50.0), (Ls, 3.4, 30.0), (Ac, 5.0, 15.0)] {
        let mut solver = solve(&circuit(vec![
            rail(INPUT, 0.0),
            gate(Part::NotGate, &[INPUT, OUTPUT], family, true),
            valued(Part::Resistor, &[OUTPUT, GND], 1000.0),
        ]));
        let sample = step(&mut solver);
        let expected = level * 1000.0 / (1000.0 + resistance);
        near(sample.voltage(OUTPUT).unwrap(), expected, 1e-9);
        near(sample.currents[1].unwrap().abs(), expected / 1000.0, 1e-9);
    }
    // The LS low level sits above ground.
    let mut solver = solve(&circuit(vec![
        rail(INPUT, 5.0),
        gate(Part::NotGate, &[INPUT, OUTPUT], Ls, false),
    ]));
    step(&mut solver);
    near(step(&mut solver).voltage(OUTPUT).unwrap(), 0.25, 1e-9);
}

#[test]
fn hc_inverter_shows_its_propagation_delay_and_edge_at_a_nanosecond_step() {
    let mut circuit = circuit(vec![
        logic_input(INPUT, false),
        gate(
            Part::NotGate,
            &[INPUT, OUTPUT],
            super::logic::Family::Hc,
            true,
        ),
    ]);
    circuit.analog.as_mut().unwrap().step_ns = 1;
    let mut solver = solve(&circuit);
    for _ in 0..5 {
        near(step(&mut solver).voltage(OUTPUT).unwrap(), 5.0, 1e-9);
    }
    circuit.nodes[0].initial = 1;
    solver = solver.after_switch(&circuit);
    let mut started = None;
    let mut finished = None;
    for tick in 1..=40 {
        let output = step(&mut solver).voltage(OUTPUT).unwrap();
        if output < 4.999 {
            started.get_or_insert(tick);
        }
        if output < 0.001 {
            finished.get_or_insert(tick);
        }
    }
    // 9 ns of delay, then 5 V at 0.8 × 5 V / 7 ns.
    let (started, finished) = (started.unwrap(), finished.unwrap());
    assert!((9..=11).contains(&started), "edge began at {started} ns");
    assert!(
        (8..=10).contains(&(finished - started)),
        "edge took {} ns",
        finished - started
    );
}

#[test]
fn cross_coupled_nor_gates_latch_and_three_inverters_oscillate() {
    use super::logic::Family::Ideal;
    let (q, q_bar) = (OUTPUT, Point(120, 80));
    let (set, reset) = (Point(0, 80), Point(0, 160));
    let mut circuit = circuit(vec![
        logic_input(set, false),
        logic_input(reset, false),
        gate(Part::NorGate, &[reset, q_bar, q], Ideal, false),
        gate(Part::NorGate, &[set, q, q_bar], Ideal, true),
    ]);
    let mut solver = solve(&circuit);
    let settle = |solver: &mut Solver| {
        let mut sample = step(solver);
        for _ in 0..5 {
            sample = step(solver);
        }
        (sample.voltage(q).unwrap(), sample.voltage(q_bar).unwrap())
    };
    assert_eq!(settle(&mut solver), (0.0, 5.0));
    for (input, level, expected) in [
        (0, 1, (5.0, 0.0)),
        (0, 0, (5.0, 0.0)),
        (1, 1, (0.0, 5.0)),
        (1, 0, (0.0, 5.0)),
    ] {
        circuit.nodes[input].initial = level;
        solver = solver.after_switch(&circuit);
        assert_eq!(settle(&mut solver), expected);
    }

    let ring = [OUTPUT, Point(120, 80), Point(120, 160)];
    let mut solver = solve(&super::model_tests::circuit(vec![
        gate(Part::NotGate, &[ring[2], ring[0]], Ideal, false),
        gate(Part::NotGate, &[ring[0], ring[1]], Ideal, true),
        gate(Part::NotGate, &[ring[1], ring[2]], Ideal, false),
    ]));
    let levels: Vec<bool> = (0..12)
        .map(|_| step(&mut solver).voltage(ring[0]).unwrap() > 2.5)
        .collect();
    // Each inverter adds one step, so the ring repeats every six steps.
    assert_eq!(levels[..6], levels[6..]);
    assert_eq!(levels.iter().filter(|&&high| high).count(), 6);
}

#[test]
fn hybrid_charges_an_rc_load_from_a_gate_along_the_analytical_curve() {
    let load = Point(240, 0);
    let build = |integration| {
        let mut circuit = circuit(vec![
            logic_input(INPUT, false),
            gate(
                Part::NotGate,
                &[INPUT, OUTPUT],
                super::logic::Family::Hc,
                false,
            ),
            valued(Part::Resistor, &[OUTPUT, load], 1000.0),
            valued(Part::Capacitor, &[load, GND], 0.1),
        ]);
        circuit.analog.as_mut().unwrap().integration = integration;
        circuit
    };
    let mut hybrid = solve(&build(Integration::ExactRcRl));
    let mut reference = solve(&build(Integration::Trapezoidal));
    assert!(hybrid.exact.is_some(), "the gate keeps the Hybrid plan");
    // The output rises to 5 V behind 50 Ω at the start of the second step.
    let (dt, tau) = (5e-6, 1050.0 * 0.1e-6);
    for tick in 1..=200 {
        let expected = 5.0 * (1.0 - (-f64::from(tick - 1) * dt / tau).exp());
        near(step(&mut hybrid).voltage(load).unwrap(), expected, 1e-9);
        // Trapezoidal integration treats the edge as a ramp across one step.
        near(step(&mut reference).voltage(load).unwrap(), expected, 0.13);
    }
}

#[test]
fn gates_take_up_to_eight_inputs_and_keep_the_count_when_saved() {
    use super::logic::Family::Ideal;
    let inputs: Vec<Point> = (0..8).map(|index| Point(-200, 40 * index)).collect();
    let output = Point(200, 0);
    for (part, count, highs, expected) in [
        (Part::AndGate, 3, 0b111, true),
        (Part::AndGate, 3, 0b101, false),
        (Part::XorGate, 5, 0b10110, true),
        (Part::XorGate, 5, 0b10010, false),
        (Part::NorGate, 8, 0, true),
        (Part::NorGate, 8, 0b1000_0000, false),
        (Part::NandGate, 8, 0b1111_1111, false),
        (Part::OrGate, 4, 0b0100, true),
    ] {
        let mut gate = Node::new(Kind::Analog(part), INPUT, "");
        gate.analog.set_gate_inputs(count);
        let mut pins = inputs[..usize::from(count)].to_vec();
        pins.push(output);
        gate.analog.set_geometry(part, &pins);
        gate.analog.set_extra(part, 0, Ideal.field());
        let mut parts: Vec<Node> = (0..usize::from(count))
            .map(|index| logic_input(inputs[index], highs >> index & 1 != 0))
            .collect();
        parts.push(gate);
        let circuit = circuit(parts);
        let reopened = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reopened, circuit, "{part:?} with {count} inputs");
        let mut solver = solve(&reopened);
        step(&mut solver);
        let sample = step(&mut solver);
        let level = sample.voltage(output).unwrap();
        near(level, if expected { 5.0 } else { 0.0 }, 1e-12);
    }
    // The standard layout keeps every pin on the grid and the output centred.
    let mut gate = Node::new(Kind::Analog(Part::OrGate), INPUT, "");
    gate.analog.set_gate_inputs(4);
    let rows: Vec<i32> = gate.pins().iter().map(|pin| pin.offset.1).collect();
    assert_eq!(rows, [-40, -20, 20, 40, 0]);
}

#[test]
fn schmitt_inputs_switch_at_separate_rising_and_falling_thresholds() {
    use super::logic::Family::{Ideal, Ls};
    for (family, rising, falling) in [(Ideal, 2.75, 1.75), (Ls, 1.6, 0.8)] {
        let mut inverter = gate(Part::NotGate, &[INPUT, OUTPUT], family, true);
        inverter.analog.set_extra(Part::NotGate, 3, 1.0);
        let mut circuit = circuit(vec![rail(INPUT, 0.0), inverter]);
        let mut solver = solve(&circuit);
        let output_is_high = |solver: &mut Solver, circuit: &mut Circuit, input: f64| {
            circuit.nodes[0].analog.set_value(Part::DcRail, input);
            let mut next = solve(circuit);
            for (old, new) in solver.branches.iter().zip(&mut next.branches) {
                if let (Some(old), Some(new)) = (old, new) {
                    new.inherit_history(old);
                }
            }
            for (old, new) in solver.logic.iter().zip(&mut next.logic) {
                new.levels = old.levels;
            }
            *solver = next;
            step(solver);
            step(solver).voltage(OUTPUT).unwrap() > 2.0
        };
        assert!(output_is_high(&mut solver, &mut circuit, rising - 0.05));
        assert!(!output_is_high(&mut solver, &mut circuit, rising + 0.05));
        assert!(!output_is_high(&mut solver, &mut circuit, falling + 0.05));
        assert!(output_is_high(&mut solver, &mut circuit, falling - 0.05));
        assert!(output_is_high(&mut solver, &mut circuit, rising - 0.05));
    }
}

#[test]
fn three_level_logic_input_adds_a_middle_position() {
    let mut input = component(Part::LogicInput, &[INPUT]);
    input.analog.set_value(Part::LogicInput, 4.0);
    input.analog.set_extra(Part::LogicInput, 0, 1.0);
    assert_eq!(input.analog.toggle_positions(Part::LogicInput), 2);
    input.analog.set_extra(Part::LogicInput, 1, 1.0);
    assert_eq!(input.analog.toggle_positions(Part::LogicInput), 3);
    for (position, expected) in [(0, 1.0), (1, 2.5), (2, 4.0)] {
        input.initial = position;
        let mut solver = solve(&circuit(vec![input.clone()]));
        near(step(&mut solver).voltage(INPUT).unwrap(), expected, 1e-12);
    }
}

/// Runs a few steps after changing logic input positions, keeping history.
fn settle_inputs(
    solver: &mut Solver,
    circuit: &mut Circuit,
    inputs: &[(usize, u64)],
) -> super::Sample {
    for &(index, level) in inputs {
        circuit.nodes[index].initial = level;
    }
    *solver = solver.after_switch(circuit);
    for _ in 0..3 {
        step(solver);
    }
    step(solver)
}

#[test]
fn d_flip_flop_latches_on_the_rising_edge_and_obeys_set_and_reset() {
    use super::logic::Family::Ideal;
    let [d, q, q_bar, clock, reset, set] = [
        Point(0, 0),
        Point(200, 0),
        Point(200, 80),
        Point(0, 40),
        Point(0, 80),
        Point(0, 160),
    ];
    for active_low in [false, true] {
        let idle = u64::from(active_low);
        let mut flip_flop = Node::new(Kind::Analog(Part::DFlipFlop), INPUT, "");
        flip_flop.analog.set_control_pins(Part::DFlipFlop, 2);
        flip_flop
            .analog
            .set_geometry(Part::DFlipFlop, &[d, q, q_bar, clock, reset, set]);
        flip_flop
            .analog
            .set_extra(Part::DFlipFlop, 0, Ideal.field());
        flip_flop
            .analog
            .set_extra(Part::DFlipFlop, 3, f64::from(active_low));
        let mut circuit = circuit(vec![
            logic_input(d, true),
            logic_input(clock, false),
            logic_input(reset, active_low),
            logic_input(set, active_low),
            flip_flop,
        ]);
        let reopened = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reopened, circuit);
        let mut solver = solve(&circuit);
        let outputs = |solver: &mut Solver, circuit: &mut Circuit, inputs: &[(usize, u64)]| {
            let sample = settle_inputs(solver, circuit, inputs);
            (sample.voltage(q).unwrap(), sample.voltage(q_bar).unwrap())
        };
        assert_eq!(outputs(&mut solver, &mut circuit, &[]), (0.0, 5.0));
        // A rising clock stores D. Changing D afterwards has no effect.
        assert_eq!(outputs(&mut solver, &mut circuit, &[(1, 1)]), (5.0, 0.0));
        assert_eq!(outputs(&mut solver, &mut circuit, &[(0, 0)]), (5.0, 0.0));
        assert_eq!(outputs(&mut solver, &mut circuit, &[(1, 0)]), (5.0, 0.0));
        assert_eq!(outputs(&mut solver, &mut circuit, &[(1, 1)]), (0.0, 5.0));
        // Set and reset act without a clock, and both together raise both outputs.
        assert_eq!(
            outputs(&mut solver, &mut circuit, &[(3, 1 - idle)]),
            (5.0, 0.0)
        );
        assert_eq!(
            outputs(&mut solver, &mut circuit, &[(2, 1 - idle)]),
            (5.0, 5.0)
        );
        assert_eq!(outputs(&mut solver, &mut circuit, &[(3, idle)]), (0.0, 5.0));
        assert_eq!(outputs(&mut solver, &mut circuit, &[(2, idle)]), (0.0, 5.0));
    }
    // Without control pins the part has four terminals.
    let plain = Node::new(Kind::Analog(Part::DFlipFlop), INPUT, "");
    assert_eq!(plain.pins().len(), 4);
}

#[test]
fn jk_flip_flop_toggles_on_its_selected_clock_edge() {
    use super::logic::Family::Ideal;
    let [j, clock, k, q, q_bar, reset] = [
        Point(0, 0),
        Point(0, 40),
        Point(0, 80),
        Point(200, 0),
        Point(200, 80),
        Point(200, 40),
    ];
    for falling in [false, true] {
        let mut flip_flop = Node::new(Kind::Analog(Part::JkFlipFlop), INPUT, "");
        flip_flop.analog.set_control_pins(Part::JkFlipFlop, 1);
        flip_flop
            .analog
            .set_geometry(Part::JkFlipFlop, &[j, clock, k, q, q_bar, reset]);
        flip_flop
            .analog
            .set_extra(Part::JkFlipFlop, 0, Ideal.field());
        flip_flop
            .analog
            .set_extra(Part::JkFlipFlop, 4, f64::from(falling));
        let mut circuit = circuit(vec![
            logic_input(j, true),
            logic_input(clock, false),
            logic_input(k, true),
            logic_input(reset, false),
            flip_flop,
        ]);
        let mut solver = solve(&circuit);
        let q_after = |solver: &mut Solver, circuit: &mut Circuit, inputs: &[(usize, u64)]| {
            let sample = settle_inputs(solver, circuit, inputs);
            let (q, q_bar) = (sample.voltage(q).unwrap(), sample.voltage(q_bar).unwrap());
            assert_eq!(q + q_bar, 5.0);
            q > 2.5
        };
        assert!(!q_after(&mut solver, &mut circuit, &[]));
        // With J and K high, only the selected edge toggles Q.
        assert_eq!(q_after(&mut solver, &mut circuit, &[(1, 1)]), !falling);
        assert!(q_after(&mut solver, &mut circuit, &[(1, 0)]));
        assert_eq!(q_after(&mut solver, &mut circuit, &[(1, 1)]), falling);
        // K alone clears, J alone sets, and neither holds.
        q_after(&mut solver, &mut circuit, &[(1, 0), (0, 0)]);
        assert!(!q_after(&mut solver, &mut circuit, &[(1, 1)]) || falling);
        q_after(&mut solver, &mut circuit, &[(1, 0)]);
        assert!(!q_after(&mut solver, &mut circuit, &[(0, 1), (2, 0)]));
        q_after(&mut solver, &mut circuit, &[(1, 1)]);
        assert!(q_after(&mut solver, &mut circuit, &[(1, 0)]));
        assert!(q_after(&mut solver, &mut circuit, &[(0, 0), (1, 1)]));
        assert!(q_after(&mut solver, &mut circuit, &[(1, 0)]));
        // Reset clears Q without a clock.
        assert!(!q_after(&mut solver, &mut circuit, &[(3, 1)]));
    }
}

#[test]
fn timer_555_runs_as_an_astable_oscillator_between_one_and_two_thirds_of_the_supply() {
    let [discharge, sense, supply, control, output] = [
        Point(200, 0),
        Point(200, 80),
        Point(200, -80),
        Point(400, 200),
        Point(400, 0),
    ];
    let build = |integration| {
        let timer = component(
            Part::Timer555,
            &[
                discharge, sense, sense, supply, control, output, supply, GND,
            ],
        );
        let mut circuit = circuit(vec![
            rail(supply, 5.0),
            valued(Part::Resistor, &[supply, discharge], 1000.0),
            valued(Part::Resistor, &[discharge, sense], 4700.0),
            valued(Part::Capacitor, &[sense, GND], 0.1),
            timer,
        ]);
        circuit.analog.as_mut().unwrap().integration = integration;
        circuit
    };
    for integration in [Integration::Trapezoidal, Integration::ExactRcRl] {
        let mut solver = solve(&build(integration));
        // Skip the first charge from 0 V.
        for _ in 0..1000 {
            step(&mut solver);
        }
        let (mut low, mut high, mut rises, mut was_high) = (f64::MAX, f64::MIN, 0, false);
        let mut high_steps = 0;
        let steps = 4000;
        for _ in 0..steps {
            let sample = step(&mut solver);
            let capacitor = sample.voltage(sense).unwrap();
            (low, high) = (low.min(capacitor), high.max(capacitor));
            let out = sample.voltage(output).unwrap();
            assert!(out.abs() < 1e-6 || (out - 5.0).abs() < 1e-6, "{out}");
            let is_high = out > 2.5;
            rises += u32::from(is_high && !was_high);
            high_steps += u32::from(is_high);
            was_high = is_high;
        }
        // f = 1.44 / ((R1 + 2 R2) C) = 1385 Hz, so 20 ms holds 27.7 periods.
        assert!(
            (26..=29).contains(&rises),
            "{integration:?}: {rises} periods"
        );
        near(low, 5.0 / 3.0, 0.12);
        near(high, 10.0 / 3.0, 0.12);
        // Duty = (R1 + R2) / (R1 + 2 R2) = 0.548.
        near(f64::from(high_steps) / f64::from(steps), 0.548, 0.03);
        // The control pin sits at two thirds of the supply.
        near(solver.sample().voltage(control).unwrap(), 10.0 / 3.0, 1e-6);
    }
}

#[test]
fn counter_counts_wraps_resets_and_reverses() {
    use super::logic::Family::Ideal;
    let (clock, reset, direction) = (Point(0, 0), Point(0, 80), Point(0, 160));
    let outputs: Vec<Point> = (0..3).map(|row| Point(200, 40 * row)).collect();
    let build = |modulus: f64, falling: bool| {
        let part = Part::Counter;
        let mut counter = Node::new(Kind::Analog(part), INPUT, "");
        counter.analog.set_counter(3, true);
        let mut pins = vec![clock, reset];
        pins.extend(&outputs);
        pins.push(direction);
        counter.analog.set_geometry(part, &pins);
        counter.analog.set_extra(part, 0, Ideal.field());
        counter.analog.set_extra(part, 2, modulus);
        counter.analog.set_extra(part, 4, f64::from(falling));
        circuit(vec![
            logic_input(clock, false),
            logic_input(reset, false),
            logic_input(direction, false),
            counter,
        ])
    };
    let value = |sample: &super::Sample| {
        // The first output is the most significant bit.
        outputs.iter().fold(0, |value, &output| {
            value << 1 | u32::from(sample.voltage(output).unwrap() > 2.5)
        })
    };
    let mut circuit = build(0.0, false);
    let reopened = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(reopened, circuit);
    assert_eq!(reopened.nodes[3].pins().len(), 6);
    let mut solver = solve(&circuit);
    let pulse = |solver: &mut Solver, circuit: &mut Circuit| {
        settle_inputs(solver, circuit, &[(0, 1)]);
        value(&settle_inputs(solver, circuit, &[(0, 0)]))
    };
    // Eight rising edges run through the full range and wrap.
    let counted: Vec<u32> = (0..9).map(|_| pulse(&mut solver, &mut circuit)).collect();
    assert_eq!(counted, [1, 2, 3, 4, 5, 6, 7, 0, 1]);
    // The direction pin counts down, through zero.
    settle_inputs(&mut solver, &mut circuit, &[(2, 1)]);
    assert_eq!(pulse(&mut solver, &mut circuit), 0);
    assert_eq!(pulse(&mut solver, &mut circuit), 7);
    // Reset clears without a clock and holds while asserted.
    assert_eq!(
        value(&settle_inputs(&mut solver, &mut circuit, &[(1, 1)])),
        0
    );
    assert_eq!(pulse(&mut solver, &mut circuit), 0);

    // A modulus of five wraps in both directions.
    let mut circuit = build(5.0, false);
    let mut solver = solve(&circuit);
    let counted: Vec<u32> = (0..6).map(|_| pulse(&mut solver, &mut circuit)).collect();
    assert_eq!(counted, [1, 2, 3, 4, 0, 1]);
    settle_inputs(&mut solver, &mut circuit, &[(2, 1)]);
    assert_eq!(pulse(&mut solver, &mut circuit), 0);
    assert_eq!(pulse(&mut solver, &mut circuit), 4);

    // A falling-edge counter advances when the clock returns low.
    let mut circuit = build(0.0, true);
    let mut solver = solve(&circuit);
    assert_eq!(
        value(&settle_inputs(&mut solver, &mut circuit, &[(0, 1)])),
        0
    );
    assert_eq!(
        value(&settle_inputs(&mut solver, &mut circuit, &[(0, 0)])),
        1
    );

    // The standard layout has four bits and no direction pin.
    let plain = Node::new(Kind::Analog(Part::Counter), INPUT, "");
    let names: Vec<&str> = plain.pins().iter().map(|pin| pin.name).collect();
    assert_eq!(names, ["Clock", "Reset", "Q3", "Q2", "Q1", "Q0"]);
}

#[test]
fn tunnels_with_the_same_name_share_a_net_and_carry_its_current() {
    let far = Point(400, 0);
    let mut solver = solve(&circuit(vec![
        rail(INPUT, 5.0),
        Node::new(Kind::Tunnel, INPUT, "BUS"),
        Node::new(Kind::Tunnel, far, " BUS "),
        // Another name and an unnamed tunnel stay separate.
        Node::new(Kind::Tunnel, Point(400, 200), "OTHER"),
        Node::new(Kind::Tunnel, Point(600, 200), ""),
        valued(Part::Resistor, &[far, Point(400, 120)], 1000.0),
        valued(Part::Resistor, &[Point(400, 200), Point(400, 120)], 1000.0),
        valued(Part::Resistor, &[Point(600, 200), Point(400, 120)], 1000.0),
        component(Part::Ground, &[Point(400, 120)]),
    ]));
    let sample = step(&mut solver);
    near(sample.voltage(far).unwrap(), 5.0, 1e-9);
    near(sample.voltage(Point(400, 200)).unwrap(), 0.0, 1e-9);
    near(sample.voltage(Point(600, 200)).unwrap(), 0.0, 1e-9);
    // The rail supplies the load behind the tunnel.
    near(sample.pin_currents[0][0].abs(), 0.005, 1e-9);
}

#[test]
fn every_pole_of_a_relay_follows_the_coil() {
    let coil = Point(60, -80);
    let contacts: Vec<Point> = (0..6).map(|index| Point(300, 40 * index)).collect();
    for integration in [Integration::Trapezoidal, Integration::ExactRcRl] {
        let mut relay = Node::new(Kind::Analog(Part::Relay), INPUT, "");
        relay.analog.set_relay(3, 0);
        let mut pins = vec![coil, GND];
        for pole in contacts.chunks(2) {
            pins.extend([INPUT, pole[0], pole[1]]);
        }
        relay.analog.set_geometry(Part::Relay, &pins);
        relay.analog.set_value(Part::Relay, 1e-6);
        relay.analog.set_extra(Part::Relay, 3, 0.02);
        let mut parts = vec![rail(INPUT, 5.0), rail(coil, 1.0), relay];
        parts.extend(
            contacts
                .iter()
                .map(|&contact| valued(Part::Resistor, &[contact, GND], 1000.0)),
        );
        let mut circuit = circuit(parts);
        circuit.analog.as_mut().unwrap().integration = integration;
        let reopened = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reopened, circuit);
        assert_eq!(reopened.nodes[2].pins().len(), 11);
        let mut solver = solve(&circuit);
        let levels = |sample: &super::Sample| -> Vec<bool> {
            contacts
                .iter()
                .map(|&contact| sample.voltage(contact).unwrap() > 4.9)
                .collect()
        };
        // Every normally closed contact conducts at rest.
        let initial = step(&mut solver);
        assert_eq!(initial.switches[2], Some(0));
        assert_eq!(levels(&initial), [true, false, true, false, true, false]);
        // The poles change in the same step.
        for _ in 0..8 {
            let moving = levels(&step(&mut solver));
            assert!(
                moving[2..].chunks(2).all(|pole| pole == &moving[..2]),
                "{moving:?}"
            );
        }
        let pulled = solver.sample();
        assert_eq!(pulled.switches[2], Some(1));
        assert_eq!(levels(&pulled), [false, true, false, true, false, true]);
    }
}

#[test]
fn relay_modes_delay_one_direction_or_latch() {
    let coil = Point(60, -80);
    let (nc, no) = (Point(220, 0), Point(220, 80));
    let build = |mode: u8| {
        let mut relay = Node::new(Kind::Analog(Part::Relay), INPUT, "");
        relay.analog.set_relay(1, mode);
        relay
            .analog
            .set_geometry(Part::Relay, &[coil, GND, INPUT, nc, no]);
        relay.analog.set_value(Part::Relay, 1e-6);
        // Ten steps of travel.
        relay.analog.set_extra(Part::Relay, 3, 0.05);
        circuit(vec![
            rail(INPUT, 5.0),
            logic_input(coil, false),
            relay,
            valued(Part::Resistor, &[nc, GND], 1000.0),
            valued(Part::Resistor, &[no, GND], 1000.0),
        ])
    };
    // Steps until the relay reaches the given position after the coil
    // changes.
    let travel = |solver: &mut Solver, circuit: &mut Circuit, energise: bool, target: u64| {
        circuit.nodes[1].initial = u64::from(energise);
        *solver = solver.after_switch(circuit);
        (1..40)
            .find(|_| step(solver).switches[2] == Some(target))
            .unwrap_or(40)
    };
    // An on-delay relay takes its time to pull in and releases at once.
    let mut circuit = build(1);
    let mut solver = solve(&circuit);
    assert!(travel(&mut solver, &mut circuit, true, 1) >= 10);
    assert!(travel(&mut solver, &mut circuit, false, 0) <= 3);
    // An off-delay relay does the opposite.
    let mut circuit = build(2);
    let mut solver = solve(&circuit);
    assert!(travel(&mut solver, &mut circuit, true, 1) <= 3);
    assert!(travel(&mut solver, &mut circuit, false, 0) >= 10);
    // A latching relay changes over on each pulse and holds between them.
    let mut circuit = build(3);
    let reopened = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(reopened, circuit);
    assert_eq!(reopened.nodes[2].analog.relay_mode(), 3);
    let mut solver = solve(&circuit);
    assert!(travel(&mut solver, &mut circuit, true, 1) < 40);
    assert_eq!(travel(&mut solver, &mut circuit, false, 0), 40);
    assert_eq!(solver.sample().switches[2], Some(1));
    assert!(travel(&mut solver, &mut circuit, true, 0) < 40);
    assert_eq!(travel(&mut solver, &mut circuit, false, 1), 40);
}

#[test]
fn decoded_counter_raises_one_output_per_count_and_holds_while_inhibited() {
    use super::logic::Family::Ideal;
    let (clock, reset, inhibit) = (Point(0, 0), Point(0, 80), Point(0, 160));
    let outputs: Vec<Point> = (0..10).map(|row| Point(200, 40 * row)).collect();
    let part = Part::Counter;
    let mut counter = Node::new(Kind::Analog(part), INPUT, "");
    counter.analog.set_counter(10, false);
    counter.analog.set_structure(part, 2, 1);
    counter.analog.set_structure(part, 3, 1);
    let mut pins = vec![clock, reset];
    pins.extend(&outputs);
    pins.push(inhibit);
    counter.analog.set_geometry(part, &pins);
    counter.analog.set_extra(part, 0, Ideal.field());
    let mut circuit = circuit(vec![
        logic_input(clock, false),
        logic_input(reset, false),
        logic_input(inhibit, false),
        counter,
    ]);
    let reopened = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(reopened, circuit);
    assert_eq!(reopened.nodes[3].pins().len(), 13);
    let mut solver = solve(&circuit);
    // The outputs run from Q9 down, so the active one moves up the list.
    let active = |sample: &super::Sample| -> Vec<usize> {
        outputs
            .iter()
            .enumerate()
            .filter(|&(_, &output)| sample.voltage(output).unwrap() > 2.5)
            .map(|(row, _)| 9 - row)
            .collect()
    };
    let pulse = |solver: &mut Solver, circuit: &mut Circuit| {
        settle_inputs(solver, circuit, &[(0, 1)]);
        active(&settle_inputs(solver, circuit, &[(0, 0)]))
    };
    assert_eq!(active(&settle_inputs(&mut solver, &mut circuit, &[])), [0]);
    for expected in [1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 1] {
        assert_eq!(pulse(&mut solver, &mut circuit), [expected]);
    }
    settle_inputs(&mut solver, &mut circuit, &[(2, 1)]);
    assert_eq!(pulse(&mut solver, &mut circuit), [1]);
    settle_inputs(&mut solver, &mut circuit, &[(2, 0)]);
    assert_eq!(pulse(&mut solver, &mut circuit), [2]);
    assert_eq!(
        active(&settle_inputs(&mut solver, &mut circuit, &[(1, 1)])),
        [0]
    );
}

/// A part in its standard layout with ideal logic levels.
fn chip(part: Part, at: Point, configure: impl FnOnce(&mut Node)) -> Node {
    let mut node = Node::new(Kind::Analog(part), at, "");
    node.analog
        .set_extra(part, 0, super::logic::Family::Ideal.field());
    configure(&mut node);
    node
}

fn pin(node: &Node, name: &str) -> Point {
    let pin = node.pins().into_iter().find(|pin| pin.name == name);
    node.transform(pin.unwrap_or_else(|| panic!("no pin {name}")).offset)
}

/// Logic inputs on the named pins, lowest bit first, then the part.
fn driven(part: Node, names: &[&str]) -> Circuit {
    let mut parts: Vec<Node> = names
        .iter()
        .map(|name| logic_input(pin(&part, name), false))
        .collect();
    parts.push(part);
    let mut circuit = Circuit::analog_circuit();
    circuit.nodes = parts;
    circuit
}

fn set_bits(
    solver: &mut Solver,
    circuit: &mut Circuit,
    first: usize,
    count: usize,
    value: u64,
) -> super::Sample {
    let inputs: Vec<(usize, u64)> = (0..count)
        .map(|bit| (first + bit, value >> bit & 1))
        .collect();
    settle_inputs(solver, circuit, &inputs)
}

fn high(sample: &super::Sample, point: Point) -> bool {
    sample.voltage(point).unwrap() > 2.5
}

#[test]
fn converters_scale_between_a_code_and_the_reference_voltage() {
    let adc = chip(Part::Adc, Point(200, 0), |_| {});
    let outputs: Vec<Point> = (0..4).map(|bit| pin(&adc, &format!("D{bit}"))).collect();
    for (input, code) in [(3.2, 9), (0.0, 0), (5.0, 15), (7.0, 15), (-1.0, 0)] {
        let mut circuit = Circuit::analog_circuit();
        circuit.nodes = vec![
            rail(pin(&adc, "In"), input),
            rail(pin(&adc, "Reference"), 5.0),
            adc.clone(),
        ];
        let mut solver = solve(&circuit);
        step(&mut solver);
        let sample = step(&mut solver);
        let read = (0..4).fold(0, |value, bit| {
            value | u64::from(high(&sample, outputs[bit])) << bit
        });
        assert_eq!(read, code, "{input} V");
    }

    let dac = chip(Part::Dac, Point(200, 0), |node| {
        node.analog.set_structure(Part::Dac, 0, 8);
    });
    let out = pin(&dac, "Out");
    let reference = rail(pin(&dac, "Reference"), 5.1);
    let names: Vec<String> = (0..8).map(|bit| format!("D{bit}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut circuit = driven(dac, &names);
    circuit.nodes.push(reference);
    circuit
        .nodes
        .push(valued(Part::Resistor, &[out, Point(600, 600)], 1000.0));
    circuit
        .nodes
        .push(component(Part::Ground, &[Point(600, 600)]));
    assert_eq!(Circuit::from_json(&circuit.to_json()).unwrap(), circuit);
    let mut solver = solve(&circuit);
    for code in [0u64, 1, 128, 255] {
        let sample = set_bits(&mut solver, &mut circuit, 0, 8, code);
        near(sample.voltage(out).unwrap(), code as f64 * 0.02, 1e-9);
    }
}

#[test]
fn d_flip_flop_toggles_when_its_option_is_set() {
    let part = Part::DFlipFlop;
    let flip_flop = chip(part, Point(200, 0), |node| {
        node.analog.set_extra(part, 4, 1.0);
    });
    let q = pin(&flip_flop, "Q");
    let mut circuit = driven(flip_flop, &["D", "Clock"]);
    let mut solver = solve(&circuit);
    let mut pulse = |data: u64| {
        set_bits(&mut solver, &mut circuit, 0, 1, data);
        set_bits(&mut solver, &mut circuit, 1, 1, 1);
        high(&set_bits(&mut solver, &mut circuit, 1, 1, 0), q)
    };
    assert_eq!([1, 1, 0, 1].map(&mut pulse), [true, false, false, true]);
}

#[test]
fn mosfet_body_pin_separates_the_body_junctions_from_the_source() {
    let (gate, drain, source, body) = (Point(0, 0), Point(60, -20), Point(60, 20), Point(60, 0));
    let build = |part: Part, body_volts: f64, drain_volts: f64| {
        let mut mosfet = Node::new(Kind::Analog(part), gate, "");
        mosfet.analog.set_structure(part, 0, 1);
        mosfet
            .analog
            .set_geometry(part, &[gate, drain, source, body]);
        let load = Point(200, -20);
        circuit(vec![
            rail(gate, 0.0),
            rail(load, drain_volts),
            valued(Part::Resistor, &[load, drain], 1000.0),
            valued(Part::Resistor, &[source, GND], 1000.0),
            rail(body, body_volts),
            mosfet,
        ])
    };
    // With the gate off, an N-channel body at ground blocks both junctions.
    let off = build(Part::Nmos, 0.0, 5.0);
    assert_eq!(Circuit::from_json(&off.to_json()).unwrap(), off);
    assert_eq!(off.nodes[5].pins().len(), 4);
    let sample = step(&mut solve(&off));
    near(sample.voltage(drain).unwrap(), 5.0, 0.01);
    near(sample.voltage(source).unwrap(), 0.0, 0.01);
    // A body above the source forward-biases the body-source junction.
    let sample = step(&mut solve(&build(Part::Nmos, 3.0, 5.0)));
    assert!((1.5..2.6).contains(&sample.voltage(source).unwrap()));
    // A P-channel body conducts from the channel ends into a lower body.
    let sample = step(&mut solve(&build(Part::Pmos, -3.0, 0.0)));
    assert!(sample.voltage(drain).unwrap() < -1.0);
    let sample = step(&mut solve(&build(Part::Pmos, 5.0, 0.0)));
    near(sample.voltage(drain).unwrap(), 0.0, 0.01);
}

#[test]
fn unijunction_transistor_runs_a_relaxation_oscillator() {
    let (supply, emitter, base1, base2) = (
        Point(0, -200),
        Point(200, 0),
        Point(260, 20),
        Point(260, -20),
    );
    let mut solver = solve(&circuit(vec![
        rail(supply, 10.0),
        valued(Part::Resistor, &[supply, emitter], 10_000.0),
        valued(Part::Capacitor, &[emitter, GND], 1.0),
        component(Part::Ujt, &[emitter, base1, base2]),
        valued(Part::Resistor, &[supply, base2], 470.0),
        valued(Part::Resistor, &[base1, GND], 47.0),
    ]));
    // The capacitor charges to the peak point, about 0.6 of the supply plus
    // a junction drop, then discharges through the emitter.
    let mut trace = Vec::new();
    for _ in 0..20_000 {
        trace.push(step(&mut solver).voltage(emitter).unwrap());
    }
    let peak = trace.iter().copied().fold(f64::MIN, f64::max);
    let valley = trace[4000..].iter().copied().fold(f64::MAX, f64::min);
    assert!((5.5..8.0).contains(&peak), "peak {peak}");
    assert!(valley < 3.0, "valley {valley}");
    let falls = trace
        .windows(2)
        .filter(|pair| pair[0] > 4.5 && pair[1] <= 4.5)
        .count();
    assert!(falls >= 3, "{falls} cycles in 100 ms");
}

#[test]
fn oscillator_frequency_follows_the_control_voltage() {
    let vco = Node::new(Kind::Analog(Part::Vco), Point(200, 0), "");
    let at = |name: &str| pin(&vco, name);
    let frequency = |control: f64| {
        let mut circuit = circuit(vec![
            rail(at("In"), control),
            valued(Part::Capacitor, &[at("C1"), at("C2")], 0.01),
            valued(Part::Resistor, &[at("R1"), GND], 10_000.0),
            valued(Part::Resistor, &[at("R2"), GND], 100_000.0),
            valued(Part::Resistor, &[at("Out"), GND], 10_000.0),
            vco.clone(),
        ]);
        circuit.analog.as_mut().unwrap().step_ns = 1000;
        let mut solver = solve(&circuit);
        let mut edges = 0;
        let mut was = false;
        for _ in 0..20_000 {
            let now = step(&mut solver).voltage(at("Out")).unwrap() > 2.5;
            edges += usize::from(now && !was);
            was = now;
        }
        edges as f64 / 0.02
    };
    // The capacitor current is In / R1 + 5 V / R2 and each half cycle
    // moves the capacitor by 4 V.
    for control in [1.0, 2.5, 4.0] {
        let expected = (control / 10_000.0 + 5.0 / 100_000.0) / (2.0 * 4.0 * 0.01e-6);
        let measured = frequency(control);
        assert!(
            (measured / expected - 1.0).abs() < 0.05,
            "{control} V: {measured} vs {expected}"
        );
    }
}

#[test]
fn physical_wire_obeys_ohms_law_and_round_trips() {
    use super::wiring::{Conductor, awg_resistance};

    let resistance_per_m = awg_resistance(18, Conductor::Copper);
    near(resistance_per_m, 0.02095, 0.00001);
    near(
        awg_resistance(18, Conductor::Aluminium) / resistance_per_m,
        2.8264 / 1.7241,
        1e-12,
    );
    for length in [1.0, 4.0] {
        let mut wire = valued(Part::PhysicalWire, &[INPUT, OUTPUT], length);
        wire.analog
            .set_extra(Part::PhysicalWire, 0, resistance_per_m);
        let circuit = circuit(vec![
            rail(INPUT, 12.0),
            wire,
            valued(Part::Resistor, &[OUTPUT, GND], 4.0),
        ]);
        let reopened = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reopened, circuit);
        let sample = step(&mut solve(&reopened));
        let current = 12.0 / (4.0 + length * resistance_per_m);
        near(sample.voltage(OUTPUT).unwrap(), 4.0 * current, 1e-11);
        near(sample.currents[1].unwrap(), current, 1e-11);
        near(sample.pin_currents[1][1], -current, 1e-11);
    }
}

#[test]
fn lumped_cable_loop_current_matches_the_rl_step() {
    let return_pin = Point(120, 120);
    let mut cable = valued(Part::Cable, &[INPUT, GND, OUTPUT, return_pin], 10.0);
    super::wiring::CABLES[0].apply(Part::Cable, &mut cable.analog);
    cable.analog.set_extra(Part::Cable, 3, 0.0);
    let mut circuit = circuit(vec![
        rail(INPUT, 1.0),
        cable,
        valued(Part::Resistor, &[OUTPUT, return_pin], 2.0),
    ]);
    let settings = circuit.analog.as_mut().unwrap();
    settings.step_ns = 50;
    settings.integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    let resistance = 2.0 + 10.0 * (0.03281 + 0.0124678);
    let time_constant = 10.0 * 0.351067e-6 / resistance;
    for _ in 0..120 {
        let sample = step(&mut solver);
        let expected = -(-sample.time / time_constant).exp_m1() / resistance;
        near(sample.currents[1].unwrap(), expected, 1e-10);
        near(
            sample.voltage(return_pin).unwrap(),
            0.124678 * expected,
            1e-10,
        );
        near(sample.pin_currents[1].iter().sum(), 0.0, 1e-12);
    }
}

#[test]
fn lumped_cable_divides_shunt_capacitance_between_its_ends() {
    let sending = Point(60, 0);
    let mut cable = valued(Part::Cable, &[sending, GND, OUTPUT, GND], 100.0);
    for (i, value) in [10.0, 1.0, 0.0, 100.0].into_iter().enumerate() {
        cable.analog.set_extra(Part::Cable, i, value);
    }
    let mut circuit = circuit(vec![
        rail(INPUT, 5.0),
        valued(Part::Resistor, &[INPUT, sending], 1000.0),
        cable,
    ]);
    circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
    let mut solver = solve(&circuit);
    for _ in 0..20 {
        let sample = step(&mut solver);
        // Two 1 kΩ series sections and 5 nF per end. The normalized
        // nodal conductance matrix is [[2, -1], [-1, 1]].
        let time = sample.time / 5e-6;
        let root = 5.0_f64.sqrt();
        let low = (3.0 - root) / 2.0;
        let high = (3.0 + root) / 2.0;
        let expected =
            5.0 * (1.0 - (high * (-low * time).exp() - low * (-high * time).exp()) / root);
        near(sample.voltage(OUTPUT).unwrap(), expected, 1e-10);
    }
}

#[test]
fn fractional_line_delay_loss_and_independent_returns() {
    let left_return = Point(0, 80);
    let right_return = Point(120, 80);
    let mut line = valued(
        Part::DistributedCable,
        &[INPUT, left_return, OUTPUT, right_return],
        0.5,
    );
    for (index, value) in [75.0, 5.0, 40.0].into_iter().enumerate() {
        line.analog.set_extra(Part::DistributedCable, index, value);
    }
    for integration in [
        Integration::Trapezoidal,
        Integration::BackwardEuler,
        Integration::ExactRcRl,
    ] {
        let mut circuit = circuit(vec![
            rail(left_return, 2.0),
            rail(INPUT, 3.0),
            rail(right_return, -4.0),
            line.clone(),
            valued(Part::Resistor, &[OUTPUT, right_return], 75.0),
        ]);
        let settings = circuit.analog.as_mut().unwrap();
        settings.step_ns = 1;
        settings.integration = integration;
        let mut solver = solve(&circuit);
        for expected in [0.0, 0.0, 0.05, 0.1, 0.1] {
            let sample = step(&mut solver);
            near(sample.voltage(OUTPUT).unwrap(), -4.0 + expected, 1e-12);
            near(sample.pin_currents[3][2], -expected / 75.0, 1e-12);
            near(sample.pin_currents[3].iter().sum(), 0.0, 1e-12);
        }
    }
}

#[test]
fn belden_1505a_preset_scales_transit_time_and_attenuation_with_length() {
    let near_end = Point(60, 0);
    for length in [5.0, 10.0, 20.0] {
        let mut cable = valued(
            Part::DistributedCable,
            &[near_end, GND, OUTPUT, GND],
            length,
        );
        super::wiring::CABLES[0].apply(Part::DistributedCable, &mut cable.analog);
        assert_eq!(cable.analog.value(), length);
        let mut circuit = circuit(vec![
            rail(INPUT, 1.4),
            valued(Part::Resistor, &[INPUT, near_end], 75.0),
            cable,
            valued(Part::Resistor, &[OUTPUT, GND], 75.0),
        ]);
        circuit.analog.as_mut().unwrap().step_ns = 1;
        let mut solver = solve(&circuit);
        // Belden specifies 4.068 ns/m and 0.984 dB/100 m at 1 MHz.
        let arrival = (4.068 * length).ceil() as usize;
        let level = 0.7 * 10.0_f64.powf(-0.984 * length / 2000.0);
        for index in 0..=arrival + 2 {
            let sample = step(&mut solver);
            let voltage = sample.voltage(OUTPUT).unwrap();
            if index < arrival - 1 {
                near(voltage, 0.0, 1e-12);
            } else if index >= arrival {
                near(voltage, level, 1e-12);
            }
        }
    }
}

#[test]
fn vga_fixture_matches_the_reflection_and_termination_equations() {
    let mut circuit = vga_fixture();
    for node in &mut circuit.nodes {
        if node.kind == Kind::Analog(Part::SquareRail) {
            node.analog.set_extra(Part::SquareRail, 2, 50.0);
        }
    }
    let mut solver = solve(&circuit);
    let (source, source_ohms): (f64, f64) = (1.4, 75.0);
    let launch_52 = source * 52.0 / (source_ohms + 52.0);
    let reflection_52 = (75.0 - 52.0) / (75.0 + 52.0);
    let first_52 = launch_52 * (1.0 + reflection_52);
    let echo_52 = first_52 * reflection_52 * reflection_52;
    for index in 0..180 {
        let sample = step(&mut solver);
        for (row, expected) in match index {
            0..=39 => [Some(0.0); 4],
            40 => [Some(0.224), Some(0.1792), Some(0.448), Some(0.0)],
            41..=49 => [Some(0.7), Some(0.56), Some(1.4), Some(0.0)],
            51..=149 => [Some(0.7), Some(0.56), Some(1.4), Some(first_52)],
            153..=179 => [Some(0.7), Some(0.56), Some(1.4), Some(first_52 + echo_52)],
            _ => [None; 4],
        }
        .into_iter()
        .enumerate()
        {
            if let Some(expected) = expected {
                near(
                    sample.voltage(Point(380, 80 + row as i32 * 160)).unwrap(),
                    expected,
                    2e-12,
                );
            }
        }
    }
}

fn vga_fixture() -> Circuit {
    Circuit::from_json(include_str!(
        "../../../../examples/vga-termination.logicraft"
    ))
    .unwrap()
}

#[test]
fn vga_bright_pulse_leaves_a_delayed_ghost_with_the_wrong_cable() {
    let circuit = vga_fixture();
    assert_eq!(Circuit::from_json(&circuit.to_json()).unwrap(), circuit);
    let mut solver = solve(&circuit);
    let reflection = (75.0 - 52.0) / (75.0 + 52.0);
    let first = 1.4 * 52.0 / (75.0 + 52.0) * (1.0 + reflection);
    let echo = first * reflection * reflection;
    for index in 0..210 {
        let sample = step(&mut solver);
        let expected = match index {
            53..=78 => Some([0.7, 0.56, 1.4, first]),
            93..=149 => Some([0.0; 4]),
            // Three 50.54-step traversals. Each first contribution has
            // weight 0.46, at the first rising and falling echo samples.
            150 => Some([0.0, 0.0, 0.0, echo * 0.46_f64.powi(3)]),
            155..=189 => Some([0.0, 0.0, 0.0, echo]),
            190 => Some([0.0, 0.0, 0.0, echo * (1.0 - 0.46_f64.powi(3))]),
            194..=210 => Some([0.0; 4]),
            _ => None,
        };
        if let Some(expected) = expected {
            for (row, expected) in expected.into_iter().enumerate() {
                let voltage = sample.voltage(Point(380, 80 + row as i32 * 160)).unwrap();
                assert!(
                    (voltage - expected).abs() < 2e-12,
                    "step {index}, row {row}: {voltage} vs {expected}"
                );
            }
        }
    }
}

#[test]
fn crt_raster_shows_the_vga_ghost_from_the_solved_circuit() {
    let circuit = Circuit::from_json(include_str!(
        "../../../../examples/vga-crt-ghosting.logicraft"
    ))
    .unwrap();
    assert_eq!(Circuit::from_json(&circuit.to_json()).unwrap(), circuit);
    let mut solver = solve(&circuit);
    let screens: Vec<_> = circuit
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(index, node)| (node.kind == Kind::Analog(Part::CrtDisplay)).then_some(index))
        .collect();
    assert_eq!(screens.len(), 2);
    let startup = solver.sample();
    assert!(screens.iter().all(|&index| startup.raster(index).is_none()));
    for _ in 0..37_000 {
        assert!(solver.advance(), "{:?}", solver.sample().error);
    }
    let sample = solver.sample();
    for (component, (video, ghost)) in
        screens.into_iter().zip([(0xffffff, 0), (0xf7f7f7, 0x080808)])
    {
        let frame = sample.raster(component).expect("complete frame");
        assert_eq!(frame.size, [24, 12]);
        for row in frame.pixels.as_chunks::<24>().0 {
            let mut expected = [0; 24];
            expected[7] = video;
            expected[10] = ghost;
            assert_eq!(row, &expected, "component {component}");
        }
    }
}

#[test]
fn crt_loads_rgb_independently_against_its_own_return() {
    let inputs = [Point(100, 0), Point(100, 20), Point(100, 40)];
    let sources = [Point(0, 0), Point(0, 20), Point(0, 40)];
    let reference = Point(100, 100);
    let mut monitor = component(
        Part::CrtDisplay,
        &[
            inputs[0], inputs[1], inputs[2], reference, reference, reference,
        ],
    );
    for termination in [75.0, 0.0] {
        monitor.analog.set_value(Part::CrtDisplay, termination);
        let mut parts = vec![rail(reference, 2.0), monitor.clone()];
        for ((source, input), level) in sources.into_iter().zip(inputs).zip([1.4, 0.7, 0.35]) {
            parts.push(rail(source, 2.0 + level));
            parts.push(valued(Part::Resistor, &[source, input], 75.0));
        }
        let mut circuit = circuit(parts);
        circuit.analog.as_mut().unwrap().step_ns = 10;
        let sample = step(&mut solve(&circuit));
        for (input, level) in inputs.into_iter().zip([1.4, 0.7, 0.35]) {
            let expected = if termination == 0.0 {
                level
            } else {
                level / 2.0
            };
            near(sample.voltage(input).unwrap() - 2.0, expected, 1e-12);
        }
        near(sample.pin_currents[1].iter().sum(), 0.0, 1e-12);
    }
}

#[test]
fn configurable_op_amp_hybrid_crosses_current_limit_inside_step() {
    use super::op_amp::{Effect, OpAmpSettings, Parameter, Preset};
    // Generic preset: 25 mA source/sink limits, +/-12 V supplies. Finite gain
    // off, 1 MHz bandwidth (1 us closed-loop time constant), 1 V/us slew
    // both directions. A 100 ohm follower load binds the current limit at
    // 2.5 V out, reached 2.5 us into the first 5 us step: the crossing the
    // exact affine path cannot integrate through, so the guard must reject
    // the step and the numerical companion must take it.
    let mut model = OpAmpSettings::from_preset(Preset::Generic);
    model.set_enabled(Effect::FiniteGain, false);
    model.set_enabled(Effect::Bandwidth, true);
    model.set_enabled(Effect::SlewRate, true);
    model
        .set_value(Parameter::UnityGainBandwidth, 1e6 / TAU)
        .unwrap();
    model.set_value(Parameter::PositiveSlewRate, 1.0).unwrap();
    model.set_value(Parameter::NegativeSlewRate, 1.0).unwrap();
    let make = |integration, input| {
        let mut circuit = configurable_op_amp(model, input, 100.0, true, true);
        circuit.analog.as_mut().unwrap().integration = integration;
        circuit
    };
    for sign in [1.0, -1.0] {
        let limit = sign * 2.5;
        let allows_step = |solver: &Solver| {
            let mut candidate = vec![0.0; solver.solution.len()];
            solver.exact_op_amp.as_ref().unwrap().advance(
                &solver.branches,
                &mut candidate,
                solver.settings.step(),
            )
        };
        // Hybrid run: six limited steps, then the input drops to zero.
        let mut circuit = make(Integration::ExactRcRl, sign * 10.0);
        let mut solver = solve(&circuit);
        assert!(solver.exact_op_amp.is_some());
        let mut hybrid = Vec::new();
        for _ in 0..6 {
            assert!(!allows_step(&solver));
            let sample = step(&mut solver);
            near(sample.voltage(OUTPUT).unwrap(), limit, 1e-12);
            hybrid.push(sample.voltage(OUTPUT).unwrap());
        }
        circuit.nodes[1].analog.set_value(Part::DcRail, 0.0);
        solver = solver.after_switch(&circuit);
        for _ in 0..5 {
            assert!(!allows_step(&solver));
            let sample = step(&mut solver);
            near(sample.voltage(OUTPUT).unwrap(), limit, 1e-12);
            hybrid.push(sample.voltage(OUTPUT).unwrap());
        }
        // The drive reenters the verified region on the next step: the
        // backward-Euler companion leaves it at 5/6 V, inside the limit.
        assert!(!allows_step(&solver));
        let sample = step(&mut solver);
        near(sample.voltage(OUTPUT).unwrap(), sign * 5.0 / 6.0, 1e-12);
        hybrid.push(sample.voltage(OUTPUT).unwrap());
        // Exact stepping resumes, decaying with the 1 us time constant.
        for index in 1..=3 {
            assert!(allows_step(&solver));
            let sample = step(&mut solver);
            let expected = sign * 5.0 / 6.0 * (-5.0 * f64::from(index)).exp();
            near(sample.voltage(OUTPUT).unwrap(), expected, 1e-12);
            hybrid.push(sample.voltage(OUTPUT).unwrap());
        }
        // The same fixture run on the numerical path from the start agrees
        // with the Hybrid fallback at every 5 us sample while Hybrid is
        // falling back (through the reentry step); after exact stepping
        // resumes the two paths diverge by the numerical method's own error.
        let mut circuit = make(Integration::BackwardEuler, sign * 10.0);
        let mut solver = solve(&circuit);
        assert!(solver.exact_op_amp.is_none());
        let mut numerical = Vec::new();
        for _ in 0..6 {
            numerical.push(step(&mut solver).voltage(OUTPUT).unwrap());
        }
        circuit.nodes[1].analog.set_value(Part::DcRail, 0.0);
        solver = solver.after_switch(&circuit);
        for _ in 0..6 {
            numerical.push(step(&mut solver).voltage(OUTPUT).unwrap());
        }
        assert_eq!(numerical.len(), 12);
        for (left, right) in hybrid.iter().take(12).zip(&numerical) {
            near(*left, *right, 1e-12);
        }
        // Independent 100 ns trapezoidal reference over the full timeline:
        // it locates both crossings, passes continuously through them, and
        // agrees with the Hybrid endpoints at every 5 us boundary.
        let mut circuit = make(Integration::Trapezoidal, sign * 10.0);
        circuit.analog.as_mut().unwrap().step_ns = 100;
        let mut solver = solve(&circuit);
        let mut previous = 0.0_f64;
        let mut cross_up = None;
        let mut max_jump = 0.0_f64;
        let mut boundaries = Vec::new();
        for index in 1..=300 {
            let sample = step(&mut solver);
            let value = sample.voltage(OUTPUT).unwrap();
            max_jump = max_jump.max((value - previous).abs());
            if previous.abs() < 2.5 && value.abs() >= 2.5 {
                cross_up = Some(sample.time);
            }
            if index % 50 == 0 {
                boundaries.push(value);
            }
            previous = value;
        }
        // The ramp reaches the 2.5 V limit 2.5 us in: the crossing falls on
        // the 2.5 us fine step, inside Hybrid's first step.
        let cross_up = cross_up.unwrap();
        assert!((cross_up - 2.5e-6).abs() < 5e-8, "{cross_up}");
        circuit.nodes[1].analog.set_value(Part::DcRail, 0.0);
        solver = solver.after_switch(&circuit);
        let mut previous = limit;
        let mut cross_down = None;
        for index in 1..=500 {
            let sample = step(&mut solver);
            let value = sample.voltage(OUTPUT).unwrap();
            max_jump = max_jump.max((value - previous).abs());
            if previous.abs() >= 2.5 && value.abs() < 2.5 {
                cross_down = Some(sample.time);
            }
            if index % 50 == 0 {
                boundaries.push(value);
            }
            previous = value;
        }
        // The drive ramps down from 30 V at 1 V/us after the switch, so the
        // analytic reentry is 57.5 us; the 57.5 us fine sample still sits a
        // hair above the limit in floating point, so the reference detects
        // the first sub-limit sample at 57.6 us, inside Hybrid's twelfth step.
        let cross_down = cross_down.unwrap();
        assert!((cross_down - 57.6e-6).abs() < 5e-8, "{cross_down}");
        // No jump anywhere on the fine trace: the largest adjacent change
        // is one slew-limited fine step (0.1 V).
        assert!(max_jump <= 0.1 + 1e-9, "{max_jump}");
        // The fine reference agrees with the Hybrid endpoints at every 5 us
        // boundary while limited.
        for value in &boundaries[0..11] {
            near(*value, limit, 1e-12);
        }
        // The peak Hybrid error against the fine reference is the reentry
        // step, where the backward-Euler companion carries its own error;
        // it stays below 0.5 V and equals the pure numerical run's.
        let mut peak_error = 0.0_f64;
        for (left, right) in hybrid.iter().zip(&boundaries) {
            peak_error = peak_error.max((left - right).abs());
        }
        assert!(peak_error < 0.5, "{peak_error}");
    }
}
