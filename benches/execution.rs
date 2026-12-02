//! Run with `cargo bench --locked --bench execution` from app/.
//! The timed replay includes input writes, settling and reading the I/O endpoints.
//! The deterministic fixtures and oracle checks are shared by all timing samples.

use circuit::{Circuit, Kind, Node, Point, Signal, Wire};
use examples::Example;
use logic_workbench::format::CircuitDocument;
use logic_workbench::{
    analog, circuit, examples, import, peripherals, rom, runtime, sim, subcircuit,
};
use peripherals::Peripherals;
use sim::{Kernel, Simulator};
use std::hint::black_box;
use std::sync::Arc;
use std::time::{Duration, Instant};

const UPDATES: usize = 4096;
const SAMPLES: usize = 9;

#[derive(Clone, Copy)]
enum Endpoint {
    Net(Point),
    Pixel { node: usize, index: usize },
}

impl Endpoint {
    fn read(self, sim: &Simulator) -> Signal {
        match self {
            Self::Net(point) => sim.at(point),
            Self::Pixel { node, index } => sim
                .matrix_pixels(0, node)
                .map_or(Signal::Unknown, |pixels| bits(pixels[index].into(), 24)),
        }
    }
}

struct Event {
    writes: Vec<(usize, Signal)>,
    expected: Vec<Signal>,
}

impl Event {
    fn apply(&self, sim: &mut Simulator) {
        for &(source, value) in &self.writes {
            sim.set_source(source, value);
        }
        sim.settle();
    }
}

struct Workload {
    name: &'static str,
    circuit: Circuit,
    endpoints: Vec<Endpoint>,
    events: Vec<Event>,
}

impl Workload {
    fn verify(&self, kernel: Kernel) {
        let mut sim = Simulator::with_kernel(&self.circuit, kernel);
        for (update, event) in self.events.iter().enumerate() {
            event.apply(&mut sim);
            assert!(!sim.oscillating, "{} update {update}", self.name);
            for (index, (endpoint, expected)) in
                self.endpoints.iter().zip(&event.expected).enumerate()
            {
                assert_eq!(
                    endpoint.read(&sim),
                    *expected,
                    "{} update {update} endpoint {index}",
                    self.name
                );
            }
            assert_eq!(event.expected.len(), self.endpoints.len());
        }
    }

    fn replay(&self, sim: &mut Simulator) {
        for event in &self.events {
            black_box(event).apply(sim);
            for endpoint in &self.endpoints {
                black_box(endpoint.read(sim));
            }
        }
    }

