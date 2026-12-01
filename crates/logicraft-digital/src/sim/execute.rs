//! Whole-subcircuit execution: compile the gates of one subcircuit instance
//! into a single executor that runs at settle-end.
//!
//! An executor preserves the values, ordering and simulation timing
//! observable at its instance's external ports. It evaluates its gates in
//! topological order and publishes every gate's output,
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
    NO_ROUTE, OSCILLATION_LIMIT, Simulator,
    dirty::{Net, Pending},
    plan::Operation,
};
use crate::circuit::topology::ROOT_SCOPE;
use crate::circuit::{Kind, OSCILLATION_GRACE};

/// A gate reader that samples its input only after the circuit settles.
///
/// A terminal drives its transmit line from its sources and receives through
/// the runtime, which samples the settled net after each update. Every other
/// reader samples during propagation, so a gate feeding one stays dirty.
fn settle_safe(kind: Kind) -> bool {
    kind == Kind::Terminal
}

/// One executor per compiled subcircuit instance, in scope order.
#[derive(Default)]
pub(super) struct ExecutePlan {
    /// Compiled gates in topological order for each instance.
    executors: Vec<Vec<Operation>>,
    readers: Vec<Vec<usize>>,
    pending: Pending,
}

impl ExecutePlan {
    pub(super) fn build(sim: &Simulator, nets: &mut [Net], active_nodes: &mut Vec<usize>) -> Self {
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
                if entry.scope == ROOT_SCOPE || !leaf[entry.scope] {
                    return None;
                }
                Operation::compile(sim, nets, index)
                    .filter(|op| sim.view.wiring.alias[op.output] == NO_ROUTE)
            })
            .collect();

        let mut compiled = vec![false; count];
        let mut waiting: Vec<Option<(usize, usize)>> = vec![None; count];
        let mut executors = Vec::new();
        let mut readers: Vec<Vec<usize>> = Vec::new();
        for (offset, &start) in sim.scope_starts.iter().enumerate() {
            let scope = offset + 1;
            if !leaf[scope] {
                continue;
            }
            let end = sim.scope_starts.get(scope).copied().unwrap_or(count);
            // Only admit clean single-driver dependencies and stable
            // boundary sources. Any unsupported dependency keeps this gate
            // and its descendants in delta scheduling.
            let mut ready = Vec::new();
            for op in operations[start..end].iter().flatten() {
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
            let executor = executors.len();
            if readers.is_empty() {
                readers.resize_with(nets.len(), Vec::new);
            }
            for operation in &operations {
                for &input in operation.inputs() {
                    let internal = matches!(nets[input].drivers.as_slice(),
                        [(driver, _)] if compiled[*driver] && sim.nodes[*driver].scope == scope);
                    if !internal && readers[input].last() != Some(&executor) {
                        readers[input].push(executor);
                    }
                }
            }
            executors.push(operations);
        }

        if executors.is_empty() {
            return Self::default();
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
            // Eligibility keeps all delta-timed readers off compiled outputs.
            // Publish directly in topological order after the scheduler settles.
            for operation in &self.executors[index] {
                operation.run(sim);
            }
        }
    }
}
