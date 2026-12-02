//! Runs imported Digital test-case vectors (`testData`) on a digital kernel.
//!
//! A test case names its pins, then emits rows directly or through counted
//! loops. Each row drives the inputs, settles the circuit and checks its
//! outputs. A run reports the first step that disagrees.

use super::{Kernel, Simulator};
use crate::circuit::{Circuit, Kind, Signal, mask};
use crate::rom::RomImage;
use program::{Initializer, Target, Value, VectorTable, parse_table};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[path = "vectors/program.rs"]
mod program;

/// The first step where a run disagrees with its vectors. Steps count from 1,
/// the first data row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VectorFailure {
    pub step: usize,
    pub pin: String,
    pub expected: Signal,
    pub actual: Signal,
}

/// The outcome of one test case on one kernel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VectorOutcome {
    Passed { steps: usize },
    Failed(VectorFailure),
}

/// One test case's result on one kernel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseResult {
    pub label: String,
    pub outcome: VectorOutcome,
}

/// A resolved table column: a pin to drive, or a pin to check after settling.
enum Column {
    Drive {
        name: String,
        index: usize,
        bits: u8,
    },
    Check {
        name: String,
        index: Option<usize>,
        bits: u8,
    },
}

#[derive(Default)]
struct PinMatches {
    input: Option<usize>,
    output: Option<usize>,
    multiple_inputs: bool,
    multiple_outputs: bool,
}

impl PinMatches {
    fn add(&mut self, index: usize, input: bool) {
        let (first, multiple) = if input {
            (&mut self.input, &mut self.multiple_inputs)
        } else {
            (&mut self.output, &mut self.multiple_outputs)
        };
        *multiple |= first.is_some();
        first.get_or_insert(index);
    }

    fn column(&self, name: &str) -> Result<(usize, bool), String> {
        match (self.input, self.output) {
            (Some(_), Some(_)) => Err(format!("pin '{name}' is both an input and an output")),
            (Some(_), None) if self.multiple_inputs => {
                Err(format!("pin '{name}' matches more than one input"))
            }
            (None, Some(_)) if self.multiple_outputs => {
                Err(format!("pin '{name}' matches more than one output"))
            }
            (Some(index), None) => Ok((index, true)),
            (None, Some(index)) => Ok((index, false)),
            (None, None) => Err(format!("pin '{name}' is not an input or output")),
        }
    }
}

struct PinIndex<'a> {
    by_label: HashMap<&'a str, PinMatches>,
    by_number: HashMap<u16, PinMatches>,
}

impl<'a> PinIndex<'a> {
    // O(N + B) expected time for N circuit nodes and B bytes of pin labels;
    // O(P) space for P distinct labels and pin numbers, borrowing the labels.
    fn new(circuit: &'a Circuit, first_columns: usize) -> Self {
        let mut pins = Self {
            by_label: HashMap::with_capacity(first_columns.min(circuit.nodes.len())),
            by_number: HashMap::new(),
        };
        for (index, node) in circuit.nodes.iter().enumerate() {
            let input = node.kind.live_source();
            if !(input || node.kind.sink()) {
                continue;
            }
            if !node.label.is_empty() {
                pins.by_label
                    .entry(&node.label)
                    .or_default()
                    .add(index, input);
            }
            if let Some(number) = node.pin_number {
                pins.by_number.entry(number).or_default().add(index, input);
            }
        }
        pins
    }

    fn for_column(&self, name: &str) -> Option<&PinMatches> {
        let number = name
            .strip_prefix('/')
            .and_then(|pin| pin.parse::<u16>().ok());
        match number {
            Some(number) => self.by_number.get(&number),
            None => self.by_label.get(name),
        }
    }
}