    fn measure(&self, kernel: Kernel) {
        self.verify(kernel);
        measure(
            self.name,
            self.circuit.nodes.len(),
            || Simulator::with_kernel(black_box(&self.circuit), kernel),
            |sim| {
                self.replay(sim);
                self.events.len()
            },
        );
    }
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

fn bits(value: u64, width: u8) -> Signal {
    Signal::Bits(value, width)
}

fn part(kind: Kind, pos: Point, width: u8) -> Node {
    let mut node = Node::new(kind, pos, "");
    node.bits = width;
    node
}

fn pin(node: &Node, index: usize) -> Point {
    node.transform(node.pins()[index].offset)
}

fn inverter_chains(
    name: &'static str,
    lanes: usize,
    depth: usize,
    active_lanes: usize,
) -> Workload {
    let mut circuit = Circuit::default();
    let mut sources = Vec::new();
    let mut endpoints = Vec::new();
    for lane in 0..lanes {
        let y = lane as i32 * 100;
        let mut previous = Point(0, y);
        sources.push(circuit.nodes.len());
        circuit.nodes.push(part(Kind::Input, previous, 1));
        for stage in 1..=depth {
            let node = part(Kind::Not, Point(stage as i32 * 100, y), 1);
            circuit.wires.push(Wire(previous, pin(&node, 0)));
            previous = pin(&node, 1);
            circuit.nodes.push(node);
        }
        let output = Point((depth + 1) as i32 * 100, y);
        circuit.wires.push(Wire(previous, output));
        circuit.nodes.push(part(Kind::Output, output, 1));
        endpoints.push(Endpoint::Net(output));
    }
    let events = (0..UPDATES)
        .map(|update| {
            let level = ((update + 1) & 1) as u64;
            Event {
                writes: sources[..active_lanes]
                    .iter()
                    .map(|&source| (source, bits(level, 1)))
                    .collect(),
                expected: (0..lanes)
                    .map(|lane| {
                        let input = if lane < active_lanes { level } else { 0 };
                        bits(input ^ (depth as u64 & 1), 1)
                    })
                    .collect(),
            }
        })
        .collect();
    Workload {
        name,
        circuit,
        endpoints,
        events,
    }
}

fn clocked_counter() -> Workload {
    let circuit = Example::AutomaticCounter.circuit();
    let clock = circuit
        .nodes
        .iter()
        .position(|n| n.kind == Kind::Clock)
        .unwrap();
    let output = circuit.nodes.iter().find(|n| n.label == "Q").unwrap().pos;
    Workload {
        name: "clocked-counter",
        circuit,
        endpoints: vec![Endpoint::Net(output)],
        events: (0..UPDATES)
            .map(|update| Event {
                writes: vec![(clock, bits(((update + 1) & 1) as u64, 1))],
                expected: vec![bits(((update / 2 + 1) & 15) as u64, 4)],
            })
            .collect(),
    }
}

/// A subcircuit with a stateful feedback loop and a long gate chain inside,
/// driving a top-level output. The chain compiles under Execute but stays
/// dirty under Planned, so the workload separates the two kernels.
fn subcircuit_execute_workload(
    name: &'static str,
    chain: usize,
    instances: usize,
    updates: usize,
) -> Workload {
    let directory = tempfile::tempdir().expect("tempdir for subcircuit fixture");
    let path = directory.path().join("execute-box.logicraft");
    let mut clock = Node::new(Kind::Clock, Point(0, 0), "CLK");
    clock.frequency = 1000;
    let mut dff = Node::new(Kind::Dff, Point(140, 40), "");
    dff.initial = 1;
    let mut inner = Circuit {
        nodes: vec![
            Node::new(Kind::Input, Point(0, 120), "RX"),
            clock,
            dff,
            Node::new(Kind::Not, Point(140, 120), ""),
            Node::new(Kind::And, Point(280, 100), ""),
            Node::new(Kind::Output, Point(440 + chain as i32 * 100, 100), "TX"),
        ],
        ..Circuit::default()
    };
    for index in 0..chain {
        inner.nodes.push(Node::new(
            Kind::Not,
            Point(400 + index as i32 * 100, 100),
            "",
        ));
    }
    inner.wire_path(&[Point(0, 0), Point(0, 60), Point(140, 60)]);
    inner.wire_path(&[
        Point(200, 40),
        Point(260, 40),
        Point(260, 100),
        Point(280, 100),
    ]);
    inner.wire_path(&[
        Point(200, 40),
        Point(220, 40),
        Point(220, 160),
        Point(140, 160),
        Point(140, 120),
    ]);
    inner.wire_path(&[
        Point(180, 120),
        Point(180, 180),
        Point(120, 180),
        Point(120, 40),
        Point(140, 40),
    ]);
    inner.wire_path(&[
        Point(0, 120),
        Point(0, 200),
        Point(280, 200),
        Point(280, 140),
    ]);
    inner.wire_path(&[Point(340, 120), Point(400, 100)]);
    for index in 0..chain - 1 {
        let left = Point(440 + index as i32 * 100, 100);
        let right = Point(400 + (index + 1) as i32 * 100, 100);
        inner.wires.push(Wire(left, right));
    }
    inner.wire_path(&[
        Point(440 + (chain - 1) as i32 * 100, 100),
        inner.nodes[5].pos,
    ]);
    inner.save(&path).expect("save subcircuit fixture");
    let module = import::module(&path).expect("load subcircuit fixture");
    let mut circuit = Circuit::default();
    for index in 0..instances {
        let y = index as i32 * 200;
        let box_node = subcircuit::component(Arc::clone(&module), Point(0, y));
        let input = part(Kind::Input, Point(0, y), 1);
        let output = part(Kind::Output, Point(170, y), 1);
        let pins = box_node.pins();
        circuit.wires.extend([
            Wire(pin(&input, 0), box_node.transform(pins[0].offset)),
            Wire(box_node.transform(pins[2].offset), pin(&output, 0)),
        ]);
        circuit.nodes.extend([input, output, box_node]);
    }
    // Only the first instance changes. The other instances are present at
    // construction, then remain idle during the sparse replay.
    let endpoint = pin(&circuit.nodes[1], 0);
    Workload {
        name,
        circuit,
        endpoints: vec![Endpoint::Net(endpoint)],
        events: (0..updates)
            .map(|update| Event {
                writes: vec![(0, bits((update & 1) as u64, 1))],
                expected: vec![bits((update & 1) as u64, 1)],
            })
            .collect(),
    }
}

fn wide_logic() -> Workload {
    const LANES: usize = 32;
    let mut circuit = Circuit::default();
    let mut endpoints = Vec::new();
    for lane in 0..LANES {
        let y = lane as i32 * 160;
        let left = Point(0, y);
        let right = Point(0, y + 100);
        let either = part(Kind::Or, Point(100, y), 8);
        let one = part(Kind::Xor, Point(100, y + 60), 8);
        let output = part(Kind::And, Point(220, y), 8);
        let sink = Point(320, y);
        circuit.wires.extend([
            Wire(left, pin(&either, 0)),
            Wire(left, pin(&one, 0)),
            Wire(right, pin(&either, 1)),
            Wire(right, pin(&one, 1)),
            Wire(pin(&either, 2), pin(&output, 0)),
            Wire(pin(&one, 2), pin(&output, 1)),
            Wire(pin(&output, 2), sink),
        ]);
        circuit.nodes.extend([
            part(Kind::Input, left, 8),
            part(Kind::Input, right, 8),
            either,
            one,
            output,
            part(Kind::Output, sink, 8),
        ]);
        endpoints.push(Endpoint::Net(sink));
    }
    let events = (0..UPDATES)
        .map(|update| {
            let mut writes = Vec::with_capacity(2 * LANES);
            let mut expected = Vec::with_capacity(LANES);
            for lane in 0..LANES {
                let a = ((update + lane) & 255) as u64;
                let b = ((update * 7 + lane * 11) & 255) as u64;
                let left = match update % 13 {
                    0 => Signal::Z,
                    1 => Signal::Conflict,
                    2 => Signal::Unknown,
                    _ => bits(a, 8),
                };
                writes.extend([(lane * 6, left), (lane * 6 + 1, bits(b, 8))]);
                expected.push(match left {
                    Signal::Bits(..) => bits(a ^ b, 8),
                    _ => Signal::Unknown,
                });
            }
            Event { writes, expected }
        })
        .collect();
    Workload {
        name: "wide-logic",
        circuit,
        endpoints,
        events,
    }
}

fn shared_rom_bus() -> Workload {
    let mut circuit = Circuit::default();
    let mut outputs = Vec::new();
    for (row, contents) in ["0,1,2,3", "ff,fe,fd,fc"].into_iter().enumerate() {
        let mut rom = part(Kind::Rom, Point(100, row as i32 * 100), 8);
        rom.address_bits = 2;
        rom.rom = Some(Arc::new(rom::RomImage::from_text(contents).unwrap()));
        circuit.nodes.push(part(Kind::Input, pin(&rom, 0), 2));
        circuit.nodes.push(part(Kind::Input, pin(&rom, 1), 1));
        outputs.push(pin(&rom, 2));
        circuit.nodes.push(rom);
    }
    let bus = Point(240, outputs[0].1);
    let bend = Point(bus.0, outputs[1].1);
    circuit.wires.extend([
        Wire(outputs[0], bus),
        Wire(outputs[1], bend),
        Wire(bend, bus),
    ]);
    circuit.nodes.push(part(Kind::Output, bus, 8));
    Workload {
        name: "shared-rom-bus",
        circuit,
        endpoints: vec![Endpoint::Net(bus)],
        events: (0..UPDATES)
            .map(|update| {
                let select = update & 3;
                let address = ((update / 4) & 3) as u64;
                let unknown = update & 16 != 0;
                let first = if unknown {
                    Signal::Unknown
                } else {
                    bits(address, 2)
                };
                let expected = match select {
                    0 => Signal::Z,
                    1 if unknown => Signal::Unknown,
                    1 => bits(address, 8),
                    2 => bits(255 - address, 8),
                    _ if unknown => Signal::Unknown,
                    _ => Signal::Conflict,
                };
                Event {
                    writes: vec![
                        (0, first),
                        (1, bits((select & 1) as u64, 1)),
                        (3, bits(address, 2)),
                        (4, bits((select >> 1) as u64, 1)),
                    ],
                    expected: vec![expected],
                }
            })
            .collect(),
    }
}

fn clocked_display() -> Workload {
    let mut circuit = Example::PixelPainter.circuit();
    let index = |label| circuit.nodes.iter().position(|n| n.label == label).unwrap();
    let color = index("COLOR");
    let clock = index("CLK");
    let display = circuit
        .nodes
        .iter()
        .position(|n| n.kind == Kind::MatrixDisplay)
        .unwrap();
    // Stage the initial color before the first rising edge.
    circuit.nodes[color].initial = 0xe0;
    Workload {
        name: "clocked-display",
        circuit,
        endpoints: vec![Endpoint::Pixel {
            node: display,
            index: 2 * 8 + 3,
        }],
        events: (0..UPDATES)
            .map(|update| {
                let (latched, rgb) = if update & 2 == 0 {
                    (0xe0, 0xff0000)
                } else {
                    (0x03, 0xff)
                };
                let rising = update & 1 == 0;
                Event {
                    writes: if rising {
                        vec![(clock, bits(1, 1))]
                    } else {
                        vec![(clock, bits(0, 1)), (color, bits(latched ^ 0xe3, 8))]
                    },
                    expected: vec![bits(rgb, 24)],
                }
            })
            .collect(),
    }
}

fn uart_loopback(kernel: Kernel) {
    let circuit = Example::TerminalKeyboard.circuit();
    let keyboard = circuit
        .nodes
        .iter()
        .position(|n| n.kind == Kind::Keyboard)
        .unwrap();
    let terminal = circuit
        .nodes
        .iter()
        .position(|n| n.kind == Kind::Terminal)
        .unwrap();
    let bytes: Vec<_> = (b'!'..=b'~').cycle().take(204).collect();
    let setup = || {
        let mut sim = Simulator::with_kernel(black_box(&circuit), kernel);
        let ports = Peripherals::build(&mut sim, Peripherals::default(), false, false);
        (sim, ports)
    };
    let replay = |(sim, ports): &mut (Simulator, Peripherals)| {
        ports.enqueue(sim, keyboard, &bytes);
        ports.arm(0.0);
        // Ten transmitter and ten receiver deadlines per byte, plus the final idle tick.
        let updates = 20 * bytes.len() + 1;
        for _ in 0..updates {
            let now = ports.deadline().expect("UART ran out of scheduled events");
            ports.tick(sim, now);
            sim.settle();
            ports.observe(sim, now);
        }
        assert!(ports.deadline().is_none());
        black_box(sim.terminal(0, terminal).unwrap().screen.as_ref());
        updates
    };

    let mut state = setup();
    replay(&mut state);
    let screen = &state.0.terminal(0, terminal).unwrap().screen;
    for (cell, &byte) in screen.cells.iter().zip(&bytes) {
        assert_eq!(cell.byte, byte);
    }
    assert!(
        screen.cells[bytes.len()..]
            .iter()
            .all(|cell| cell.byte == b' ')
    );
    measure("uart-loopback", circuit.nodes.len(), setup, replay);
}

fn mos6502_replay(kernel: Kernel, capture: bool) {
    let circuit = Example::Mos6502System.circuit();
    let index = |kind| {
        circuit
            .nodes
            .iter()
            .position(|node| node.kind == kind)
            .unwrap()
    };
    let clock = index(Kind::Clock);
    let cpu = index(Kind::Mos6502);
    let ram = index(Kind::Sram);
    let name = if capture {
        "6502-traced"
    } else {
        "6502-untraced"
    };
    measure(
        name,
        circuit.nodes.len(),
        || {
            let mut sim = Simulator::with_kernel(&circuit, kernel);
            if capture {
                sim.trace_cpu(Some((Vec::new(), cpu)));
            }
            sim
        },
        |sim| {
            for step in 0..UPDATES {
                sim.set_source(clock, bits((step as u64 + 1) & 1, 1));
                sim.settle();
            }
            let counter = sim.register_words(0, ram).unwrap().get(0x200);
            assert_eq!(counter, bits(82, 8));
            if capture {
                assert!(sim.instructions().unwrap().len() > 300);
            }
            UPDATES
        },
    );
}

fn analog_ladder(stages: i32) -> Circuit {
    use analog::Part;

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

fn analog_workloads(compare_diode_reduction: bool) {
    use analog::{Part, Solver};

    let example_ids: &[_] = if compare_diode_reduction {
        &["rectify"]
    } else {
        &["amp-sum", "fullrectf", "ceamp"]
    };
    let mut fixtures: Vec<_> = analog::examples::Example::GROUPS
        .iter()
        .flat_map(|(_, examples)| *examples)
        .filter(|example| example_ids.contains(&example.id))
        .map(|example| (example.id, example.circuit().unwrap(), 4096))
        .collect();
    for (name, stages, nonlinear, steps) in [
        ("linear-ladder-24", 24, false, 4096),
        ("linear-ladder-96", 96, false, 4096),
        ("linear-ladder-384", 384, false, 2048),
        ("diode-ladder-24", 24, true, 1024),
        ("diode-ladder-96", 96, true, 512),
        ("diode-ladder-384", 384, true, 96),
    ] {
        if compare_diode_reduction && !nonlinear {
            continue;
        }
        let mut circuit = analog_ladder(stages);
        let point = |stage| Point(stage * 80, 0);
        if nonlinear {
            let mut diode = Node::new(Kind::Analog(Part::Diode), point(1), "");
            diode.rotation = 3;
            circuit.nodes.push(diode);
        }
        fixtures.push((name, circuit, steps));
    }
    print_columns();
    for (name, circuit, steps) in fixtures {
        let settings = circuit.analog.unwrap();
        let newton = || Solver::new(black_box(&circuit), settings);
        let reduced = || Solver::experimental_diode_reduction(black_box(&circuit), settings);
        let replay = |solver: &mut Solver| {
            for _ in 0..steps {
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
            }
            let frame = solver.sample_with_flow(false);
            assert!(frame.time > 0.0 && frame.error.is_none(), "{name}");
            black_box(frame);
            steps
        };
        if compare_diode_reduction {
            compare_analog_waveforms(name, &circuit, steps, newton(), reduced());
        }
        measure(name, circuit.nodes.len(), newton, replay);
        if compare_diode_reduction {
            measure(
                &format!("{name}-reduced"),
                circuit.nodes.len(),
                reduced,
                replay,
            );
        }
    }
}

fn analog_junction_workloads(part: analog::Part, isolated_loads: bool) {
    use analog::semiconductor::{Family, Model, Preset, Settings};
    use analog::{Integration, Part, Solver};
    use std::f64::consts::TAU;

    let frequency = 850_000.0;
    let (family, feed, amplitude, offset) = match part {
        Part::Zener => ("zener", 150.0, 8.0, -0.5),
        Part::TunnelDiode => ("tunnel-diode", 25.0, 0.35, 0.12),
        Part::ConfigurableDiode => ("configurable-diode", 150.0, 1.2, -0.35),
        _ => ("varactor", 150.0, 1.2, -0.35),
    };
    let leakage = 1.7e-7;
    let junction = 0.8058;
    let capacitance = 30.0;
    let configured = (part == Part::ConfigurableDiode)
        .then(|| Settings::from_preset(Family::Diode, Preset::N4148).unwrap());
    let model = configured.as_ref().map(Model::new);
    print_columns();
    for (stages, steps) in [(1, 4096), (96, 512), (384, 96)] {
        let mut circuit = Circuit::analog_circuit();
        circuit.analog.as_mut().unwrap().step_ns = 5;
        let point = |stage| Point(80 * stage, 0);
        let mut source = Node::new(Kind::Analog(Part::AcRail), point(0), "");
        source.analog.set_frequency(frequency);
        source.analog.set_value(Part::AcRail, amplitude);
        source.analog.set_extra(Part::AcRail, 0, offset);
        circuit.nodes.push(source);
        for stage in 0..stages {
            let mut resistor = Node::new(Kind::Analog(Part::Resistor), point(stage), "");
            resistor
                .analog
                .set_value(Part::Resistor, feed / f64::from(stages));
            circuit.nodes.push(resistor);
        }
        let mut device = Node::new(Kind::Analog(part), point(stages), "");
        if part == Part::Varactor {
            device.analog.set_value(part, capacitance);
            device.analog.set_extra(part, 2, junction);
        }
        if let Some(configured) = configured {
            device.set_semiconductor_settings(configured).unwrap();
        } else if part != Part::TunnelDiode {
            device.analog.set_extra(part, 0, leakage);
            device.analog.set_extra(part, 1, 2.0);
        }
        circuit.nodes.extend([
            device,
            Node::new(Kind::Analog(Part::Ground), point(stages + 1), ""),
        ]);
        if isolated_loads {
            for index in 0..48 {
                let at = Point(0, 80 * (index + 1));
                let mut rail = Node::new(Kind::Analog(Part::DcRail), at, "");
                rail.analog.set_value(Part::DcRail, 2.0);
                let resistor = Node::new(Kind::Analog(Part::Resistor), at, "");
                let ground = Node::new(Kind::Analog(Part::Ground), at + Point(80, 0), "");
                circuit.nodes.extend([rail, resistor, ground]);
            }
        }
        for (integration, label) in [
            (Integration::Trapezoidal, "trap"),
            (Integration::ExactRcRl, "hybrid"),
        ] {
            let settings = analog::Settings {
                integration,
                ..circuit.analog.unwrap()
            };
            let suffix = if isolated_loads {
                "-isolated-loads"
            } else {
                ""
            };
            let name = format!("{family}-{stages}-{label}{suffix}");
            let setup = || Solver::new(black_box(&circuit), settings);
            let mut solver = setup();
            let dt = settings.step();
            let mut voltage = 0.0_f64;
            let mut displacement = 0.0;
            let mut voltage_error = 0.0_f64;
            let mut current_error = 0.0_f64;
            for index in 0..512 {
                let drive = offset + amplitude * (TAU * frequency * (dt * f64::from(index))).sin();
                let diode = |v: f64| {
                    if let Some(model) = &model {
                        model.dc([v, 0.0, 0.0]).values[0]
                    } else if part == Part::TunnelDiode {
                        4.7e-3 * (-0.525_f64 / 0.026).exp() * (v / 0.026).exp_m1()
                            + 0.047 * v * (1.0 - v / 0.1).exp()
                            + 370e-6 * (-0.37_f64).exp() * v.exp_m1()
                    } else {
                        let forward = leakage * (v / (2.0 * 0.025865)).exp_m1();
                        if part == Part::Zener && v < 0.0 {
                            forward - (0.005 - leakage) * ((-v - 5.6) / 0.025865).exp()
                        } else {
                            forward
                        }
                    }
                };
                let g = if part == Part::Varactor {
                    2e-12 * capacitance / (dt * (1.0 - voltage.min(0.0) / junction).sqrt())
                } else {
                    0.0
                };
                let charge = |v| {
                    model
                        .as_ref()
                        .map_or(0.0, |model| model.charge([v, 0.0, 0.0]).values[0])
                };
                let previous_charge = charge(voltage);
                let companion = |v| {
                    g * (v - voltage) + (charge(v) - previous_charge) * (2.0 / dt) - displacement
                };
                let span = amplitude + offset.abs();
                let mut low: f64 = -span;
                let mut high = span;
                // Independent bisection of KCL at the sampled trapezoidal companion.
                for _ in 0..56 {
                    let v = low.midpoint(high);
                    let drawn = diode(v) + companion(v);
                    if drawn > (drive - v) / feed {
                        high = v;
                    } else {
                        low = v;
                    }
                }
                let next = low.midpoint(high);
                displacement = companion(next);
                voltage = next;
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
                let sample = solver.sample_with_flow(false);
                voltage_error =
                    voltage_error.max((sample.voltage(point(stages)).unwrap() - voltage).abs());
                let current = sample.currents[stages as usize + 1].unwrap();
                current_error =
                    current_error.max((current - (displacement + diode(voltage))).abs());
            }
            if integration == Integration::ExactRcRl {
                assert!(
                    voltage_error < 1e-11 && current_error < 1e-12,
                    "{name}: {voltage_error} V, {current_error} A"
                );
            }
            println!("{name} validation: max error {voltage_error:.3e} V, {current_error:.3e} A");
            measure(&name, circuit.nodes.len(), setup, |solver| {
                for _ in 0..steps {
                    assert!(
                        solver.advance(),
                        "{name}: {:?}",
                        solver.sample_with_flow(false).error
                    );
                }
                black_box(solver.sample_with_flow(false));
                steps
            });
        }
    }
}

fn analog_newton_workloads(configurable: bool) {
    use analog::{Integration, Part, Solver};

    print_columns();
    for (stages, steps) in [(24, 1024), (96, 512), (384, 96)] {
        let mut circuit = analog_ladder(stages);
        let gate = Point(0, -80);
        let ground = Point(160, 80);
        let mut drive = Node::new(Kind::Analog(Part::AcRail), gate, "");
        drive.analog.set_frequency(4_300.0);
        drive.analog.set_value(Part::AcRail, 2.0);
        drive.analog.set_extra(Part::AcRail, 0, 2.5);
        let mos_part = if configurable {
            Part::ConfigurableMosfet
        } else {
            Part::Nmos
        };
        let diode_part = if configurable {
            Part::ConfigurableDiode
        } else {
            Part::Zener
        };
        let mut mos = Node::new(Kind::Analog(mos_part), Point(0, 0), "");
        mos.analog
            .set_geometry(mos_part, &[gate, Point(160, 0), ground]);
        let mut zener = Node::new(Kind::Analog(diode_part), Point(80, 0), "");
        zener.rotation = 3;
        if configurable {
            use analog::semiconductor::{Effect, Parameter};
            let mut mos_settings = mos.semiconductor_settings().unwrap();
            mos_settings.set_enabled(Effect::Capacitance, true);
            mos.set_semiconductor_settings(mos_settings).unwrap();
            let mut diode_settings = zener.semiconductor_settings().unwrap();
            diode_settings.set_enabled(Effect::Capacitance, true);
            diode_settings.set_enabled(Effect::Breakdown, true);
            diode_settings
                .set_value(Parameter::BreakdownVoltage, 2.0)
                .unwrap();
            zener.set_semiconductor_settings(diode_settings).unwrap();
            let base = Point(240, -80);
            let mut bias = Node::new(Kind::Analog(Part::DcRail), base, "");
            bias.analog.set_value(Part::DcRail, 0.62);
            let mut bjt = Node::new(Kind::Analog(Part::ConfigurableBjt), Point(0, 0), "");
            bjt.analog
                .set_geometry(Part::ConfigurableBjt, &[base, Point(240, 0), ground]);
            let mut bjt_settings = bjt.semiconductor_settings().unwrap();
            bjt_settings.set_enabled(Effect::Capacitance, true);
            bjt.set_semiconductor_settings(bjt_settings).unwrap();
            circuit.nodes.extend([bias, bjt]);
        } else {
            zener.analog.set_value(Part::Zener, 2.0);
        }
        circuit.nodes.extend([drive, mos, zener]);
        let settings = circuit.analog.unwrap();
        let newton = || Solver::new(black_box(&circuit), settings);
        let reduced = || {
            Solver::new(
                black_box(&circuit),
                analog::Settings {
                    integration: Integration::ExactRcRl,
                    ..settings
                },
            )
        };
        let family = if configurable {
            "configurable-semiconductors"
        } else {
            "mos-zener"
        };
        let name = format!("{family}-{stages}");
        compare_analog_waveforms(&name, &circuit, steps, newton(), reduced());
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
    }
}

fn analog_piecewise_newton_workloads() {
    use analog::{Integration, Part, Solver};
    print_columns();
    for (stages, steps) in [(24, 1024), (96, 512), (384, 96)] {
        let mut circuit = analog_ladder(stages);
        let mut comparator = Node::new(Kind::Analog(Part::Comparator), Point(0, 0), "");
        let output = Point(0, -160);
        let supply = Point(80, -160);
        comparator
            .analog
            .set_geometry(Part::Comparator, &[Point(80, 80), Point(80, 0), output]);
        let mut pullup = Node::new(Kind::Analog(Part::Resistor), output, "");
        pullup.analog.set_value(Part::Resistor, 1000.0);
        circuit.nodes.extend([
            comparator,
            pullup,
            Node::new(Kind::Analog(Part::DcRail), supply, ""),
        ]);
        let settings = circuit.analog.unwrap();
        let dense = || Solver::new(black_box(&circuit), settings);
        let hybrid = || {
            Solver::new(
                black_box(&circuit),
                analog::Settings {
                    integration: Integration::ExactRcRl,
                    ..settings
                },
            )
        };
        let name = format!("ladder-comparator-{stages}");
        compare_analog_waveforms(&name, &circuit, steps, dense(), hybrid());
        measure(&name, circuit.nodes.len(), hybrid, |solver| {
            for _ in 0..steps {
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
            }
            black_box(solver.sample_with_flow(false));
            steps
        });
    }
}

fn compare_analog_waveforms(
    name: &str,
    circuit: &Circuit,
    steps: usize,
    mut newton: analog::Solver,
    mut reduced: analog::Solver,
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

fn analog_one_pole_workloads(drive: analog::Part, parallel: u32, op_amp_gain: Option<f64>) {
    use analog::{Integration, Part, Solver};

    print_columns();
    for part in [Part::Capacitor, Part::Inductor] {
        let capacitor = part == Part::Capacitor;
        if parallel > 1 && !capacitor {
            continue;
        }
        for stages in [1, 96, 384] {
            let mut circuit = Circuit::analog_circuit();
            let point = |stage| Point(stage * 80, 0);
            let make = |part, stage| Node::new(Kind::Analog(part), point(stage), "");
            let mut source = make(drive, if op_amp_gain.is_some() { -2 } else { 0 });
            let frequency = if drive == Part::PulseVoltage {
                200_000.0
            } else {
                40_000.0
            };
            source.analog.set_frequency(frequency);
            if drive == Part::PulseVoltage {
                source.analog.set_extra(drive, 1, 7.2);
                source.analog.set_extra(drive, 2, 16.0);
                source.analog.set_geometry(drive, &[point(0), Point(0, 80)]);
            }
            circuit.nodes.push(source);
            if let Some(gain) = op_amp_gain {
                use analog::op_amp::{Effect, OpAmpSettings, Parameter};
                let mut amplifier = make(Part::ConfigurableOpAmp, -1);
                amplifier.analog.set_geometry(
                    Part::ConfigurableOpAmp,
                    &[
                        Point(80, 0),
                        Point(-80, 0),
                        Point(80, 0),
                        Point(40, -40),
                        Point(40, 40),
                    ],
                );
                let mut model = OpAmpSettings::default();
                model.set_enabled(Effect::FiniteGain, true);
                model.set_value(Parameter::Gain, gain).unwrap();
                amplifier.analog.set_op_amp(model);
                circuit.nodes.push(amplifier);
            }
            for stage in 0..stages {
                let mut resistor = make(Part::Resistor, stage);
                resistor.analog.set_value(Part::Resistor, 100.0);
                circuit.nodes.push(resistor);
            }
            let resistance = f64::from(stages) * 100.0;
            let mut storage = make(part, stages);
            let value = if capacitor {
                resistance.recip()
            } else {
                resistance * 1e-6
            };
            storage.analog.set_value(part, value / f64::from(parallel));
            storage.analog.set_series_resistance(0.0);
            circuit.nodes.extend((0..parallel).map(|_| storage.clone()));
            circuit.nodes.push(make(Part::Ground, stages + 1));
            if drive == Part::PulseVoltage {
                circuit
                    .nodes
                    .push(Node::new(Kind::Analog(Part::Ground), Point(0, 80), ""));
            }
            let label = if parallel > 1 {
                "parallel-rc"
            } else if capacitor {
                "rc"
            } else {
                "rl"
            };
            for (method, suffix) in [
                (Integration::Trapezoidal, "trap"),
                (Integration::BackwardEuler, "be"),
                (Integration::ExactRcRl, "exact"),
            ] {
                let mut settings = circuit.analog.unwrap();
                settings.integration = method;
                let prefix = if op_amp_gain.is_some() {
                    "opamp-"
                } else if drive == Part::Fm {
                    "fm-"
                } else {
                    ""
                };
                let name = format!("{prefix}{label}-{stages}-{suffix}");
                let setup = || Solver::new(black_box(&circuit), settings);
                let mut solver = setup();
                let mut max_error = 0.0_f64;
                let buffered = op_amp_gain.map_or(5.0, |gain| 5.0 * gain / (1.0 + gain));
                let equilibrium = if capacitor {
                    buffered
                } else {
                    buffered / resistance
                };
                let mut held_state = 0.0;
                let held_gain = -(-settings.step() / 1e-6).exp_m1();
                for step in 1..=64 {
                    assert!(
                        solver.advance(),
                        "{name}: {:?}",
                        solver.sample_with_flow(false).error
                    );
                    let sample = solver.sample_with_flow(false);
                    let actual = if capacitor {
                        sample.voltage(point(stages)).unwrap()
                    } else {
                        let storage_index =
                            stages as usize + 1 + usize::from(op_amp_gain.is_some());
                        sample.currents[storage_index].unwrap()
                    };
                    let time = f64::from(step) * settings.step();
                    let expected = match drive {
                        Part::AcRail => {
                            let omega = std::f64::consts::TAU * frequency;
                            let lag = (omega * 1e-6).atan();
                            equilibrium / 1.0_f64.hypot(omega * 1e-6)
                                * ((omega * time - lag).sin() + lag.sin() * (-time / 1e-6).exp())
                        }
                        Part::PulseVoltage => {
                            // From sample to sample the pulse is high for 0.7 µs,
                            // low for 4.2 µs, then high for the final 0.1 µs.
                            let cycle = (1.0 - (-0.7_f64).exp()) * (-4.3_f64).exp()
                                + (1.0 - (-0.1_f64).exp());
                            equilibrium * cycle * (-time / 1e-6).exp_m1() / (-5.0_f64).exp_m1()
                        }
                        Part::Fm => {
                            let voltage = sample.voltage(point(0)).unwrap();
                            let target = if capacitor {
                                voltage
                            } else {
                                voltage / resistance
                            };
                            held_state += held_gain * (target - held_state);
                            held_state
                        }
                        _ => -equilibrium * (-time / 1e-6).exp_m1(),
                    };
                    max_error = max_error.max((actual - expected).abs());
                }
                if method == Integration::ExactRcRl {
                    assert!(max_error <= equilibrium * 1e-10, "{name}: {max_error}");
                }
                let unit = if capacitor { "V" } else { "A" };
                println!("{name} validation: max error {max_error:.3e} {unit}");
                measure(&name, circuit.nodes.len(), setup, |solver| {
                    for _ in 0..1024 {
                        assert!(
                            solver.advance(),
                            "{name}: {:?}",
                            solver.sample_with_flow(false).error
                        );
                    }
                    black_box(solver.sample_with_flow(false));
                    1024
                });
            }
        }
    }
}

fn analog_rlc_workloads(pulse_frequency: Option<f64>) {
    use analog::{Integration, Part, Solver};

    print_columns();
    for stages in [1, 96, 384] {
        let mut circuit = Circuit::analog_circuit();
        let make = |part, stage| Node::new(Kind::Analog(part), Point(stage * 80, 0), "");
        if let Some(frequency) = pulse_frequency {
            let mut source = make(Part::PulseVoltage, 0);
            source
                .analog
                .set_geometry(Part::PulseVoltage, &[Point(0, 0), Point(0, 80)]);
            source.analog.set_frequency(frequency);
            source.analog.set_extra(Part::PulseVoltage, 1, 7.2);
            source.analog.set_extra(Part::PulseVoltage, 2, 16.0);
            circuit.nodes.push(source);
        } else {
            circuit.nodes.push(make(Part::DcRail, 0));
        }
        for stage in 0..stages {
            let mut resistor = make(Part::Resistor, stage);
            resistor
                .analog
                .set_value(Part::Resistor, 2.0 / f64::from(stages));
            circuit.nodes.push(resistor);
        }
        let mut inductor = make(Part::Inductor, stages);
        inductor.analog.set_value(Part::Inductor, 1e-6);
        inductor.analog.set_series_resistance(0.0);
        circuit.nodes.push(inductor);
        let mut capacitor = make(Part::Capacitor, stages + 1);
        capacitor.analog.set_value(Part::Capacitor, 1.0);
        circuit.nodes.push(capacitor);
        circuit.nodes.push(make(Part::Ground, stages + 2));
        if pulse_frequency.is_some() {
            circuit
                .nodes
                .push(Node::new(Kind::Analog(Part::Ground), Point(0, 80), ""));
        }

        for (integration, suffix) in [
            (Integration::Trapezoidal, "trap"),
            (Integration::BackwardEuler, "be"),
            (Integration::ExactRcRl, "exact"),
        ] {
            let mut settings = circuit.analog.unwrap();
            settings.integration = integration;
            let name = format!("rlc-{stages}-{suffix}");
            let setup = || Solver::new(black_box(&circuit), settings);
            let mut solver = setup();
            let mut voltage_error = 0.0_f64;
            let mut current_error = 0.0_f64;
            for _ in 0..64 {
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
                let sample = solver.sample_with_flow(false);
                let response = |edge: f64| {
                    let elapsed = (sample.time - edge).max(0.0) * 1e6;
                    let decay = (-elapsed).exp();
                    (5.0 * (1.0 - (1.0 + elapsed) * decay), 5.0 * elapsed * decay)
                };
                let (mut voltage, mut current) = response(0.0);
                if let Some(frequency) = pulse_frequency {
                    let period = frequency.recip();
                    for cycle in 0..=(sample.time * frequency) as u32 {
                        let start = f64::from(cycle) * period;
                        let (fall_v, fall_i) = response(0.14_f64.mul_add(period, start));
                        let (rise_v, rise_i) = response(0.98_f64.mul_add(period, start));
                        voltage += rise_v - fall_v;
                        current += rise_i - fall_i;
                    }
                }
                voltage_error = voltage_error
                    .max((sample.voltage(Point((stages + 1) * 80, 0)).unwrap() - voltage).abs());
                current_error = current_error
                    .max((sample.currents[stages as usize + 1].unwrap() - current).abs());
            }
            if integration == Integration::ExactRcRl {
                assert!(
                    voltage_error <= 1e-10 && current_error <= 1e-10,
                    "{name}: {voltage_error} V, {current_error} A"
                );
            }
            println!("{name} validation: max error {voltage_error:.3e} V, {current_error:.3e} A");
            measure(&name, circuit.nodes.len(), setup, |solver| {
                for _ in 0..1024 {
                    assert!(
                        solver.advance(),
                        "{name}: {:?}",
                        solver.sample_with_flow(false).error
                    );
                }
                black_box(solver.sample_with_flow(false));
                1024
            });
        }
    }
}

fn analog_crystal_workloads() {
    use analog::{Integration, Part, Solver};

    print_columns();
    for stages in [1, 96, 384] {
        let mut circuit = Circuit::analog_circuit();
        let make = |part, stage| Node::new(Kind::Analog(part), Point(stage * 80, 0), "");
        circuit.nodes.push(make(Part::DcRail, 0));
        for stage in 0..stages {
            let mut resistor = make(Part::Resistor, stage);
            resistor
                .analog
                .set_value(Part::Resistor, 0.5 / f64::from(stages));
            circuit.nodes.push(resistor);
        }
        let terminal = Point(stages * 80, 0);
        let mut crystal = make(Part::Crystal, stages);
        crystal.analog.set_value(Part::Crystal, 1.0);
        crystal.analog.set_extra(Part::Crystal, 0, 1e6);
        crystal.analog.set_extra(Part::Crystal, 1, 1e6);
        crystal.analog.set_extra(Part::Crystal, 2, 0.001);
        circuit
            .nodes
            .extend([crystal, make(Part::Ground, stages + 1)]);
        for (integration, suffix) in [
            (Integration::Trapezoidal, "trap"),
            (Integration::BackwardEuler, "be"),
            (Integration::ExactRcRl, "exact"),
        ] {
            let mut settings = circuit.analog.unwrap();
            settings.integration = integration;
            let name = format!("crystal-{stages}-{suffix}");
            let setup = || Solver::new(black_box(&circuit), settings);
            let mut solver = setup();
            let mut voltage_error = 0.0_f64;
            let mut current_error = 0.0_f64;
            for _ in 0..64 {
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
                let sample = solver.sample_with_flow(false);
                let z = sample.time * 1e6;
                let voltage = 5.0 * (1.0 + (-z).exp() * (-2.0 + z.cos() + z.sin()));
                let current = 2.0 * (5.0 - voltage);
                voltage_error =
                    voltage_error.max((sample.voltage(terminal).unwrap() - voltage).abs());
                current_error = current_error
                    .max((sample.currents[stages as usize + 1].unwrap() - current).abs());
            }
            if integration == Integration::ExactRcRl {
                assert!(
                    voltage_error <= 1e-10 && current_error <= 1e-10,
                    "{name}: {voltage_error} V, {current_error} A"
                );
            }
            println!("{name} validation: max error {voltage_error:.3e} V, {current_error:.3e} A");
            measure(&name, circuit.nodes.len(), setup, |solver| {
                for _ in 0..1024 {
                    assert!(
                        solver.advance(),
                        "{name}: {:?}",
                        solver.sample_with_flow(false).error
                    );
                }
                black_box(solver.sample_with_flow(false));
                1024
            });
        }
    }
}

fn analog_op_amp_dynamic_workloads() {
    use analog::op_amp::{Effect, OpAmpSettings, Parameter};
    use analog::{Integration, Part, Solver};

    print_columns();
    for stages in [1, 96, 384] {
        let mut circuit = Circuit::analog_circuit();
        let make = |part, point| Node::new(Kind::Analog(part), point, "");
        let mut source = make(Part::DcRail, Point(-160, 0));
        source.analog.set_value(Part::DcRail, 3.0);
        let mut amplifier = make(Part::ConfigurableOpAmp, Point(-80, 0));
        amplifier.analog.set_geometry(
            Part::ConfigurableOpAmp,
            &[
                Point(80, 0),
                Point(-80, 0),
                Point(80, 0),
                Point(40, -40),
                Point(40, 40),
            ],
        );
        let mut model = OpAmpSettings::default();
        model.set_enabled(Effect::Bandwidth, true);
        model.set_enabled(Effect::SlewRate, true);
        model
            .set_value(Parameter::UnityGainBandwidth, 1e6 / std::f64::consts::TAU)
            .unwrap();
        model.set_value(Parameter::PositiveSlewRate, 1.0).unwrap();
        amplifier.analog.set_op_amp(model);
        circuit.nodes.extend([source, amplifier]);
        for stage in 0..stages {
            let mut resistor = make(Part::Resistor, Point(stage * 80, 0));
            resistor
                .analog
                .set_value(Part::Resistor, 1000.0 / f64::from(stages));
            circuit.nodes.push(resistor);
        }
        circuit
            .nodes
            .push(make(Part::Ground, Point(stages * 80, 0)));
        for (integration, suffix) in [
            (Integration::Trapezoidal, "numeric"),
            (Integration::ExactRcRl, "hybrid"),
        ] {
            let mut settings = circuit.analog.unwrap();
            settings.integration = integration;
            let setup = || Solver::new(black_box(&circuit), settings);
            let name = format!("opamp-dynamic-{stages}-{suffix}");
            let mut solver = setup();
            let mut error = 0.0_f64;
            for index in 1..=64 {
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
                let sample = solver.sample_with_flow(false);
                // The 1 V/µs ramp lasts 2 µs, then the 1 µs pole settles to 3 V.
                let expected = 3.0 - (2.0 - 5.0 * f64::from(index)).exp();
                error = error.max((sample.voltage(Point(0, 0)).unwrap() - expected).abs());
            }
            if integration == Integration::ExactRcRl {
                assert!(error <= 1e-12, "{name}: {error} V");
            }
            println!("{name} validation: max error {error:.3e} V");
            measure(&name, circuit.nodes.len(), setup, |solver| {
                for _ in 0..1024 {
                    assert!(
                        solver.advance(),
                        "{name}: {:?}",
                        solver.sample_with_flow(false).error
                    );
                }
                black_box(solver.sample_with_flow(false));
                1024
            });
        }
    }
}

fn analog_op_amp_current_limit_workloads() {
    use analog::op_amp::{Effect, OpAmpSettings, Parameter, Preset};
    use analog::{Integration, Part, Solver};

    print_columns();
    for stages in [1, 96, 384] {
        let mut circuit = Circuit::analog_circuit();
        let make = |part, point| Node::new(Kind::Analog(part), point, "");
        let mut source = make(Part::DcRail, Point(-160, 0));
        source.analog.set_value(Part::DcRail, 10.0);
        let mut amplifier = make(Part::ConfigurableOpAmp, Point(-80, 0));
        amplifier.analog.set_geometry(
            Part::ConfigurableOpAmp,
            &[
                Point(80, 0),
                Point(-80, 0),
                Point(80, 0),
                Point(40, -40),
                Point(40, 40),
            ],
        );
        // Generic preset with a 25 mA source limit: a 10 V follower step
        // into a 100 ohm load binds the limit at 2.5 V out, 2.5 us into the
        // first 5 us step, so every step falls back to the numerical path.
        let mut model = OpAmpSettings::from_preset(Preset::Generic);
        model.set_enabled(Effect::FiniteGain, false);
        model.set_enabled(Effect::Bandwidth, true);
        model.set_enabled(Effect::SlewRate, true);
        model
            .set_value(Parameter::UnityGainBandwidth, 1e6 / std::f64::consts::TAU)
            .unwrap();
        model.set_value(Parameter::PositiveSlewRate, 1.0).unwrap();
        model.set_value(Parameter::NegativeSlewRate, 1.0).unwrap();
        amplifier.analog.set_op_amp(model);
        let mut positive = make(Part::DcRail, Point(-40, -40));
        positive.analog.set_value(Part::DcRail, 12.0);
        let mut negative = make(Part::DcRail, Point(-40, 40));
        negative.analog.set_value(Part::DcRail, -12.0);
        circuit
            .nodes
            .extend([source, amplifier, positive, negative]);
        for stage in 0..stages {
            let mut resistor = make(Part::Resistor, Point(stage * 80, 0));
            resistor
                .analog
                .set_value(Part::Resistor, 100.0 / f64::from(stages));
            circuit.nodes.push(resistor);
        }
        circuit
            .nodes
            .push(make(Part::Ground, Point(stages * 80, 0)));
        for (integration, suffix) in [
            (Integration::Trapezoidal, "numeric"),
            (Integration::ExactRcRl, "hybrid"),
        ] {
            let mut settings = circuit.analog.unwrap();
            settings.integration = integration;
            let setup = || Solver::new(black_box(&circuit), settings);
            let name = format!("opamp-current-limit-{stages}-{suffix}");
            let mut solver = setup();
            let mut error = 0.0_f64;
            for _ in 1..=64 {
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
                let sample = solver.sample_with_flow(false);
                // The output is pinned at the 25 mA limit through 100 ohms.
                error = error.max((sample.voltage(Point(0, 0)).unwrap() - 2.5).abs());
            }
            assert!(error <= 1e-12, "{name}: {error} V");
            println!("{name} validation: max error {error:.3e} V");
            measure(&name, circuit.nodes.len(), setup, |solver| {
                for _ in 0..1024 {
                    assert!(
                        solver.advance(),
                        "{name}: {:?}",
                        solver.sample_with_flow(false).error
                    );
                }
                black_box(solver.sample_with_flow(false));
                1024
            });
        }
    }
}

enum MemristorWorkload {
    OnePole,
    Coupled,
    Triangle,
}

fn analog_memristor_workloads(workload: MemristorWorkload) {
    use analog::{Integration, Part, Solver};

    print_columns();
    let coupled = !matches!(workload, MemristorWorkload::OnePole);
    let triangular = matches!(workload, MemristorWorkload::Triangle);
    let prefix = match workload {
        MemristorWorkload::OnePole => "memristor",
        MemristorWorkload::Coupled => "memristor-two-pole",
        MemristorWorkload::Triangle => "memristor-triangle",
    };
    for stages in [1, 96, 384] {
        let mut circuit = Circuit::analog_circuit();
        let make = |part, stage| Node::new(Kind::Analog(part), Point(stage * 80, 0), "");
        if triangular {
            let mut source = make(Part::TriangleVoltage, 0);
            source
                .analog
                .set_geometry(Part::TriangleVoltage, &[Point(0, 0), Point(0, -80)]);
            source.analog.set_value(Part::TriangleVoltage, 2.0);
            source.analog.set_extra(Part::TriangleVoltage, 0, 3.0);
            source.analog.set_frequency(25_000.0);
            circuit.nodes.extend([
                source,
                Node::new(Kind::Analog(Part::Ground), Point(0, -80), ""),
            ]);
        } else {
            circuit.nodes.push(make(Part::DcRail, 0));
        }
        for stage in 0..stages {
            let mut resistor = make(Part::Resistor, stage);
            resistor
                .analog
                .set_value(Part::Resistor, 100.0 / f64::from(stages));
            circuit.nodes.push(resistor);
        }
        let device_index = circuit.nodes.len();
        let mut device = make(Part::Memristor, stages);
        device.analog.set_value(Part::Memristor, 10.0);
        device.analog.set_extra(Part::Memristor, 0, 200.0);
        device.analog.set_extra(Part::Memristor, 2, 0.01);
        let mut capacitor = make(Part::Capacitor, stages + 1);
        capacitor.analog.set_value(Part::Capacitor, 0.03);
        let mut load = make(Part::Resistor, stages + 1);
        load.analog.set_value(Part::Resistor, 100.0);
        let first = Point((stages + 1) * 80, 0);
        let second = Point((stages + 2) * 80, 0);
        if coupled {
            capacitor
                .analog
                .set_geometry(Part::Capacitor, &[Point(0, 0), Point(160, 0)]);
        }
        circuit.nodes.extend([device, capacitor, load]);
        if coupled {
            let mut capacitor = make(Part::Capacitor, stages + 2);
            capacitor.analog.set_value(Part::Capacitor, 0.05);
            let mut resistor = make(Part::Resistor, stages + 2);
            resistor.analog.set_value(Part::Resistor, 150.0);
            circuit.nodes.extend([capacitor, resistor]);
        }
        circuit
            .nodes
            .push(make(Part::Ground, stages + 2 + i32::from(coupled)));
        for (integration, suffix) in [
            (Integration::Trapezoidal, "trap"),
            (Integration::BackwardEuler, "be"),
            (Integration::ExactRcRl, "exact"),
        ] {
            let mut settings = circuit.analog.unwrap();
            settings.integration = integration;
            let setup = || Solver::new(black_box(&circuit), settings);
            let name = format!("{prefix}-{stages}-{suffix}");
            let mut solver = setup();
            let mut voltage_error = 0.0_f64;
            let mut current_error = 0.0_f64;
            let mut reference = [0.0; 2];
            let mut current = 0.0;
            let mut fraction: f64 = 0.0;
            for index in 0..64 {
                let resistance = 300.0 - 190.0 * fraction;
                fraction = (fraction + 1000.0 * settings.step() * current).clamp(0.0, 1.0);
                let dt = settings.step();
                // The triangle turns at multiples of four steps in this fixture.
                let voltage = |index: i32| {
                    if triangular {
                        5.0 - f64::from((index % 8 - 4).abs())
                    } else {
                        5.0
                    }
                };
                let initial_drive = voltage(index);
                let final_drive = voltage(index + 1);
                if coupled {
                    let equilibrium = [250.0 / (resistance + 250.0), 150.0 / (resistance + 250.0)];
                    let a = -(resistance.recip() + 0.01) / 30e-9;
                    let b = 0.01 / 30e-9;
                    let c = 0.01 / 50e-9;
                    let d = -(0.01 + 1.0 / 150.0) / 50e-9;
                    // With an affine input, the particular solution is the
                    // instantaneous equilibrium plus A^-1 times its derivative.
                    let slope = (final_drive - initial_drive) / dt;
                    let scale = slope / (a * d - b * c);
                    let lag = [
                        scale * (d * equilibrium[0] - b * equilibrium[1]),
                        scale * (a * equilibrium[1] - c * equilibrium[0]),
                    ];
                    let [x, y] = std::array::from_fn(|i| {
                        reference[i] - (equilibrium[i] * initial_drive + lag[i])
                    });
                    let target: [f64; 2] =
                        std::array::from_fn(|i| equilibrium[i] * final_drive + lag[i]);
                    let mean = (a + d) / 2.0;
                    let spread = ((a - mean).powi(2) + b * c).sqrt();
                    let fast = ((mean - spread) * dt).exp();
                    let slow = ((mean + spread) * dt).exp();
                    let gain = (slow + fast) / 2.0;
                    let mix = (slow - fast) / (2.0 * spread);
                    reference = [
                        target[0] + gain * x + mix * ((a - mean) * x + b * y),
                        target[1] + gain * y + mix * (c * x + (d - mean) * y),
                    ];
                } else {
                    let target = 500.0 / (100.0 + resistance);
                    reference[0] = target
                        + (reference[0] - target)
                            * (-dt * (0.01 + resistance.recip()) / 30e-9).exp();
                }
                current = (final_drive - reference[0]) / resistance;
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
                let sample = solver.sample_with_flow(false);
                voltage_error =
                    voltage_error.max((sample.voltage(first).unwrap() - reference[0]).abs());
                if coupled {
                    voltage_error =
                        voltage_error.max((sample.voltage(second).unwrap() - reference[1]).abs());
                }
                current_error =
                    current_error.max((sample.currents[device_index].unwrap() - current).abs());
            }
            if integration == Integration::ExactRcRl {
                assert!(
                    voltage_error < 1e-10 && current_error < 1e-12,
                    "{name}: {voltage_error} V, {current_error} A"
                );
            }
            println!("{name} validation: max error {voltage_error:.3e} V, {current_error:.3e} A");
            measure(&name, circuit.nodes.len(), setup, |solver| {
                for _ in 0..1024 {
                    assert!(
                        solver.advance(),
                        "{name}: {:?}",
                        solver.sample_with_flow(false).error
                    );
                }
                black_box(solver.sample_with_flow(false));
                1024
            });
        }
    }
}

fn analog_relay_workloads() {
    use analog::{Integration, Part, Solver};

    print_columns();
    for stages in [1, 96, 384] {
        let mut circuit = Circuit::analog_circuit();
        let make = |part, point| Node::new(Kind::Analog(part), point, "");
        let mut drive = make(Part::DcRail, Point(0, 0));
        drive.analog.set_value(Part::DcRail, 1.0);
        circuit.nodes.push(drive);
        for stage in 0..stages {
            let mut resistor = make(Part::Resistor, Point(stage * 80, 0));
            resistor
                .analog
                .set_value(Part::Resistor, 10.0 / f64::from(stages));
            circuit.nodes.push(resistor);
        }
        let coil = Point(stages * 80, 0);
        let mut relay = make(Part::Relay, coil);
        relay.analog.set_geometry(
            Part::Relay,
            &[
                Point(0, 0),
                Point(0, 80),
                Point(80, 0),
                Point(160, 0),
                Point(160, 160),
            ],
        );
        relay.analog.set_value(Part::Relay, 20e-6);
        for (field, value) in [(0, 10.0), (1, 0.03), (3, 0.018)] {
            relay.analog.set_extra(Part::Relay, field, value);
        }
        let nc = coil + Point(160, 0);
        let no = coil + Point(160, 160);
        circuit.nodes.extend([
            relay,
            make(Part::DcRail, coil + Point(80, 0)),
            make(Part::Ground, coil + Point(0, 80)),
            make(Part::Resistor, nc),
            make(Part::Resistor, no),
            make(Part::Ground, nc + Point(80, 0)),
            make(Part::Ground, no + Point(80, 0)),
        ]);
        for (integration, suffix) in [
            (Integration::Trapezoidal, "numeric"),
            (Integration::ExactRcRl, "hybrid"),
        ] {
            let mut settings = circuit.analog.unwrap();
            settings.integration = integration;
            let setup = || Solver::new(black_box(&circuit), settings);
            let name = format!("relay-{stages}-{suffix}");
            let mut solver = setup();
            let mut current_error = 0.0_f64;
            for index in 0..64 {
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
                let sample = solver.sample_with_flow(false);
                let expected = -0.05 * (-sample.time / 1e-6).exp_m1();
                let relay = stages as usize + 1;
                current_error =
                    current_error.max((sample.currents[relay].unwrap() - expected).abs());
                let position = if index == 0 {
                    0
                } else if index < 5 {
                    2
                } else {
                    1
                };
                assert_eq!(
                    sample.switches[relay],
                    Some(position),
                    "{name} at step {index}"
                );
            }
            if integration == Integration::ExactRcRl {
                assert!(current_error < 1e-12, "{name}: {current_error} A");
            }
            println!("{name} validation: max coil-current error {current_error:.3e} A");
            measure(&name, circuit.nodes.len(), setup, |solver| {
                for _ in 0..1024 {
                    assert!(
                        solver.advance(),
                        "{name}: {:?}",
                        solver.sample_with_flow(false).error
                    );
                }
                black_box(solver.sample_with_flow(false));
                1024
            });
        }
    }
}

#[derive(Clone, Copy)]
enum Protection {
    SparkGap,
    DirectSwitch,
    DividerSwitch,
    Comparator,
}

fn analog_protection_workloads(protection: Protection) {
    use analog::{Integration, Part, Solver};

    let controlled = !matches!(protection, Protection::SparkGap);
    let family = match protection {
        Protection::SparkGap => "spark-gap",
        Protection::DirectSwitch => "controlled-switch",
        Protection::DividerSwitch => "divider-switch",
        Protection::Comparator => "comparator",
    };
    print_columns();
    for stages in [1, 96, 384] {
        let mut circuit = Circuit::analog_circuit();
        let make = |part, stage| Node::new(Kind::Analog(part), Point(stage * 80, 0), "");
        let mut drive = make(Part::DcRail, 0);
        drive.analog.set_value(Part::DcRail, 5.0);
        circuit.nodes.push(drive);
        for stage in 0..stages {
            let mut resistor = make(Part::Resistor, stage);
            resistor
                .analog
                .set_value(Part::Resistor, 1000.0 / f64::from(stages));
            circuit.nodes.push(resistor);
        }
        let frequency = 19_000.0;
        let switch = if controlled {
            let control = Point(stages * 80 + 40, 40);
            let derived = matches!(protection, Protection::DividerSwitch);
            let gate_point = if derived {
                control + Point(0, 80)
            } else {
                control
            };
            let mut gate = Node::new(Kind::Analog(Part::SquareRail), gate_point, "");
            gate.analog.set_frequency(frequency);
            gate.analog.set_value(Part::SquareRail, 2.5);
            gate.analog.set_extra(Part::SquareRail, 0, 2.5);
            circuit.nodes.push(gate);
            let part = if matches!(protection, Protection::Comparator) {
                Part::Comparator
            } else {
                Part::AnalogSwitch
            };
            let mut switch = make(part, stages);
            switch.analog.set_value(part, 100.0);
            switch.analog.set_extra(part, 0, 1e9);
            if part == Part::Comparator {
                let mut reference =
                    Node::new(Kind::Analog(Part::DcRail), control + Point(80, 0), "");
                reference.analog.set_value(Part::DcRail, 2.5);
                circuit.nodes.push(reference);
                switch
                    .analog
                    .set_geometry(part, &[Point(120, 40), Point(40, 40), Point(0, 0)]);
            } else {
                switch.analog.set_extra(part, 3, 0.0);
            }
            if derived {
                let resistor = |offset| {
                    let mut resistor = Node::new(Kind::Analog(Part::Resistor), control, "");
                    resistor
                        .analog
                        .set_geometry(Part::Resistor, &[Point(0, 0), offset]);
                    resistor.analog.set_value(Part::Resistor, 1000.0);
                    resistor
                };
                circuit.nodes.extend([
                    resistor(Point(0, 80)),
                    resistor(Point(80, 0)),
                    Node::new(Kind::Analog(Part::Ground), control + Point(80, 0), ""),
                ]);
                switch.analog.set_extra(Part::AnalogSwitch, 1, 1.25);
            }
            switch
        } else {
            let mut gap = make(Part::SparkGap, stages);
            gap.analog.set_value(Part::SparkGap, 1.0);
            gap.analog.set_extra(Part::SparkGap, 0, 100.0);
            gap.analog.set_extra(Part::SparkGap, 2, 0.01);
            gap
        };
        let device = circuit.nodes.len();
        let mut capacitor = make(Part::Capacitor, stages);
        capacitor.analog.set_value(Part::Capacitor, 0.005);
        circuit
            .nodes
            .extend([switch, capacitor, make(Part::Ground, stages + 1)]);
        for (integration, suffix) in [
            (Integration::Trapezoidal, "trap"),
            (Integration::BackwardEuler, "be"),
            (Integration::ExactRcRl, "exact"),
        ] {
            let mut settings = circuit.analog.unwrap();
            settings.integration = integration;
            let setup = || Solver::new(black_box(&circuit), settings);
            let name = format!("{family}-{stages}-{suffix}");
            let mut solver = setup();
            let mut voltage_error = 0.0_f64;
            let mut reference: f64 = 0.0;
            let mut current: f64 = 0.0;
            let mut closed = false;
            let mut time = 0.0;
            let mut current_error = 0.0_f64;
            for _ in 0..64 {
                closed = if controlled {
                    (frequency * time).rem_euclid(1.0) <= 0.5
                } else {
                    reference.abs() > 1.0 || (closed && current.abs() >= 0.01)
                };
                time += settings.step();
                let g = if closed { 0.01 } else { 1e-9 };
                let target = 0.005 / (0.001 + g);
                reference =
                    target + (reference - target) * (-settings.step() * (0.001 + g) / 5e-9).exp();
                current = g * reference;
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
                let sample = solver.sample_with_flow(false);
                let terminal = sample.voltage(Point(stages * 80, 0)).unwrap();
                voltage_error = voltage_error.max((terminal - reference).abs());
                if controlled {
                    current_error =
                        current_error.max((sample.currents[device].unwrap() - current).abs());
                }
            }
            if integration == Integration::ExactRcRl {
                assert!(
                    voltage_error <= 1e-10 && current_error <= 1e-12,
                    "{name}: {voltage_error} V, {current_error} A"
                );
            }
            if controlled {
                println!(
                    "{name} validation: max error {voltage_error:.3e} V, {current_error:.3e} A"
                );
            } else {
                println!("{name} validation: max gap-voltage error {voltage_error:.3e} V");
            }
            measure(&name, circuit.nodes.len(), setup, |solver| {
                for _ in 0..1024 {
                    assert!(
                        solver.advance(),
                        "{name}: {:?}",
                        solver.sample_with_flow(false).error
                    );
                }
                black_box(solver.sample_with_flow(false));
                1024
            });
        }
    }
}

enum BufferWorkload {
    Schmitt,
    Delay,
    Chain,
}

fn analog_sampled_buffer_workloads(workload: BufferWorkload) {
    use analog::{Integration, Part, Solver};

    print_columns();
    let delay = !matches!(workload, BufferWorkload::Schmitt);
    let chain = matches!(workload, BufferWorkload::Chain);
    let (part, family, frequency, value) = match workload {
        BufferWorkload::Schmitt => (Part::Schmitt, "schmitt", 19_000.0, 0.00012),
        BufferWorkload::Delay => (Part::DelayBuffer, "delay-buffer", 17_321.0, 20.0),
        BufferWorkload::Chain => (Part::DelayBuffer, "buffer-chain", 12_321.0, 20.0),
    };
    for (stages, steps) in [(1, 4096), (96, 512), (384, 96)] {
        let steps = if chain { 1024 } else { steps };
        let mut circuit = Circuit::analog_circuit();
        let at = |stage| Point(stage * 80, 0);
        let make = |part, point| Node::new(Kind::Analog(part), point, "");
        let mut input = make(Part::TriangleVoltage, Point(0, -80));
        input.analog.set_frequency(frequency);
        input.analog.set_value(Part::TriangleVoltage, 2.5);
        input.analog.set_extra(Part::TriangleVoltage, 0, 2.5);
        let height = if chain { 160 } else { 80 };
        let mut trigger = make(part, Point(0, -height));
        trigger
            .analog
            .set_geometry(part, &[Point(0, 0), Point(0, height)]);
        trigger.analog.set_value(part, value);
        circuit
            .nodes
            .extend([input, trigger, make(Part::Ground, Point(80, -80))]);
        if chain {
            let mut schmitt = make(Part::Schmitt, Point(0, -80));
            schmitt
                .analog
                .set_geometry(Part::Schmitt, &[Point(0, 0), Point(0, -80)]);
            schmitt.analog.set_value(Part::Schmitt, 0.0004);
            circuit.nodes.push(schmitt);
        }
        for stage in 0..stages {
            let mut resistor = make(Part::Resistor, at(stage));
            resistor
                .analog
                .set_value(Part::Resistor, 1000.0 / f64::from(stages));
            circuit.nodes.push(resistor);
        }
        let mut capacitor = make(Part::Capacitor, at(stages));
        capacitor.analog.set_value(Part::Capacitor, 0.005);
        circuit
            .nodes
            .extend([capacitor, make(Part::Ground, at(stages + 1))]);
        for (integration, label) in [
            (Integration::Trapezoidal, "trap"),
            (Integration::ExactRcRl, "hybrid"),
        ] {
            let settings = analog::Settings {
                integration,
                ..circuit.analog.unwrap()
            };
            let name = format!("{family}-{stages}-{label}");
            let setup = || Solver::new(black_box(&circuit), settings);
            let mut solver = setup();
            let dt = settings.step();
            let decay = (-dt / 5e-6).exp();
            let mut time = 0.0_f64;
            let mut output = 0.0_f64;
            let mut capacitor = 0.0;
            let mut high = false;
            let mut consecutive = 0;
            let mut schmitt_high = false;
            let mut schmitt_output = 0.0_f64;
            let mut voltage_error = 0.0_f64;
            let mut drive_error = 0.0_f64;
            for _ in 0..128 {
                let phase = (frequency * time).rem_euclid(1.0);
                let mut gate = 5.0 - 10.0 * (phase - 0.5).abs();
                if chain {
                    if gate < 1.66 {
                        schmitt_high = false;
                    } else if gate > 3.33 {
                        schmitt_high = true;
                    }
                    let target: f64 = if schmitt_high { 5.0 } else { 0.0 };
                    let limit = 400_000.0 * dt;
                    schmitt_output = target.clamp(schmitt_output - limit, schmitt_output + limit);
                    gate = schmitt_output;
                }
                if delay {
                    let next = gate > 2.5;
                    if next == high {
                        consecutive = 0;
                    } else {
                        consecutive += 1;
                        // In the 5 µs fixture a 20 µs delay expires on the
                        // fifth sample, four full intervals after the edge.
                        if consecutive == 5 {
                            high = next;
                            consecutive = 0;
                        }
                    }
                } else {
                    if gate < 1.66 {
                        high = false;
                    } else if gate > 3.33 {
                        high = true;
                    }
                }
                let target: f64 = if high { 5.0 } else { 0.0 };
                let slew_limit = 120_000.0 * dt;
                output = if delay {
                    target
                } else {
                    target.clamp(output - slew_limit, output + slew_limit)
                };
                capacitor = output + (capacitor - output) * decay;
                time += dt;
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
                let sample = solver.sample_with_flow(false);
                voltage_error =
                    voltage_error.max((sample.voltage(at(stages)).unwrap() - capacitor).abs());
                drive_error = drive_error.max((sample.voltage(at(0)).unwrap() - output).abs());
            }
            if integration == Integration::ExactRcRl {
                assert!(
                    voltage_error < 1e-10 && drive_error < 1e-12,
                    "{name}: {voltage_error} V, {drive_error} V drive"
                );
            }
            println!(
                "{name} validation: max error {voltage_error:.3e} V load, {drive_error:.3e} V drive"
            );
            measure(&name, circuit.nodes.len(), setup, |solver| {
                for _ in 0..steps {
                    assert!(
                        solver.advance(),
                        "{name}: {:?}",
                        solver.sample_with_flow(false).error
                    );
                }
                black_box(solver.sample_with_flow(false));
                steps
            });
        }
    }
}

fn analog_tri_state_workloads() {
    use analog::{Integration, Part, Solver};

    print_columns();
    for stages in [1, 96, 384] {
        let mut circuit = Circuit::analog_circuit();
        let at = |stage| Point(stage * 80, 0);
        let make = |part, point| Node::new(Kind::Analog(part), point, "");
        let clock = |point, frequency| {
            let mut input = make(Part::SquareRail, point);
            input.analog.set_frequency(frequency);
            input.analog.set_value(Part::SquareRail, 2.5);
            input.analog.set_extra(Part::SquareRail, 0, 2.5);
            input
        };
        let mut buffer = make(Part::TriStateBuffer, Point(0, -80));
        buffer.analog.set_geometry(
            Part::TriStateBuffer,
            &[Point(0, 0), Point(0, 80), Point(80, 0)],
        );
        buffer.analog.set_value(Part::TriStateBuffer, 100.0);
        buffer.analog.set_extra(Part::TriStateBuffer, 0, 5000.0);
        buffer.analog.set_extra(Part::TriStateBuffer, 1, 1000.0);
        circuit.nodes.extend([
            clock(Point(0, -80), 29_000.0),
            clock(Point(80, -80), 19_000.0),
            buffer,
        ]);
        for stage in 0..stages {
            let mut resistor = make(Part::Resistor, at(stage));
            resistor
                .analog
                .set_value(Part::Resistor, 1000.0 / f64::from(stages));
            circuit.nodes.push(resistor);
        }
        let mut capacitor = make(Part::Capacitor, at(stages));
        capacitor.analog.set_value(Part::Capacitor, 0.005);
        circuit
            .nodes
            .extend([capacitor, make(Part::Ground, at(stages + 1))]);
        for (integration, label) in [
            (Integration::Trapezoidal, "trap"),
            (Integration::ExactRcRl, "hybrid"),
        ] {
            let settings = analog::Settings {
                integration,
                ..circuit.analog.unwrap()
            };
            let name = format!("tri-state-{stages}-{label}");
            let setup = || Solver::new(black_box(&circuit), settings);
            let mut solver = setup();
            let dt = settings.step();
            let mut time = 0.0_f64;
            let mut capacitor = 0.0;
            let mut voltage_error = 0.0_f64;
            let mut current_error = 0.0_f64;
            for _ in 0..128 {
                let high = |frequency: f64| (time * frequency).rem_euclid(1.0) <= 0.5;
                let resistance = if high(19_000.0) { 100.0 } else { 5000.0 };
                let target = if high(29_000.0) { 5.0 } else { 0.0 };
                let equilibrium = 1000.0 * target / (1000.0 + resistance);
                let series = 1000.0 + 1000.0 * resistance / (1000.0 + resistance);
                capacitor = equilibrium + (capacitor - equilibrium) * (-dt / (series * 5e-9)).exp();
                let current = (capacitor - equilibrium) / series;
                time += dt;
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
                let sample = solver.sample_with_flow(false);
                voltage_error =
                    voltage_error.max((sample.voltage(at(stages)).unwrap() - capacitor).abs());
                current_error = current_error.max((sample.currents[2].unwrap() - current).abs());
            }
            if integration == Integration::ExactRcRl {
                assert!(
                    voltage_error < 1e-10 && current_error < 1e-12,
                    "{name}: {voltage_error} V, {current_error} A"
                );
            }
            println!("{name} validation: max error {voltage_error:.3e} V, {current_error:.3e} A");
            measure(&name, circuit.nodes.len(), setup, |solver| {
                for _ in 0..1024 {
                    assert!(
                        solver.advance(),
                        "{name}: {:?}",
                        solver.sample_with_flow(false).error
                    );
                }
                black_box(solver.sample_with_flow(false));
                1024
            });
        }
    }
}

fn analog_battery_workloads() {
    use analog::{Integration, Part, Solver};

    print_columns();
    for stages in [1, 96, 384] {
        let mut circuit = Circuit::analog_circuit();
        let make = |part, stage| Node::new(Kind::Analog(part), Point(stage * 80, 0), "");
        let mut battery = make(Part::Battery, 0);
        battery.rotation = 3;
        battery.analog.set_value(Part::Battery, 0.0);
        battery.analog.set_extra(Part::Battery, 0, 0.2);
        battery.analog.set_extra(Part::Battery, 1, 1.0);
        battery.analog.set_extra(Part::Battery, 2, 1.5e-6);
        circuit.nodes.push(battery);
        circuit
            .nodes
            .push(Node::new(Kind::Analog(Part::Ground), Point(0, 80), ""));
        for stage in 0..stages {
            let mut load = make(Part::Resistor, stage);
            load.analog
                .set_value(Part::Resistor, 1.8 / f64::from(stages));
            circuit.nodes.push(load);
        }
        circuit.nodes.push(make(Part::Ground, stages));
        for (integration, suffix) in [
            (Integration::Trapezoidal, "trap"),
            (Integration::BackwardEuler, "be"),
            (Integration::ExactRcRl, "exact"),
        ] {
            let mut settings = circuit.analog.unwrap();
            settings.integration = integration;
            let setup = || Solver::new(black_box(&circuit), settings);
            let name = format!("battery-{stages}-{suffix}");
            let mut solver = setup();
            let mut voltage_error = 0.0_f64;
            let mut current_error = 0.0_f64;
            for _ in 0..64 {
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
                let sample = solver.sample_with_flow(false);
                let polarization = 1.4 * (-sample.time / 1e-6).exp_m1();
                let current = -(4.2 + polarization) / 2.0;
                let voltage = -1.8 * current;
                voltage_error =
                    voltage_error.max((sample.voltage(Point(0, 0)).unwrap() - voltage).abs());
                current_error = current_error.max((sample.currents[0].unwrap() - current).abs());
            }
            if integration == Integration::ExactRcRl {
                assert!(
                    voltage_error <= 1e-10 && current_error <= 1e-10,
                    "{name}: {voltage_error} V, {current_error} A"
                );
            }
            println!("{name} validation: max error {voltage_error:.3e} V, {current_error:.3e} A");
            measure(&name, circuit.nodes.len(), setup, |solver| {
                for _ in 0..1024 {
                    assert!(
                        solver.advance(),
                        "{name}: {:?}",
                        solver.sample_with_flow(false).error
                    );
                }
                black_box(solver.sample_with_flow(false));
                1024
            });
        }
    }
}

fn analog_line_workloads() {
    use analog::{Integration, Part, Solver};

    print_columns();
    for stages in [1, 96, 384] {
        let mut circuit = Circuit::analog_circuit();
        let make = |part, point| Node::new(Kind::Analog(part), point, "");
        let mut source = make(Part::DcRail, Point(0, 0));
        source.analog.set_value(Part::DcRail, 5.0);
        circuit.nodes.push(source);
        for stage in 0..stages {
            let mut resistor = make(Part::Resistor, Point(stage * 80, 0));
            resistor
                .analog
                .set_value(Part::Resistor, 200.0 / f64::from(stages));
            circuit.nodes.push(resistor);
        }
        let left = Point(stages * 80, 0);
        let right = left + Point(80, 0);
        let mut line = make(Part::TransmissionLine, left + Point(0, 20));
        line.analog.set_value(Part::TransmissionLine, 200.0);
        line.analog.set_extra(Part::TransmissionLine, 0, 20.0);
        let mut load = make(Part::Resistor, right);
        load.analog.set_value(Part::Resistor, 200.0);
        let mut capacitor = make(Part::Capacitor, right);
        capacitor.analog.set_value(Part::Capacitor, 0.01);
        capacitor.rotation = 3;
        circuit.nodes.extend([
            line,
            load,
            capacitor,
            make(Part::Ground, left + Point(0, 40)),
            make(Part::Ground, right + Point(0, 40)),
            make(Part::Ground, right + Point(80, 0)),
            make(Part::Ground, right + Point(0, 80)),
        ]);
        for (integration, suffix) in [
            (Integration::Trapezoidal, "trap"),
            (Integration::BackwardEuler, "be"),
            (Integration::ExactRcRl, "exact"),
        ] {
            let mut settings = circuit.analog.unwrap();
            settings.integration = integration;
            let name = format!("line-{stages}-{suffix}");
            let setup = || Solver::new(black_box(&circuit), settings);
            let mut solver = setup();
            let mut voltage_error = 0.0_f64;
            for index in 1_i32..=64 {
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
                let sample = solver.sample_with_flow(false);
                // The first arrival sees a 1 µs RC time constant for one 5 µs step.
                let elapsed = 5.0 * f64::from((index - 4).max(0));
                let voltage = -2.5 * (-elapsed).exp_m1();
                voltage_error = voltage_error.max((sample.voltage(right).unwrap() - voltage).abs());
            }
            if integration == Integration::ExactRcRl {
                assert!(voltage_error <= 1e-10, "{name}: {voltage_error} V");
            }
            println!("{name} validation: max error {voltage_error:.3e} V");
            measure(&name, circuit.nodes.len(), setup, |solver| {
                for _ in 0..1024 {
                    assert!(
                        solver.advance(),
                        "{name}: {:?}",
                        solver.sample_with_flow(false).error
                    );
                }
                black_box(solver.sample_with_flow(false));
                1024
            });
        }
    }
}

fn analog_transformer_workloads(drive_kind: analog::Part, frequency: f64, memristor: bool) {
    use analog::{Integration, Part, Solver};

    print_columns();
    let saturating = drive_kind != Part::DcRail;
    let triangular = drive_kind == Part::TriangleVoltage;
    for stages in [1, 48, 192] {
        let mut circuit = Circuit::analog_circuit();
        let make = |part, point| Node::new(Kind::Analog(part), point, "");
        let input = Point(if memristor { -80 } else { 0 }, 0);
        let mut drive = make(drive_kind, input);
        if saturating {
            drive.analog.set_value(drive_kind, 0.3);
            drive.analog.set_extra(drive_kind, 0, 0.1);
            drive.analog.set_frequency(frequency);
        }
        if triangular {
            drive
                .analog
                .set_geometry(drive_kind, &[Point(0, 0), Point(0, -80)]);
            circuit
                .nodes
                .push(make(Part::Ground, input + Point(0, -80)));
        }
        if memristor {
            let mut device = make(Part::Memristor, input);
            device.analog.set_value(Part::Memristor, 0.2);
            device.analog.set_extra(Part::Memristor, 0, 2.0);
            device.analog.set_extra(Part::Memristor, 2, 1.0);
            circuit.nodes.push(device);
        }
        let transformer_index = circuit.nodes.len() + 1;
        circuit.nodes.push(drive);
        let primary = Point(stages * 80, 0);
        let secondary = primary + Point(0, 160);
        let mut transformer = make(Part::Transformer, primary);
        transformer.analog.set_geometry(
            Part::Transformer,
            &[Point(0, 0), Point(0, 80), Point(0, 160), Point(0, 80)],
        );
        transformer.analog.set_value(Part::Transformer, 2e-6);
        transformer.analog.set_extra(Part::Transformer, 1, 0.5);
        if saturating {
            transformer.analog.set_extra(Part::Transformer, 3, 0.2);
        }
        circuit.nodes.push(transformer);
        let ground = primary + Point(0, 80);
        let mut bias = make(Part::DcRail, secondary + Point(stages * 80, 0));
        bias.analog
            .set_value(Part::DcRail, if saturating { 0.15 } else { 1.0 });
        circuit.nodes.extend([make(Part::Ground, ground), bias]);
        for origin in [Point(0, 0), secondary] {
            for stage in 0..stages {
                let mut resistor = make(Part::Resistor, origin + Point(stage * 80, 0));
                resistor
                    .analog
                    .set_value(Part::Resistor, 1.0 / f64::from(stages));
                circuit.nodes.push(resistor);
            }
        }
        for (integration, suffix) in [
            (Integration::Trapezoidal, "trap"),
            (Integration::BackwardEuler, "be"),
            (Integration::ExactRcRl, "exact"),
        ] {
            let mut settings = circuit.analog.unwrap();
            settings.integration = integration;
            let prefix = if memristor {
                "transformer-memristor"
            } else if triangular && frequency > 25_000.0 {
                "fast-triangle-transformer"
            } else if triangular {
                "triangle-transformer"
            } else if saturating {
                "saturating-transformer"
            } else {
                "transformer"
            };
            let name = format!("{prefix}-{}-{suffix}", 2 * stages);
            let setup = || Solver::new(black_box(&circuit), settings);
            let mut solver = setup();
            let mut voltage_error = 0.0_f64;
            let mut current_error = 0.0_f64;
            let mut reference = [0.0; 2];
            let mut fraction = 0.0_f64;
            for index in 0..64 {
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
                let sample = solver.sample_with_flow(false);
                let (expected_voltage, expected_current) = if saturating {
                    let mut primary_resistance = 1.0;
                    if memristor {
                        primary_resistance += 2.0 - 1.8 * fraction;
                        fraction =
                            (fraction + 2000.0 * settings.step() * reference[0]).clamp(0.0, 1.0);
                    }
                    reference = saturating_transformer_reference(
                        reference,
                        f64::from(index) * settings.step(),
                        settings.step(),
                        primary_resistance,
                        |time| {
                            let phase = (frequency * time).rem_euclid(1.0);
                            if triangular {
                                1.0 - 4.0 * (phase - 0.5).abs()
                            } else {
                                (std::f64::consts::TAU * phase).sin()
                            }
                        },
                    );
                    (0.15 - reference[1], reference[0])
                } else {
                    let common = -3.0 * (-sample.time / 3e-6).exp_m1();
                    let differential = -2.0 * (-sample.time / 1e-6).exp_m1();
                    (1.0 - common + differential, common + differential)
                };
                voltage_error = voltage_error
                    .max((sample.voltage(secondary).unwrap() - expected_voltage).abs());
                current_error = current_error
                    .max((sample.currents[transformer_index].unwrap() - expected_current).abs());
            }
            if integration == Integration::ExactRcRl {
                assert!(voltage_error <= 1e-10 && current_error <= 1e-10, "{name}");
            }
            println!("{name} validation: max error {voltage_error:.3e} V, {current_error:.3e} A");
            measure(&name, circuit.nodes.len(), setup, |solver| {
                for _ in 0..1024 {
                    assert!(
                        solver.advance(),
                        "{name}: {:?}",
                        solver.sample_with_flow(false).error
                    );
                }
                black_box(solver.sample_with_flow(false));
                1024
            });
        }
    }
}

fn saturating_transformer_reference(
    mut current: [f64; 2],
    time: f64,
    step: f64,
    primary_resistance: f64,
    input: impl Fn(f64) -> f64,
) -> [f64; 2] {
    let [primary, secondary] = current.map(|i| 2e-6 / (1.0 + (i / 0.2).powi(2)));
    let mutual = 0.5 * (primary * secondary).sqrt();
    let determinant = primary * secondary - mutual * mutual;
    let rate = |t: f64, [ip, is]: [f64; 2]| {
        let vp = 0.1 + 0.3 * input(t) - primary_resistance * ip;
        let vs = 0.15 - is;
        [
            (secondary * vp - mutual * vs) / determinant,
            (primary * vs - mutual * vp) / determinant,
        ]
    };
    let h = step / 1024.0;
    for index in 0..1024 {
        let t = time + f64::from(index) * h;
        let offset =
            |slope: [f64; 2], span: f64| std::array::from_fn(|i| current[i] + span * slope[i]);
        let k1 = rate(t, current);
        let k2 = rate(t + h / 2.0, offset(k1, h / 2.0));
        let k3 = rate(t + h / 2.0, offset(k2, h / 2.0));
        let k4 = rate(t + h, offset(k3, h));
        for i in 0..2 {
            current[i] += h / 6.0 * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]);
        }
    }
    current
}

fn circuitjs_throughput() {
    use analog::{Integration, Solver};

    const STEPS: usize = 131_072;

    print_columns();
    for id in ["amp-invert", "rectify", "fullrectf", "bandpass"] {
        let example = analog::examples::Example::GROUPS
            .iter()
            .flat_map(|(_, group)| *group)
            .find(|example| example.id == id)
            .unwrap();
        let circuit = example.circuit().unwrap();
        for (name, integration) in [
            ("trapezoidal", Integration::Trapezoidal),
            ("hybrid", Integration::ExactRcRl),
        ] {
            let mut settings = circuit.analog.unwrap();
            settings.integration = integration;
            measure(
                &format!("{id}/{name}"),
                circuit.nodes.len(),
                || Solver::new(&circuit, settings),
                |solver| {
                    for _ in 0..STEPS {
                        assert!(solver.advance(), "{id}/{name} failed to solve");
                    }
                    let sample = solver.sample_with_flow(false);
                    let expected_time = STEPS as f64 * settings.step();
                    assert!((sample.time - expected_time).abs() < 1e-9, "{id}/{name}");
                    black_box(sample);
                    STEPS
                },
            );
        }
    }
}

fn circuitjs_fidelity(path: &str) {
    use analog::{Integration, Part, Solver};

    let opened = import::open(std::path::Path::new(path)).expect("open the CircuitJS1 fixture");
    assert!(opened.report.is_empty(), "{:?}", opened.report.lines());
    let mut circuit = opened.circuit;
    let mut settings = circuit.analog.expect("analog fixture");
    let switch = circuit
        .nodes
        .iter()
        .position(|node| node.kind == Kind::Analog(Part::Switch))
        .expect("switch");
    let storage = circuit
        .nodes
        .iter()
        .find(|node| matches!(node.kind, Kind::Analog(Part::Capacitor | Part::Inductor)))
        .expect("capacitor or inductor");
    let probe = storage.transform(storage.pins()[0].offset);

    for (name, integration) in [
        ("trapezoidal", Integration::Trapezoidal),
        ("hybrid", Integration::ExactRcRl),
    ] {
        circuit.nodes[switch].initial = 0;
        settings.integration = integration;
        let mut solver = Solver::new(&circuit, settings);
        for _ in 0..10 {
            assert!(solver.advance(), "settle before closing the switch");
        }
        let switched_at = solver.sample_with_flow(false).time;
        circuit.nodes[switch].initial = 1;
        let mut solver = solver.after_switch(&circuit);
        for _ in 0..8 {
            assert!(solver.advance(), "advance after closing the switch");
            let sample = solver.sample_with_flow(false);
            let voltage = sample.voltage(probe).expect("storage terminal voltage");
            println!("{name},{:.17e},{voltage:.17e}", sample.time - switched_at);
        }
    }
}

fn analog_speed() {
    use analog::{Part, Solver, TraceChannel, TraceTarget};
    use runtime::Runtime;

    const SNAPSHOT_STRIDE: usize = 128;
    const STEPS: usize = 1_024 * SNAPSHOT_STRIDE;
    const SUPPLY: Point = Point(0, 0);
    const LOAD: Point = Point(80, 0);
    const GROUND: Point = Point(0, 80);

    let example = analog::examples::Example::GROUPS
        .iter()
        .flat_map(|(_, examples)| *examples)
        .find(|example| example.id == "amp-invert")
        .unwrap();
    let amplifier = example.circuit().unwrap();
    let amplifier_traces = example.traces(&amplifier);
    let supply_trace = TraceChannel {
        target: TraceTarget::Voltage(SUPPLY),
        label: "Supply".into(),
    };

    let mut source = Node::new(Kind::Analog(Part::DcVoltage), SUPPLY, "");
    source.rotation = 3;
    let ground = Node::new(Kind::Analog(Part::Ground), GROUND, "");
    let mut dc = Circuit::analog_circuit();
    dc.nodes = vec![source, ground.clone()];
    let mut resistor = dc.clone();
    resistor
        .nodes
        .push(Node::new(Kind::Analog(Part::Resistor), SUPPLY, ""));
    resistor.wires.push(Wire(LOAD, GROUND));
    let mut led = resistor.clone();
    led.wires.clear();
    led.nodes.push(Node::new(Kind::Analog(Part::Led), LOAD, ""));
    led.wires.push(Wire(Point(160, 0), GROUND));
    let mut ac = dc.clone();
    let mut source = Node::new(Kind::Analog(Part::AcVoltage), SUPPLY, "");
    source.rotation = 3;
    ac.nodes[0] = source;

    let verify = |circuit: &Circuit, steps| {
        let mut solver = Solver::new(circuit, circuit.analog.unwrap());
        for _ in 0..steps {
            assert!(
                solver.advance(),
                "{:?}",
                solver.sample_with_flow(false).error
            );
        }
        solver.sample_with_flow(false)
    };
    let dc_sample = verify(&dc, 1);
    assert_eq!(dc_sample.voltage(SUPPLY), Some(5.0));
    assert!(!dc_sample.active);
    let resistor_sample = verify(&resistor, 1);
    assert!((resistor_sample.currents[2].unwrap() - 0.005).abs() < 1e-10);
    let led_sample = verify(&led, 1);
    let led_voltage = led_sample.voltage(LOAD).unwrap();
    let led_current = led_sample.currents[3].unwrap();
    assert!((0.001..0.005).contains(&led_current));
    assert!((led_current - (5.0 - led_voltage) / 1_000.0).abs() < 1e-10);
    assert!(!led_sample.active);
    let peak = verify(&amplifier, 1_250);
    assert!(peak.active);
    assert!(peak.measurement(amplifier_traces[1].target).unwrap() < -14.9);

    println!("Raw release throughput with no worker sleeps or window drawing");
    print_columns();
    for (name, circuit, traces) in [
        ("dc-source", &dc, std::slice::from_ref(&supply_trace)),
        (
            "dc-resistor",
            &resistor,
            std::slice::from_ref(&supply_trace),
        ),
        ("dc-led", &led, std::slice::from_ref(&supply_trace)),
        ("ac-source", &ac, std::slice::from_ref(&supply_trace)),
        ("amp-invert", &amplifier, amplifier_traces.as_slice()),
    ] {
        for (mode, capture, snapshot) in [
            ("solver", false, None),
            ("trace", true, None),
            ("scope", true, Some(false)),
            ("flow", true, Some(true)),
        ] {
            measure(
                &format!("{name}/{mode}"),
                circuit.nodes.len(),
                || {
                    let mut solver = Solver::new(black_box(circuit), circuit.analog.unwrap());
                    assert!(solver.advance());
                    if capture {
                        for channel in traces.iter().cloned() {
                            solver.add_trace(channel);
                        }
                    }
                    solver
                },
                |solver| {
                    for _ in 0..(STEPS / SNAPSHOT_STRIDE) {
                        for _ in 0..SNAPSHOT_STRIDE {
                            assert!(solver.advance());
                        }
                        if let Some(flow) = snapshot {
                            black_box(solver.sample_with_flow(flow));
                        }
                    }
                    black_box(solver.sample_with_flow(false));
                    STEPS
                },
            );
        }
    }

    println!("\nWorker measured steps/s and real-time target");
    for (name, circuit, traces) in [
        ("dc-led", led, std::slice::from_ref(&supply_trace)),
        ("ac-source", ac, std::slice::from_ref(&supply_trace)),
        ("amp-invert", amplifier, amplifier_traces.as_slice()),
    ] {
        let target = if name == "dc-led" {
            0.0
        } else {
            1.0 / circuit.analog.unwrap().step()
        };
        let (notify, frames) = std::sync::mpsc::sync_channel(1);
        let mut runtime = Runtime::spawn(circuit, false, move || {
            let _ = notify.try_send(());
        });
        for channel in traces.iter().cloned() {
            runtime.send(runtime::Command::AddAnalogTrace(channel));
        }
        let read = || loop {
            if let Some(frame) = runtime.sample()
                && runtime.is_current(&frame)
            {
                break frame;
            }
            frames
                .recv_timeout(Duration::from_secs(1))
                .expect("worker should publish");
        };
        let first = read();
        let start = Instant::now();
        std::thread::sleep(Duration::from_millis(1_250));
        let last = read();
        assert!(
            last.analog
                .as_ref()
                .is_some_and(|sample| sample.error.is_none())
        );
        let steps = last.updates - first.updates;
        assert_eq!(steps > 0, name != "dc-led");
        println!(
            "{name:<22} {:>8.0} / {target:.0} steps/s",
            steps as f64 / start.elapsed().as_secs_f64()
        );
    }
}

fn print_columns() {
    println!(
        "{:<22} {:>6} {:>8} {:>11} {:>13}  min, max ns/update",
        "fixture", "nodes", "updates", "startup µs", "ns/update"
    );
}

/// Measures a subcircuit with a stateful feedback loop and a long gate
/// chain inside, in each shipped kernel and under whole-subcircuit
/// execution.
fn subcircuit_execute() {
    let workloads = [
        subcircuit_execute_workload("subcircuit-execute", 64, 1, UPDATES),
        subcircuit_execute_workload("subcircuit-execute-many", 16, 64, 1024),
    ];
    for kernel in [
        Kernel::FullScan,
        Kernel::Dirty,
        Kernel::Planned,
        Kernel::Execute,
    ] {
        println!("\n{kernel:?}");
        print_columns();
        for workload in &workloads {
            workload.measure(kernel);
        }
    }
}

fn main() {
    let mut args = std::env::args().skip_while(|arg| arg != "--circuitjs-fidelity");
    if args.next().is_some() {
        let fixture = args
            .next()
            .expect("--circuitjs-fidelity needs a fixture path");
        circuitjs_fidelity(&fixture);
        return;
    }
    println!("{} · {SAMPLES} samples per fixture", std::env::consts::ARCH);
    if std::env::args().any(|arg| arg == "--mos6502") {
        mos6502_speed();
        return;
    }
    if std::env::args().any(|arg| arg == "--digital-cpu") {
        digital_cpu();
        return;
    }
    if std::env::args().any(|arg| arg == "--crazy-small-cpu") {
        crazy_small_cpu();
        return;
    }
    if std::env::args().any(|arg| arg == "--circuitjs-throughput") {
        circuitjs_throughput();
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-speed") {
        analog_speed();
        return;
    }
    if std::env::args().any(|arg| arg == "--analog") {
        analog_workloads(false);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-diode-reduction") {
        analog_workloads(true);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-varactor") {
        analog_junction_workloads(analog::Part::Varactor, false);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-junction-load-line") {
        analog_junction_workloads(analog::Part::Zener, false);
        analog_junction_workloads(analog::Part::TunnelDiode, false);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-configurable-diode") {
        analog_junction_workloads(analog::Part::ConfigurableDiode, false);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-configurable-diode-isolated-loads") {
        analog_junction_workloads(analog::Part::ConfigurableDiode, true);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-newton-reduction") {
        analog_newton_workloads(false);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-piecewise-newton") {
        analog_piecewise_newton_workloads();
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-semiconductor") {
        analog_newton_workloads(true);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-one-pole") {
        analog_one_pole_workloads(analog::Part::DcRail, 1, None);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-one-pole-ac") {
        analog_one_pole_workloads(analog::Part::AcRail, 1, None);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-one-pole-pulse") {
        analog_one_pole_workloads(analog::Part::PulseVoltage, 1, None);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-parallel-capacitors") {
        analog_one_pole_workloads(analog::Part::DcRail, 20, None);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-fm") {
        analog_one_pole_workloads(analog::Part::Fm, 1, None);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-op-amp") {
        analog_one_pole_workloads(analog::Part::DcRail, 1, Some(9.0));
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-op-amp-dynamic") {
        analog_op_amp_dynamic_workloads();
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-op-amp-current-limit") {
        analog_op_amp_current_limit_workloads();
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-rlc") {
        analog_rlc_workloads(None);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-transformer") {
        analog_transformer_workloads(analog::Part::DcRail, 0.0, false);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-saturating-transformer") {
        analog_transformer_workloads(analog::Part::AcRail, 19_000.0, false);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-triangle-transformer") {
        analog_transformer_workloads(analog::Part::TriangleVoltage, 25_000.0, false);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-fast-triangle-transformer") {
        analog_transformer_workloads(analog::Part::TriangleVoltage, 800_000.0, false);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-transformer-memristor") {
        analog_transformer_workloads(analog::Part::TriangleVoltage, 25_000.0, true);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-crystal") {
        analog_crystal_workloads();
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-line") {
        analog_line_workloads();
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-battery") {
        analog_battery_workloads();
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-protection") {
        analog_protection_workloads(Protection::SparkGap);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-controlled-switch") {
        analog_protection_workloads(Protection::DirectSwitch);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-divider-switch") {
        analog_protection_workloads(Protection::DividerSwitch);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-comparator") {
        analog_protection_workloads(Protection::Comparator);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-schmitt") {
        analog_sampled_buffer_workloads(BufferWorkload::Schmitt);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-delay-buffer") {
        analog_sampled_buffer_workloads(BufferWorkload::Delay);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-buffer-chain") {
        analog_sampled_buffer_workloads(BufferWorkload::Chain);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-tri-state") {
        analog_tri_state_workloads();
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-relay") {
        analog_relay_workloads();
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-memristor") {
        analog_memristor_workloads(MemristorWorkload::OnePole);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-memristor-network") {
        analog_memristor_workloads(MemristorWorkload::Coupled);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-memristor-triangle") {
        analog_memristor_workloads(MemristorWorkload::Triangle);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-rlc-pulse") {
        analog_rlc_workloads(Some(200_000.0));
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-rlc-pulse-off-grid") {
        analog_rlc_workloads(Some(86_000.0));
        return;
    }
    if std::env::args().any(|arg| arg == "--subcircuit-execute") {
        subcircuit_execute();
        return;
    }
    let workloads = [
        inverter_chains("deep-dense", 16, 31, 16),
        inverter_chains("deep-sparse", 16, 31, 1),
        inverter_chains("shallow-dense", 176, 1, 176),
        wide_logic(),
        clocked_counter(),
        shared_rom_bus(),
        clocked_display(),
    ];
    for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
        println!("\n{kernel:?}");
        print_columns();
        for workload in &workloads {
            workload.measure(kernel);
        }
        uart_loopback(kernel);
        mos6502_replay(kernel, false);
        mos6502_replay(kernel, true);
    }
}

