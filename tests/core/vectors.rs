//! Runs the shipped `.dig` vector fixtures through the importer and the
//! vector runner on every kernel.
use logic_workbench::circuit::Signal;
use logic_workbench::format::CircuitDocument;
use logic_workbench::import;
use logic_workbench::sim::Kernel;
use logic_workbench::sim::vectors::{self, VectorOutcome};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/vectors")
        .join(name)
}

fn kernels() -> [Kernel; 3] {
    [Kernel::FullScan, Kernel::Dirty, Kernel::Planned]
}

#[test]
fn the_sequential_pass_fixture_passes_on_every_kernel() {
    let circuit = import::load(&fixture("dff-pass.dig")).unwrap();
    assert_eq!(circuit.unsupported(), 0);
    for kernel in kernels() {
        let results = vectors::run_test_cases(&circuit, kernel).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].label, "D flip-flop");
        assert_eq!(
            results[0].outcome,
            VectorOutcome::Passed { steps: 10 },
            "kernel {}",
            kernel.name()
        );
    }
}

#[test]
fn the_sequential_fail_fixture_reports_the_first_failing_step() {
    let circuit = import::load(&fixture("dff-fail.dig")).unwrap();
    assert_eq!(circuit.unsupported(), 0);
    for kernel in kernels() {
        let results = vectors::run_test_cases(&circuit, kernel).unwrap();
        assert_eq!(results.len(), 1);
        let VectorOutcome::Failed(failure) = &results[0].outcome else {
            panic!("expected the fail fixture to fail on {}", kernel.name());
        };
        assert_eq!(failure.step, 3);
        assert_eq!(failure.pin, "Q");
        assert_eq!(failure.expected, Signal::Bits(0, 1));
        assert_eq!(failure.actual, Signal::Bits(1, 1));
    }
}

#[test]
fn a_digital_program_rom_remains_marked_after_saving_as_logicraft() {
    let dir = tempfile::tempdir().unwrap();
    let digital = dir.path().join("program-rom.dig");
    let native = dir.path().join("program-rom.logicraft");
    std::fs::write(
        &digital,
        "<circuit><version>1</version><visualElements><visualElement>\
        <elementName>ROM</elementName><elementAttributes>\
        <entry><string>isProgramMemory</string><boolean>true</boolean></entry>\
        </elementAttributes><pos x=\"20\" y=\"0\"/>\
        </visualElement></visualElements><wires/></circuit>",
    )
    .unwrap();
    let circuit = import::load(&digital).unwrap();
    assert!(circuit.nodes[0].program_memory);
    circuit.save(&native).unwrap();
    assert!(import::load(&native).unwrap().nodes[0].program_memory);
}