// With the pin index built, resolving C columns and B bytes of names
// takes expected O(C + B) time and O(C + B) space for the resolved columns.
fn resolve_columns(
    circuit: &Circuit,
    pins: &PinIndex<'_>,
    table: &VectorTable<'_>,
) -> Result<Vec<Column>, String> {
    let mut resolved = Vec::with_capacity(table.columns.len());
    let mut used = HashSet::with_capacity(table.columns.len());
    for &name in &table.columns {
        let matches = pins.for_column(name);
        if table.declares(name) {
            if matches.is_some() {
                return Err(format!("declared output '{name}' also names a circuit pin"));
            }
            resolved.push(Column::Check {
                name: name.into(),
                index: None,
                bits: 64,
            });
            continue;
        }
        let (index, drive) = matches
            .ok_or_else(|| format!("pin '{name}' is not an input or output"))?
            .column(name)?;
        let node = &circuit.nodes[index];
        if !used.insert(index) {
            return Err(format!(
                "pin '{name}' references a component already listed in the header"
            ));
        }
        resolved.push(if drive {
            Column::Drive {
                name: name.to_owned(),
                index,
                bits: node.bits,
            }
        } else {
            Column::Check {
                name: name.to_owned(),
                index: Some(index),
                bits: node.bits,
            }
        });
    }
    if !resolved
        .iter()
        .any(|column| matches!(column, Column::Check { .. }))
    {
        return Err("the test data must check at least one output".to_owned());
    }
    Ok(resolved)
}

fn run_case(
    circuit: &Circuit,
    pins: &PinIndex<'_>,
    kernel: Kernel,
    table: &VectorTable<'_>,
) -> Result<VectorOutcome, String> {
    let columns = resolve_columns(circuit, pins, table)?;
    let sim = if table.initializers.is_empty() {
        Simulator::with_kernel(circuit, kernel)
    } else {
        initialize(circuit, kernel, &table.initializers)?
    };
    if sim.hierarchy_truncated {
        return Err("this circuit has too many nested parts to run".to_string());
    }
    let mut runner = RowRunner {
        simulator: sim,
        circuit,
        columns,
        pins,
        drives: Vec::new(),
        clocks: Vec::new(),
        wildcards: Vec::new(),
        checks: Vec::new(),
        compared: false,
    };
    let outcome = table.run(&mut runner)?;
    if !runner.compared {
        return Err("the test data must check at least one output".into());
    }
    Ok(outcome)
}

fn initialize(
    circuit: &Circuit,
    kernel: Kernel,
    initializers: &[Initializer<'_>],
) -> Result<Simulator, String> {
    // Apply test-specific state before reset propagation or scheduler compilation.
    let mut sim = Simulator::unsettled(circuit, Kernel::FullScan);
    if sim.hierarchy_truncated {
        return Err("this circuit has too many nested parts to run".into());
    }
    for initializer in initializers {
        match initializer {
            Initializer::Signal(name, value) => {
                let index = initialization_target(&sim, &format!("signal '{name}'"), |node| {
                    node.label == *name
                        && (node.kind.live_source() || initializes_storage(node.kind))
                })?;
                let node = &sim.nodes[index].node;
                let signal = Signal::Bits(value & mask(node.bits), node.bits);
                if node.kind.live_source() {
                    sim.set_source(index, signal);
                } else {
                    sim.memory[index] = signal;
                }
            }
            Initializer::Memory(name, address, value) => {
                let index = initialization_target(&sim, &format!("memory '{name}'"), |node| {
                    node.label == *name && node.kind.writable_memory()
                })?;
                let entry = &sim.nodes[index];
                if *address >= 1u32 << entry.node.address_bits {
                    return Err(format!("address {address} is outside memory '{name}'"));
                }
                let (scope, node) = entry.scoped_index();
                let image = RomImage::from_words([value & mask(entry.node.bits)])?;
                sim.patch_ram(scope, node, *address, &image);
            }
            Initializer::Program(words) => {
                let index = initialization_target(&sim, "program ROM", |node| {
                    node.kind.read_only_memory() && node.program_memory
                })?;
                let node = &mut sim.nodes[index].node;
                let image = RomImage::from_words(words.iter().map(|word| word & mask(node.bits)))?;
                if !image.fits(0, 1u32 << node.address_bits, mask(node.bits)) {
                    return Err("program data does not fit the program ROM".into());
                }
                node.rom = Some(Arc::new(image));
            }
        }
    }
    sim.set_kernel(kernel);
    sim.settle();
    if sim.release_startup_resets() {
        sim.settle();
    }
    Ok(sim)
}

fn initializes_storage(kind: Kind) -> bool {
    kind.initial_storage_value()
        || matches!(kind, Kind::Register | Kind::Counter | Kind::CounterPreset)
}

fn initialization_target(
    simulator: &Simulator,
    description: &str,
    matches: impl Fn(&crate::circuit::Node) -> bool,
) -> Result<usize, String> {
    let mut nodes = simulator
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, entry)| matches(&entry.node));
    let Some((index, _)) = nodes.next() else {
        return Err(format!("no {description} to initialize"));
    };
    if nodes.next().is_some() {
        return Err(format!("more than one {description} to initialize"));
    }
    Ok(index)
}