/// Measures the 6502 example in the kernel and on the background worker.
/// `CPU_CLOCK_HZ` overrides the worker clock frequencies, `CPU_EDGES` the
/// length of the kernel replay, and `CPU_OBSERVED` records the timing view
/// and the instruction list on the worker.
fn mos6502_speed() {
    cpu_speed("6502-kernel", &Example::Mos6502System.circuit());
}

/// A processor from Digital's examples, `74xx/CrazySmallCPU.dig` unless
/// `CPU_FILE` names another file below `DIGITAL_EXAMPLES`.
fn digital_cpu() {
    let root = std::env::var_os("DIGITAL_EXAMPLES").expect("set DIGITAL_EXAMPLES");
    let file = std::env::var("CPU_FILE").unwrap_or_else(|_| "74xx/CrazySmallCPU.dig".to_owned());
    let circuit = import::load(&std::path::PathBuf::from(root).join(&file)).expect("load CPU_FILE");
    assert_eq!(circuit.unsupported(), 0);
    cpu_speed(&file, &circuit);
}

fn cpu_speed(name: &str, circuit: &Circuit) {
    let edges = std::env::var("CPU_EDGES").map_or(1 << 20, |value| {
        value.parse::<usize>().expect("valid CPU_EDGES")
    });
    let clock = circuit
        .nodes
        .iter()
        .position(|node| node.kind == Kind::Clock)
        .unwrap();
    let frequencies: Vec<u32> = match std::env::var("CPU_CLOCK_HZ") {
        Ok(value) => vec![value.parse().expect("valid CPU_CLOCK_HZ")],
        Err(_) => vec![1_000_000, i32::MAX as u32],
    };
    // The Timing view and the instruction list record every update.
    let observed = std::env::var_os("CPU_OBSERVED").is_some();
    for kernel in [Kernel::Dirty, Kernel::Planned] {
        println!("\n{kernel:?}");
        print_columns();
        measure(
            name,
            circuit.nodes.len(),
            || Simulator::with_kernel(circuit, kernel),
            |sim| {
                for step in 0..edges {
                    sim.set_source(clock, bits((step as u64 + 1) & 1, 1));
                    sim.settle();
                }
                edges
            },
        );
        for &frequency in &frequencies {
            let mut circuit = circuit.clone();
            circuit.nodes[clock].frequency = frequency;
            let mode = if circuit.nodes[clock].clock_unpaced() {
                "maximum speed".to_owned()
            } else {
                format!("{frequency} Hz requested")
            };
            let cpu = circuit
                .nodes
                .iter()
                .position(|node| node.kind == Kind::Mos6502);
            let mut worker = runtime::Runtime::spawn(circuit, false, || {});
            worker.send(runtime::Command::SetKernel(kernel));
            if observed {
                worker.send(runtime::Command::ShowTrace(true));
                worker.send(runtime::Command::TraceCpu(cpu.map(|cpu| (Vec::new(), cpu))));
            }
            let started = Instant::now();
            let initial = loop {
                if let Some(frame) = worker.sample().filter(|frame| worker.is_current(frame)) {
                    break frame;
                }
                assert!(
                    started.elapsed() < Duration::from_secs(5),
                    "worker did not publish a sample"
                );
                std::thread::sleep(Duration::from_millis(1));
            };
            let start = Instant::now();
            let mut previous = Arc::clone(&initial);
            let mut limited = 0;
            let mut snapshots = 0;
            while start.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(runtime::SAMPLE_INTERVAL);
                if let Some(frame) = worker
                    .sample()
                    .filter(|frame| !Arc::ptr_eq(frame, &previous))
                {
                    limited += usize::from(frame.clock_limited);
                    snapshots += 1;
                    previous = frame;
                }
            }
            let hz =
                (previous.updates - initial.updates) as f64 / (2.0 * start.elapsed().as_secs_f64());
            println!("worker: {hz:.0} Hz at {mode}; {limited}/{snapshots} sampled frames flagged");
        }
    }
}

