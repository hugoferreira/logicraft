//! Application workloads that can be built unchanged against the public release.
//!
//! Pass `--only a,b,c` after `--` to run only the named fixtures;
//! `benches/pgo.py` uses it to split the suite into training and holdout.
use logic_workbench::format::CircuitDocument as _;
use eframe::egui::{Rect, pos2};
use logic_workbench::circuit::{Circuit, Kind, Node, Point, Signal, Wire};
use logic_workbench::examples::Example;
use logic_workbench::rom::RomImage;
use logic_workbench::scene::Scene;
use logic_workbench::sim::{Kernel, Simulator};
use logic_workbench::{import, subcircuit};
use std::{fmt::Write, hint::black_box, path::Path, time::Instant};

const SAMPLES: usize = 9;

/// Fixture names selected by `--only a,b,c`; unset when the flag is absent.
static ONLY: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

fn wanted(name: &str) -> bool {
    ONLY.get()
        .is_none_or(|only| only.iter().any(|item| item == name))
}

/// Collect the `--only a,b,c` fixture lists from the argument stream,
/// ignoring every other argument.
fn parse_only(args: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut args = args.into_iter();
    let mut only = Vec::new();
    while let Some(arg) = args.next() {
        if arg == "--only" {
            let value = args
                .next()
                .expect("--only needs a comma-separated fixture list");
            only.extend(value.split(',').map(str::to_owned));
        }
    }
    only
}

fn measure(name: &str, nodes: usize, updates: usize, mut action: impl FnMut()) {
    if !wanted(name) {
        return;
    }
    action();
    let mut timings = [0.0; SAMPLES];
    for time in &mut timings {
        let started = Instant::now();
        for _ in 0..updates {
            action();
        }
        *time = started.elapsed().as_secs_f64() * 1e9 / updates as f64;
    }
    timings.sort_by(f64::total_cmp);
    println!(
        "{name:<22} {nodes:>6} {updates:>8} {:>11.1} {:>13.1}  [{:.1}, {:.1}]",
        0.0,
        timings[SAMPLES / 2],
        timings[0],
        timings[SAMPLES - 1],
    );
}

fn schematic() -> Circuit {
    let mut circuit = Circuit::default();
    for row in 0..16 {
        for column in 0..16 {
            let start = Point(column * 480, row * 200);
            circuit.nodes.extend([
                Node::new(Kind::Input, start, "Input"),
                Node::new(Kind::Not, start + Point(120, 0), "Inverter"),
                Node::new(Kind::Output, start + Point(280, 0), "Output"),
            ]);
            circuit.wires.extend([
                Wire(start, start + Point(120, 0)),
                Wire(start + Point(200, 0), start + Point(280, 0)),
            ]);
        }
    }
    circuit
}

fn measure_circuitjs_import() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("ladder.txt");
    let mut export = String::from("$ 1 5e-6 10 50 5.0\n");
    for section in 0..512 {
        let x = section * 96;
        writeln!(export, "r {x} 0 {} 0 0 1000", x + 64).unwrap();
        writeln!(export, "w {} 0 {} 0 0", x + 64, x + 96).unwrap();
    }
    std::fs::write(&path, export).unwrap();
    let imported = import::open(&path).unwrap();
    assert_eq!(imported.circuit.nodes.len(), 512);
    assert_eq!(imported.circuit.wires.len(), 512);
    assert!(imported.report.is_empty());
    measure("circuitjs-import", imported.circuit.nodes.len(), 96, || {
        black_box(import::open(black_box(&path)).unwrap());
    });
}

fn measure_canvas_junctions(mut circuit: Circuit) {
    for [first, second] in circuit.wires.as_chunks_mut::<2>().0 {
        // Use a wire-only join so revisions agree on which branches meet.
        let contact = first.1 + Point(0, 40);
        first.1 = contact;
        second.0 = contact;
    }
    let scene = Scene::new(&circuit);
    assert_eq!(scene.junctions.len(), 256);
    assert!(scene.junctions.iter().all(|&(_, count)| count == 2));
    measure("canvas-junction-scene", circuit.nodes.len(), 192, || {
        black_box(Scene::new(black_box(&circuit)));
    });
}