struct RowRunner<'a> {
    simulator: Simulator,
    circuit: &'a Circuit,
    columns: Vec<Column>,
    pins: &'a PinIndex<'a>,
    drives: Vec<(usize, Signal)>,
    clocks: Vec<usize>,
    wildcards: Vec<(usize, u8)>,
    checks: Vec<(usize, Option<usize>, Signal)>,
    compared: bool,
}

impl Target for &mut RowRunner<'_> {
    fn read_output(&self, name: &str) -> Result<i64, String> {
        let matches = self.pins.by_label.get(name);
        match matches {
            Some(PinMatches {
                multiple_outputs: true,
                ..
            }) => Err(format!("more than one test output is named '{name}'")),
            Some(PinMatches {
                output: Some(index),
                ..
            }) => {
                match self
                    .simulator
                    .read_node(*index, &self.circuit.nodes[*index])
                {
                    Signal::Bits(value, _) => Ok(value as i64),
                    _ => Err(format!("test output '{name}' has no fully driven value")),
                }
            }
            _ => Err(format!("unknown variable or test output '{name}'")),
        }
    }

    // For C columns, X wildcard inputs and a settle cost of S, a row takes
    // O(C + X log(X) + 2^X * (C + S)) time and O(C) reusable row storage.
    // The simulator has its own circuit-dependent state and scratch space.
    fn drive_row(
        &mut self,
        step: usize,
        row: &[Value],
        mut declared: impl FnMut(&Self, &str) -> Result<i64, String>,
    ) -> Result<Option<VectorFailure>, String> {
        self.drives.clear();
        self.clocks.clear();
        self.wildcards.clear();
        self.checks.clear();
        for (column_index, (column, &value)) in self.columns.iter().zip(row).enumerate() {
            match (column, value) {
                (Column::Drive { index, bits: 1, .. }, Value::Clock) => self.clocks.push(*index),
                (Column::Drive { index, bits, .. }, Value::Any) => {
                    self.wildcards.push((*index, *bits));
                }
                (Column::Check { .. }, Value::Any) => {}
                (Column::Drive { name, index, bits }, value) => {
                    let signal = row_signal(value, step, name, *bits)?;
                    self.drives.push((*index, signal));
                }
                (Column::Check { name, index, bits }, value) => {
                    let expected = row_signal(value, step, name, *bits)?;
                    self.checks.push((column_index, *index, expected));
                }
            }
        }
        self.compared |= !self.checks.is_empty();
        // Digital tries every combination in input order while retaining state.
        self.wildcards.sort_unstable_by_key(|entry| entry.0);
        let combinations = 1usize
            .checked_shl(self.wildcards.len() as u32)
            .ok_or_else(|| format!("step {step}: too many wildcard inputs"))?;
        for combination in 0..combinations {
            for &(index, signal) in &self.drives {
                self.simulator.set_source(index, signal);
            }
            for (bit, &(index, width)) in self.wildcards.iter().enumerate() {
                let value = (combination >> bit) & 1;
                self.simulator
                    .set_source(index, Signal::Bits(value as u64, width));
            }
            if !self.clocks.is_empty() {
                self.simulator.settle();
                for &index in &self.clocks {
                    self.simulator.set_source(index, Signal::Bits(1, 1));
                }
                self.simulator.settle();
                for &index in &self.clocks {
                    self.simulator.set_source(index, Signal::Bits(0, 1));
                }
            }
            self.simulator.settle();
            for &(column_index, index, expected) in &self.checks {
                let Column::Check { name, .. } = &self.columns[column_index] else {
                    unreachable!();
                };
                let actual = if let Some(index) = index {
                    self.simulator.read_node(index, &self.circuit.nodes[index])
                } else {
                    let value = declared(self, name)
                        .map_err(|error| format!("step {step}, output '{name}': {error}"))?;
                    Signal::Bits(value as u64, 64)
                };
                if actual != expected {
                    return Ok(Some(VectorFailure {
                        step,
                        pin: name.clone(),
                        expected,
                        actual,
                    }));
                }
            }
        }
        Ok(None)
    }
}