fn crazy_small_cpu() {
    let root = std::env::var_os("DIGITAL_EXAMPLES").expect("set DIGITAL_EXAMPLES");
    let path = std::path::PathBuf::from(root).join("74xx/CrazySmallCPU.dig");
    let mut circuit = import::load(&path).expect("load Crazy Small CPU");
    assert_eq!(circuit.unsupported(), 0);
    let clock = circuit
        .nodes
        .iter()
        .position(|node| node.kind == Kind::Clock)
        .unwrap();
    let terminal = circuit
        .nodes
        .iter()
        .position(|node| node.kind == Kind::ParallelTerminal)
        .unwrap();
    if let Ok(value) = std::env::var("CPU_CLOCK_HZ") {
        circuit.nodes[clock].frequency = value.parse().expect("valid CPU_CLOCK_HZ");
    }
    let mode = if circuit.nodes[clock].clock_unpaced() {
        "maximum speed".to_owned()
    } else {
        format!("{} Hz requested", circuit.nodes[clock].frequency)
    };
    for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
        println!("\n{kernel:?}");
        print_columns();
        measure(
            "Crazy Small CPU",
            circuit.nodes.len(),
            || Simulator::with_kernel(&circuit, kernel),
            |sim| {
                for _ in 0..729 {
                    for level in [1, 0] {
                        sim.set_source(clock, Signal::Bits(level, 1));
                        sim.settle();
                    }
                }
                let screen = &sim.terminal(0, terminal).unwrap().screen;
                let bytes: Vec<_> = screen.cells.iter().map(|cell| cell.byte).collect();
                assert!(bytes.windows(4).any(|bytes| bytes == b"6765"));
                729 * 2
            },
        );
        let mut worker = runtime::Runtime::spawn(circuit.clone(), false, || {});
        worker.send(runtime::Command::SetKernel(kernel));
        let started = Instant::now();
        let initial = loop {
            if let Some(frame) = worker.sample().filter(|frame| worker.is_current(frame)) {
                break frame;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "worker did not publish a sample"
            );
            std::thread::sleep(Duration::from_millis(1));
        };
        let start = Instant::now();
        let mut previous = Arc::clone(&initial);
        let mut limited = 0;
        let mut snapshots = 0;
        let mut saw_fibonacci = false;
        while start.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(runtime::SAMPLE_INTERVAL);
            if let Some(frame) = worker
                .sample()
                .filter(|frame| !Arc::ptr_eq(frame, &previous))
            {
                limited += usize::from(frame.clock_limited);
                snapshots += 1;
                if !saw_fibonacci {
                    let screen = &frame.signals.terminal(0, terminal).unwrap().screen;
                    saw_fibonacci = screen.cells.windows(4).any(|cells| {
                        cells
                            .iter()
                            .map(|cell| cell.byte)
                            .eq(b"6765".iter().copied())
                    });
                }
                previous = frame;
            }
        }
        let hz =
            (previous.updates - initial.updates) as f64 / (2.0 * start.elapsed().as_secs_f64());
        println!(
            "worker: {hz:.0} Hz at {mode}; {limited}/{snapshots} sampled frames flagged; 6765 sampled: {saw_fibonacci}"
        );
    }
}
