//! Whole-subcircuit execution: compile the gates of one subcircuit instance
//! into a single executor that runs at settle-end.
//!
//! An executor preserves the values, ordering and simulation timing
//! observable at its instance's external ports. It evaluates its gates in
//! topological order into scratch nets and publishes every gate's output,
//! so the settled values are visible to the trace, the UI and readers that
//! sample after the circuit settles. No reader on the dirty scheduler can
//! observe a published value: the backward pass keeps a compiled gate's
//! output off every delta-timed reader. Gates stay on the dirty scheduler
//! when a delta-timed reader needs their output during propagation: a
//! stateful component, a clock pin, a gate in another scope, or any reader
//! that samples its input before the circuit settles. The one exception is a
//! terminal, whose receiver samples the settled net after the runtime
//! settles.

use super::{
    GateFold, Lanes, NO_ROUTE, OSCILLATION_LIMIT, Signal, Simulator,
    dirty::{Net, Pending},
    plan::Operation,
};
use crate::circuit::topology::ROOT_SCOPE;
use crate::circuit::{Kind, OSCILLATION_GRACE, mask};

/// A gate reader that samples its input only after the circuit settles.
///
/// A terminal drives its transmit line from its sources and receives through
/// the runtime, which samples the settled net after each update. Every other
/// reader samples during propagation, so a gate feeding one stays dirty.
fn settle_safe(kind: Kind) -> bool {
    kind == Kind::Terminal
}

/// The compiled gates of one subcircuit instance, in topological order.
struct Executor {
    operations: Vec<Operation>,
    /// Boundary nets, refreshed from the settled net array on every run.
    inputs: Vec<usize>,
    /// Scratch nets, indexed by net. Only boundary inputs and compiled
    /// outputs are written; the rest stay unknown.
    scratch: Vec<Lanes>,
    /// Evaluated output of each operation, for publication.
    values: Vec<Signal>,
}

impl Executor {
    fn run(&mut self, sim: &mut Simulator) {
        for &net in &self.inputs {
            self.scratch[net] = sim.view.nets[net];
        }
        for (index, operation) in self.operations.iter().enumerate() {
            let value = operation.evaluate(&self.scratch);
            self.values[index] = value;
            self.scratch[operation.output] = Lanes::of(value, operation.mask);
        }
        for (index, operation) in self.operations.iter().enumerate() {
            operation.publish(sim, self.values[index]);
        }
    }
}

/// One executor per compiled subcircuit instance, in scope order.
#[derive(Default)]
pub(super) struct ExecutePlan {
    executors: Vec<Executor>,
    readers: Vec<Vec<usize>>,
    pending: Pending,
}