fn row_signal(value: Value, step: usize, name: &str, bits: u8) -> Result<Signal, String> {
    match value {
        // Digital masks both driven and expected numbers to the pin's width.
        Value::Number(value) => Ok(Signal::Bits(value & mask(bits), bits)),
        Value::HighImpedance => Ok(Signal::Z),
        Value::Clock => Err(format!(
            "step {step}: C requires a one-bit input, but '{name}' is not one"
        )),
        Value::Any => unreachable!(),
    }
}

/// Runs every test case in `circuit` on `kernel`, in document order. The
/// requested kernel names the run; where no combinational plan builds, the
/// Planned kernel falls back to dirty scheduling, as the desktop does.
pub fn run_test_cases(circuit: &Circuit, kernel: Kernel) -> Result<Vec<CaseResult>, String> {
    if circuit.analog.is_some() {
        return Err("test vectors need a digital circuit".to_string());
    }
    if circuit.unsupported() > 0 {
        return Err("the circuit has unsupported parts".to_string());
    }
    let cases: Vec<(&str, &str)> = circuit
        .nodes
        .iter()
        .filter(|node| node.kind == Kind::Test)
        .filter_map(|node| {
            node.test_data
                .as_deref()
                .map(|data| (node.label.as_str(), data))
        })
        .collect();
    if cases.is_empty() {
        return Err("the circuit has no test vectors".to_string());
    }
    let mut pins = None;
    let mut results = Vec::with_capacity(cases.len());
    for (index, (name, data)) in cases.iter().enumerate() {
        let label = if name.is_empty() {
            format!("test case {}", index + 1)
        } else {
            name.to_string()
        };
        let table = parse_table(data).map_err(|error| format!("{label}: {error}"))?;
        let pins = pins.get_or_insert_with(|| PinIndex::new(circuit, table.columns.len()));
        let outcome = run_case(circuit, pins, kernel, &table)
            .map_err(|error| format!("{label}: {error}"))?;
        results.push(CaseResult { label, outcome });
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::{Node, Point, Wire};

    fn bit(value: u64) -> Signal {
        Signal::Bits(value, 1)
    }

    /// A D flip-flop with data and clock inputs and a Q output, plus a test
    /// case driving it. The table is the same sequential shape as the
    /// `dff-pass` fixture: rows toggle the clock and check Q after each row.
    fn dff_circuit(table: &str) -> Circuit {
        let data = Node::new(Kind::Input, Point(-60, 0), "D");
        let clock = Node::new(Kind::Clock, Point(-60, 20), "C");
        let ff = Node::new(Kind::Dff, Point(0, 0), "FF");
        let out = Node::new(Kind::Output, Point(120, 0), "Q");
        let mut test = Node::new(Kind::Test, Point(-60, 60), "D flip-flop");
        test.test_data = Some(table.into());
        Circuit {
            nodes: vec![data, clock, ff, out, test],
            wires: vec![
                Wire(Point(-60, 0), Point(0, 0)),
                Wire(Point(-60, 20), Point(0, 20)),
                Wire(Point(60, 0), Point(120, 0)),
            ],
            ..Circuit::default()
        }
    }

    const PASS_TABLE: &str =
        "D C Q\n0 0 0\n1 0 0\n1 1 1\n0 1 1\n0 0 1\n1 0 1\n1 1 1\n0 1 1\n0 0 1\n0 1 0";

    fn kernels() -> [Kernel; 3] {
        [Kernel::FullScan, Kernel::Dirty, Kernel::Planned]
    }

    #[test]
    fn parse_table_reads_the_header_and_rows() {
        let table =
            parse_table("# truth table\nA B Y # pins\n0 0 0\n# second step\n1 0 1\n").unwrap();
        assert_eq!(table.columns, ["A", "B", "Y"]);
        assert_eq!(emitted_rows(&table), [[0, 0, 0], [1, 0, 1]]);
    }

    #[test]
    fn parse_table_accepts_hex_and_binary_values() {
        let table = parse_table("A Y\n0x2 0b10\n").unwrap();
        assert_eq!(emitted_rows(&table), [[2, 2]]);
    }

    fn emitted_rows(table: &VectorTable<'_>) -> Vec<Vec<u64>> {
        let mut rows = Vec::new();
        table
            .run(|_: usize, row: &[Value]| {
                rows.push(
                    row.iter()
                        .map(|value| match value {
                            Value::Number(n) => *n,
                            _ => panic!("expected a number, got {value:?}"),
                        })
                        .collect(),
                );
                Ok(None)
            })
            .unwrap();
        rows
    }

    #[test]
    fn nested_loops_preserve_bindings_and_expand_bits_most_significant_first() {
        let table = parse_table("A B S1 S0\nloop(i, 2)\nloop(j, 2)\n(i) (j) bits(2, i + j)\nend loop\nrepeat(2) (i) (n) bits(2, i * 2 + n)\nend loop\n").unwrap();
        assert_eq!(
            emitted_rows(&table),
            [
                [0, 0, 0, 0],
                [0, 1, 0, 1],
                [0, 0, 0, 0],
                [0, 1, 0, 1],
                [1, 0, 0, 1],
                [1, 1, 1, 0],
                [1, 0, 1, 0],
                [1, 1, 1, 1],
            ]
        );
    }

    #[test]
    fn expanded_rows_preserve_simulator_state_and_index_the_first_failure() {
        let table = "D C Q\nloop(i, 2)\n(i) 0 0\n(i) 1 (i)\nend loop\n";
        for kernel in kernels() {
            let results = run_test_cases(&dff_circuit(table), kernel).unwrap();
            assert_eq!(results[0].outcome, VectorOutcome::Passed { steps: 4 });
            let fail = table.replace("(i) 1 (i)", "(i) 1 0");
            let results = run_test_cases(&dff_circuit(&fail), kernel).unwrap();
            assert_eq!(
                results[0].outcome,
                VectorOutcome::Failed(VectorFailure {
                    step: 4,
                    pin: "Q".into(),
                    expected: bit(0),
                    actual: bit(1),
                })
            );
        }
    }

    #[test]
    fn initialized_signal_is_available_before_first_clock_and_resets_between_cases() {
        let mut circuit = dff_circuit("D C Q\ninit FF = 1;\n0 0 1\n");
        let mut baseline = circuit.nodes.last().unwrap().clone();
        baseline.label = "Fresh flip-flop".into();
        baseline.test_data = Some("D C Q\n0 0 0\n".into());
        circuit.nodes.push(baseline);
        for kernel in kernels() {
            let cases = run_test_cases(&circuit, kernel).unwrap();
            assert_eq!(cases.len(), 2);
            assert!(
                cases
                    .iter()
                    .all(|case| case.outcome == VectorOutcome::Passed { steps: 1 }),
                "{cases:?}"
            );
        }
    }

    #[test]
    fn program_and_ram_initializers_are_visible_only_in_their_own_case() {
        let mut ram = Node::new(Kind::Sram, Point(0, 0), "Storage");
        ram.bits = 8;
        ram.address_bits = 2;
        let ram_out = ram.positioned_pins().last().unwrap().1;
        let mut rom = Node::new(Kind::Rom, Point(400, 0), "Program");
        rom.bits = 8;
        rom.address_bits = 2;
        rom.program_memory = true;
        rom.rom = Some(Arc::new(RomImage::from_words([10, 20]).unwrap()));
        let rom_out = rom.positioned_pins().last().unwrap().1;
        let mut address = Node::new(Kind::Input, Point(-100, 0), "A");
        address.bits = 2;
        let mut memory_result = Node::new(Kind::Output, Point(200, 20), "R");
        memory_result.bits = 8;
        memory_result.pin_number = Some(7);
        let mut program_result = Node::new(Kind::Output, Point(600, 20), "P");
        program_result.bits = 8;
        let mut low = Node::new(Kind::Constant, Point(-100, 40), "");
        low.initial = 0;
        let high = Node::new(Kind::Constant, Point(-100, 80), "");
        let mut test = Node::new(Kind::Test, Point(0, 140), "Initialized");
        test.test_data = Some(
            "A /7 P\nmemory Storage(1) = 0x5a;\nprogram(0x12, 0x34)\n0 0 0x12\n1 0x5a 0x34\n"
                .into(),
        );
        let mut baseline = test.clone();
        baseline.label = "Fresh memory".into();
        baseline.test_data = Some("A R P\n0 0 10\n1 0 20\n".into());
        let circuit = Circuit {
            nodes: vec![
                ram,
                rom,
                address,
                memory_result,
                program_result,
                low,
                high,
                test,
                baseline,
            ],
            wires: vec![
                Wire(Point(-100, 0), Point(0, 0)),
                Wire(Point(0, 0), Point(400, 0)),
                Wire(Point(-100, 40), Point(0, 40)),
                Wire(Point(0, 40), Point(0, 60)),
                Wire(Point(-100, 80), Point(0, 80)),
                Wire(Point(-100, 80), Point(400, 40)),
                Wire(ram_out, Point(200, 20)),
                Wire(rom_out, Point(600, 20)),
            ],
            ..Circuit::default()
        };
        for kernel in kernels() {
            let cases = run_test_cases(&circuit, kernel).unwrap();
            assert_eq!(cases.len(), 2);
            assert!(
                cases
                    .iter()
                    .all(|case| case.outcome == VectorOutcome::Passed { steps: 2 }),
                "{cases:?}"
            );
        }
    }

    #[test]
    fn random_reset_repeats_the_sequence_and_numeric_forms_preserve_bits() {
        let table = parse_table("A B C D E F\nlet a = random(256);\nlet b = random(256);\nresetRandom;\n(a) (b) (random(256)) (random(256)) 010 1.5:2\n0 0 0 0 1.0 1.0d\n").unwrap();
        let rows = emitted_rows(&table);
        assert_eq!(rows[0], [56, 190, 56, 190, 8, 6]);
        assert_eq!(
            rows[1][4..],
            [u64::from(1.0f32.to_bits()), 1.0f64.to_bits()]
        );
    }

    #[test]
    fn builtin_calls_require_their_arguments_and_evaluate_only_the_selected_branch() {
        let table = parse_table(
            "A B C\n(ite(1, signExt(4, 8), 1 / 0)) (ite(0, missing, 7)) (signExt(4, 7))\n",
        )
        .unwrap();
        assert_eq!(emitted_rows(&table), [vec![(-8_i64) as u64, 7, 7]]);

        for expression in ["ite(1, 2)", "signExt(4, 8, 12)", "random()"] {
            assert!(
                parse_table(&format!("A\n({expression})\n")).is_err(),
                "{expression}"
            );
        }
    }

    #[test]
    fn a_clock_cell_finishes_low_and_can_capture_on_each_row() {
        let table = "D C Q\n0 1 0\n1 C 0\n1 C 1\n0 C X\n0 0 0\n";
        for kernel in kernels() {
            let results = run_test_cases(&dff_circuit(table), kernel).unwrap();
            assert_eq!(results[0].outcome, VectorOutcome::Passed { steps: 5 });
        }
    }

    #[test]
    fn input_wildcards_try_both_values_and_high_impedance_is_compared() {
        let input = Node::new(Kind::Input, Point(0, 0), "A");
        let output = Node::new(Kind::Output, Point(100, 0), "Y");
        let mut test = Node::new(Kind::Test, Point(0, 60), "Wire");
        test.test_data = Some("A Y\nZ Z\nX 0\n".into());
        let mut circuit = Circuit {
            nodes: vec![input, output, test],
            wires: vec![Wire(Point(0, 0), Point(100, 0))],
            ..Circuit::default()
        };
        for kernel in kernels() {
            let results = run_test_cases(&circuit, kernel).unwrap();
            assert_eq!(
                results[0].outcome,
                VectorOutcome::Failed(VectorFailure {
                    step: 2,
                    pin: "Y".into(),
                    expected: bit(0),
                    actual: bit(1),
                })
            );
        }
        circuit.nodes[2].test_data = Some("A Y\nX X\n".into());
        assert_eq!(
            run_test_cases(&circuit, Kernel::FullScan).unwrap_err(),
            "Wire: the test data must check at least one output"
        );
    }

    #[test]
    fn invalid_loops_and_expression_arithmetic_report_errors() {
        for (text, expected) in [
            ("A Y\nloop(i, 1)\n(i) 0\n", "expected 'end loop'"),
            (
                "A Y\nloop(i, 16777217)\n(i) 0\nend loop",
                "loop count exceeds",
            ),
            ("A Y\n0 bits(0, 1)", "bits() width"),
        ] {
            let error = parse_table(text).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
        let table = parse_table("A Y\n0 (1 / 0)").unwrap();
        assert_eq!(
            table.run(|_: usize, _: &[Value]| Ok(None)).unwrap_err(),
            "step 1: division by zero"
        );
    }

    #[test]
    fn parse_table_rejects_a_row_with_the_wrong_field_count() {
        let error = parse_table("A B Y\n0 0\n").unwrap_err();
        assert_eq!(error, "step 1: expected 3 values, found 2");
    }

    #[test]
    fn parse_table_rejects_an_unparsable_value_with_its_step_and_pin() {
        let error = parse_table("A Y\n0 xx\n").unwrap_err();
        assert_eq!(error, "step 1: 'xx' is not a number for pin 'Y'");
    }

    #[test]
    fn parse_table_rejects_a_duplicate_column() {
        let error = parse_table("A A\n0 0\n").unwrap_err();
        assert_eq!(error, "column 'A' appears twice");
    }

    #[test]
    fn parse_table_rejects_an_empty_table_and_a_header_without_rows() {
        assert_eq!(parse_table("").unwrap_err(), "the test data is empty");
        assert_eq!(
            parse_table("A Y\n").unwrap_err(),
            "the test data has no rows"
        );
    }

    #[test]
    fn sequential_vectors_pass_on_every_kernel() {
        let circuit = dff_circuit(PASS_TABLE);
        for kernel in kernels() {
            assert_eq!(
                run_test_cases(&circuit, kernel).unwrap(),
                [CaseResult {
                    label: "D flip-flop".to_string(),
                    outcome: VectorOutcome::Passed { steps: 10 },
                }],
                "kernel {}",
                kernel.name()
            );
        }
    }

    #[test]
    fn a_wrong_expected_value_reports_the_first_failing_step_pin_and_values() {
        let table = PASS_TABLE.replace("1 1 1\n0 1 1", "1 1 0\n0 1 1");
        let circuit = dff_circuit(&table);
        for kernel in kernels() {
            assert_eq!(
                run_test_cases(&circuit, kernel).unwrap(),
                [CaseResult {
                    label: "D flip-flop".to_string(),
                    outcome: VectorOutcome::Failed(VectorFailure {
                        step: 3,
                        pin: "Q".to_string(),
                        expected: bit(0),
                        actual: bit(1),
                    }),
                }],
                "kernel {}",
                kernel.name()
            );
        }
    }

    #[test]
    fn a_multibit_bus_runs_and_reports_hex_values() {
        let mut input = Node::new(Kind::Input, Point(-60, 0), "A");
        input.bits = 2;
        let mut out = Node::new(Kind::Output, Point(60, 0), "Y");
        out.bits = 2;
        let mut test = Node::new(Kind::Test, Point(-60, 60), "Bus");
        test.test_data = Some("A Y\n0 0\n1 1\n2 3\n".into());
        let circuit = Circuit {
            nodes: vec![input, out, test],
            wires: vec![Wire(Point(-60, 0), Point(60, 0))],
            ..Circuit::default()
        };
        assert_eq!(
            run_test_cases(&circuit, Kernel::FullScan).unwrap(),
            [CaseResult {
                label: "Bus".to_string(),
                outcome: VectorOutcome::Failed(VectorFailure {
                    step: 3,
                    pin: "Y".to_string(),
                    expected: Signal::Bits(3, 2),
                    actual: Signal::Bits(2, 2),
                }),
            }]
        );
    }

    #[test]
    fn an_unknown_pin_is_an_error() {
        let circuit = dff_circuit("D C Z\n0 0 0\n");
        let error = run_test_cases(&circuit, Kernel::FullScan).unwrap_err();
        assert_eq!(error, "D flip-flop: pin 'Z' is not an input or output");
    }

    #[test]
    fn numeric_drives_and_expected_values_are_masked_to_the_pin_width() {
        let circuit = dff_circuit("D C Q\n2 0 2\n3 1 3\n0 0 -1\n");
        for kernel in kernels() {
            let results = run_test_cases(&circuit, kernel).unwrap();
            assert_eq!(results[0].outcome, VectorOutcome::Passed { steps: 3 });
        }
    }

    #[test]
    fn a_circuit_without_test_vectors_is_an_error() {
        let circuit = dff_circuit(PASS_TABLE);
        let mut bare = circuit.clone();
        bare.nodes.retain(|node| node.kind != Kind::Test);
        assert_eq!(
            run_test_cases(&bare, Kernel::FullScan).unwrap_err(),
            "the circuit has no test vectors"
        );
    }

    #[test]
    fn a_table_with_no_outputs_cannot_pass() {
        let circuit = dff_circuit("D C\n0 0\n");
        let error = run_test_cases(&circuit, Kernel::FullScan).unwrap_err();
        assert_eq!(
            error,
            "D flip-flop: the test data must check at least one output"
        );
    }

    #[test]
    fn a_duplicate_input_or_output_label_is_an_error() {
        for (kind, name, role) in [(Kind::Input, "D", "input"), (Kind::Output, "Q", "output")] {
            let mut circuit = dff_circuit(PASS_TABLE);
            circuit.nodes.push(Node::new(kind, Point(300, 80), name));
            let error = run_test_cases(&circuit, Kernel::FullScan).unwrap_err();
            assert_eq!(
                error,
                format!("D flip-flop: pin '{name}' matches more than one {role}")
            );
        }
    }

    #[test]
    fn a_numbered_pin_cannot_be_listed_again_by_label() {
        let mut circuit = dff_circuit("D /007 C Q\n0 0 0 0\n");
        circuit.nodes[0].pin_number = Some(7);
        let error = run_test_cases(&circuit, Kernel::FullScan).unwrap_err();
        assert_eq!(
            error,
            "D flip-flop: pin '/007' references a component already listed in the header"
        );
    }

    #[test]
    fn a_pin_that_is_both_input_and_output_is_an_error() {
        let mut input = Node::new(Kind::Input, Point(-60, 0), "P");
        input.bits = 1;
        let another_input = Node::new(Kind::Input, Point(-60, 120), "P");
        let out = Node::new(Kind::Output, Point(60, 0), "P");
        let mut test = Node::new(Kind::Test, Point(-60, 60), "Clash");
        test.test_data = Some("P\n0\n".into());
        let circuit = Circuit {
            nodes: vec![input, another_input, out, test],
            wires: vec![Wire(Point(-60, 0), Point(60, 0))],
            ..Circuit::default()
        };
        let error = run_test_cases(&circuit, Kernel::FullScan).unwrap_err();
        assert_eq!(error, "Clash: pin 'P' is both an input and an output");
    }
}