fn measure_nested_edit() {
    let dir = tempfile::tempdir().unwrap();
    let child_path = dir.path().join("Register.logicraft");
    Example::Register.circuit().save(&child_path).unwrap();
    let module = import::module(&child_path).unwrap();
    let mut circuit = Circuit::default();
    for row in 0..8 {
        for column in 0..16 {
            let instance = subcircuit::component(module.clone(), Point(column * 400, row * 300));
            for pin in instance.pins().into_iter().filter(|pin| !pin.output) {
                let mut input = Node::new(
                    Kind::Input,
                    instance.transform(pin.offset),
                    instance.pin_name(&pin),
                );
                input.bits = pin.bits.unwrap();
                circuit.nodes.push(input);
            }
            circuit.nodes.push(instance);
        }
    }
    let mut original = Simulator::with_kernel(&circuit, Kernel::Dirty);
    for (index, base) in (0..circuit.nodes.len()).step_by(4).enumerate() {
        original.set_source(base, Signal::Bits((index % 16) as u64, 4));
        original.set_source(base + 1, Signal::Bits(0, 1));
        original.set_source(base + 2, Signal::Bits(1, 1));
    }
    original.settle();
    for base in (0..circuit.nodes.len()).step_by(4) {
        original.set_source(base + 1, Signal::Bits(1, 1));
    }
    original.settle();
    let mut edited = circuit.clone();
    edited
        .nodes
        .insert(0, Node::new(Kind::Note, Point(0, -160), "An annotation"));
    measure("nested-edit-rebuild", edited.nodes.len(), 96, || {
        let rebuilt = original.after_edit(black_box(&circuit), black_box(&edited));
        for index in [1, 126] {
            let node = index * 4 + 4;
            assert_eq!(
                rebuilt.read_node(node, &edited.nodes[node]),
                Signal::Bits((index % 16) as u64, 4)
            );
        }
        black_box(rebuilt);
    });
}

fn main() {
    println!("{} · {SAMPLES} samples per fixture", std::env::consts::ARCH);
    let only = parse_only(std::env::args().skip(1));
    if !only.is_empty() {
        let _ = ONLY.set(only);
    }
    let circuit = schematic();
    let nodes = circuit.nodes.len();
    let native = circuit.to_json();
    assert_eq!(Circuit::from_json(&native).unwrap(), circuit);
    measure("native-decode", nodes, 192, || {
        black_box(Circuit::from_json(black_box(&native)).unwrap());
    });
    measure("native-encode", nodes, 192, || {
        black_box(black_box(&circuit).to_json());
    });
    let legacy =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/legacy/voltdivide.logicraft");
    let imported = logic_workbench::import::open(&legacy).unwrap();
    assert!(imported.circuit.analog.is_some());
    measure("legacy-import", imported.circuit.nodes.len(), 512, || {
        black_box(logic_workbench::import::open(black_box(&legacy)).unwrap());
    });
    measure("canvas-scene", nodes, 192, || {
        black_box(Scene::new(black_box(&circuit)));
    });
    let scene = Scene::new(&circuit);
    let visible = Rect::from_min_max(pos2(480.0, 200.0), pos2(900.0, 400.0));
    assert!(scene.drawn_parts(visible, 1.0).count() < nodes);
    measure("canvas-candidates", nodes, 8192, || {
        black_box(scene.drawn_parts(black_box(visible), 1.0).count());
    });

    let mut wired = circuit.clone();
    for ([source, inverter, sink], [incoming, outgoing]) in wired
        .nodes
        .as_chunks::<3>()
        .0
        .iter()
        .zip(wired.wires.as_chunks_mut::<2>().0)
    {
        let source = source.positioned_pins().next().unwrap().1;
        let mut inverter = inverter.positioned_pins().map(|(_, position)| position);
        let sink = sink.positioned_pins().next().unwrap().1;
        *incoming = Wire(source, inverter.next().unwrap());
        *outgoing = Wire(inverter.next().unwrap(), sink);
    }
    let mut edited = wired.clone();
    edited
        .nodes
        .push(Node::new(Kind::Note, Point(0, -160), "An annotation"));
    let mut original = Simulator::with_kernel(&wired, Kernel::Dirty);
    original.set_source(0, Signal::Bits(1, 1));
    original.settle();
    assert_eq!(original.read_node(2, &wired.nodes[2]), Signal::Bits(0, 1));
    measure("edit-rebuild", edited.nodes.len(), 96, || {
        let rebuilt = original.after_edit(black_box(&wired), black_box(&edited));
        assert_eq!(rebuilt.read_node(2, &edited.nodes[2]), Signal::Bits(0, 1));
        black_box(rebuilt);
    });
    measure_nested_edit();

    let mut ram = Circuit::default();
    let mut node = Node::new(Kind::Sram, Point(0, 0), "");
    node.address_bits = 16;
    node.bits = 8;
    ram.nodes.push(node);
    let mut sim = Simulator::new(&ram);
    let image = |phase: usize| {
        RomImage::from_bytes(
            &(0..16_384)
                .map(|index| ((index / 7 + phase) % 251) as u8)
                .collect::<Vec<_>>(),
        )
        .unwrap()
    };
    let images = [image(0), image(1)];
    let mut turn = 0;
    measure("ram-patch-16k", 1, 192, || {
        let image = &images[turn];
        sim.patch_ram(0, 0, 123, black_box(image));
        let bank = sim.register_words(0, 0).unwrap();
        assert_eq!(bank.get(123), Signal::Bits(turn as u64, 8));
        assert_eq!(bank.get(123 + 16_383), Signal::Bits(image.word(16_383), 8));
        turn ^= 1;
    });
    measure_circuitjs_import();
    measure_canvas_junctions(circuit);
}