impl ExecutePlan {
    pub(super) fn build(sim: &Simulator, nets: &mut [Net], active_nodes: &mut Vec<usize>) -> Self {
        let connections = &sim.view.connections;
        let count = sim.nodes.len();
        let scope_count = sim.scope_starts.len();
        // A scope is a leaf when it holds no usable subcircuit instance.
        // The root scope is never executed: its gates feed the top-level
        // devices and stay on the dirty scheduler.
        let mut leaf = vec![false; scope_count + 1];
        for scope in 1..=scope_count {
            let start = sim.scope_starts[scope - 1];
            let end = sim.scope_starts.get(scope).copied().unwrap_or(count);
            leaf[scope] = (start..end).all(|index| !sim.nodes[index].node.module_usable());
        }
        let mut operations: Vec<_> = sim
            .nodes
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let node = &entry.node;
                if entry.scope == ROOT_SCOPE
                    || !leaf[entry.scope]
                    || !Kind::GATES.contains(&node.kind)
                    || node.async_invert != 0
                    || node.library_options_unsupported()
                {
                    return None;
                }
                let pins = &connections.topology.pins[index];
                let inputs = pins.inputs();
                let outputs = pins.outputs();
                let [output] = *outputs else {
                    return None;
                };
                if !nets[output].direct()
                    || nets[output].drivers.len() != 1
                    || sim.view.wiring.alias[output] != NO_ROUTE
                {
                    return None;
                }
                let inputs = match (node.kind, inputs) {
                    (Kind::Not, &[input]) => [input, input],
                    (_, &[left, right]) if node.kind != Kind::Not => [left, right],
                    _ => return None,
                };
                Some(Operation {
                    node: index,
                    slot: sim.output_starts[index],
                    inputs,
                    output,
                    kind: node.kind,
                    width: node.bits,
                    fold: GateFold::of(node.kind),
                    inverted: node.kind.inverted(),
                    mask: mask(node.bits),
                })
            })
            .collect();

        let mut compiled = vec![false; count];
        let mut waiting: Vec<Option<(usize, usize)>> = vec![None; count];
        let mut executors = Vec::new();
        for (scope, &is_leaf) in leaf.iter().enumerate().skip(1) {
            if !is_leaf {
                continue;
            }
            // Only admit clean single-driver dependencies and stable
            // boundary sources. Any unsupported dependency keeps this gate
            // and its descendants in delta scheduling.
            let mut ready = Vec::new();
            for op in operations.iter().flatten() {
                if sim.nodes[op.node].scope != scope {
                    continue;
                }
                let mut dependencies = 0;
                let mut depth = 0;
                let valid = op.inputs().iter().all(|&input| {
                    let net = &nets[input];
                    if !net.direct() || sim.view.wiring.alias[input] != NO_ROUTE {
                        return false;
                    }
                    match net.drivers.as_slice() {
                        &[(driver, _)]
                            if operations[driver].is_some() && sim.nodes[driver].scope == scope =>
                        {
                            dependencies += 1;
                            true
                        }
                        _ => {
                            depth = 1;
                            true
                        }
                    }
                });
                if valid {
                    waiting[op.node] = Some((dependencies, depth));
                    if dependencies == 0 {
                        ready.push(op.node);
                    }
                }
            }
            let mut ordered = Vec::new();
            while let Some(index) = ready.pop() {
                let (_, input_depth) = waiting[index].unwrap();
                let depth = input_depth + 1;
                if depth > OSCILLATION_LIMIT + OSCILLATION_GRACE {
                    continue;
                }
                let op = operations[index].as_ref().unwrap();
                compiled[index] = true;
                ordered.push(index);
                for &reader in &nets[op.output].readers {
                    if sim.nodes[reader].scope != scope {
                        continue;
                    }
                    if let Some((remaining, reader_depth)) = &mut waiting[reader] {
                        *reader_depth = (*reader_depth).max(depth);
                        *remaining -= 1;
                        if *remaining == 0 {
                            ready.push(reader);
                        }
                    }
                }
            }
            // Retain delta timing on every path to a reader outside the
            // executor. A gate that feeds a terminal is the exception: the
            // terminal samples the settled net after the runtime settles.
            // A subcircuit component reads nothing itself; the gates inside
            // it are separate readers. Executors do not chain across scope
            // boundaries, so a gate read by a gate in another scope stays
            // dirty too.
            for &index in ordered.iter().rev() {
                let op = operations[index].as_ref().unwrap();
                compiled[index] = nets[op.output].readers.iter().all(|&reader| {
                    (compiled[reader] && sim.nodes[reader].scope == scope)
                        || settle_safe(sim.nodes[reader].node.kind)
                        || sim.nodes[reader].node.kind == Kind::Subcircuit
                });
            }
            let operations = ordered
                .into_iter()
                .filter(|&index| compiled[index])
                .map(|index| operations[index].take().unwrap())
                .collect::<Vec<_>>();
            if operations.is_empty() {
                continue;
            }
            let mut inputs = Vec::new();
            for operation in &operations {
                for &input in operation.inputs() {
                    let internal = matches!(nets[input].drivers.as_slice(),
                        [(driver, _)] if compiled[*driver] && sim.nodes[*driver].scope == scope);
                    if !internal && !inputs.contains(&input) {
                        inputs.push(input);
                    }
                }
            }
            let operation_count = operations.len();
            executors.push(Executor {
                operations,
                inputs,
                scratch: (0..nets.len())
                    .map(|net| Lanes::unknown(connections.masks[net]))
                    .collect(),
                values: vec![Signal::Unknown; operation_count],
            });
        }

        if executors.is_empty() {
            return Self::default();
        }
        let mut readers = vec![Vec::new(); nets.len()];
        for (index, executor) in executors.iter().enumerate() {
            for &input in &executor.inputs {
                if readers[input].last() != Some(&index) {
                    readers[input].push(index);
                }
            }
        }
        for net in nets.iter_mut() {
            net.readers.retain(|&node| !compiled[node]);
        }
        active_nodes.retain(|&node| !compiled[node]);
        let mut pending = Pending::new(executors.len());
        pending.reset(0..executors.len());
        Self {
            executors,
            readers,
            pending,
        }
    }

    pub(super) fn net_changed(&mut self, net: usize) {
        if let Some(readers) = self.readers.get(net) {
            for &executor in readers {
                self.pending.insert(executor);
            }
        }
    }

    pub(super) fn run(&mut self, sim: &mut Simulator) {
        for index in self.pending.drain() {
            self.executors[index].run(sim);
        }
    }
}
