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
    NO_ROUTE, Simulator,
    dirty::{Net, Pending},
    plan::{GateOrder, InputTiming, Operation},
};
use crate::circuit::{Kind, topology::ROOT_SCOPE};

/// A reader that never needs a value during delta propagation.
///
/// A terminal drives its transmit line from its sources and receives through
/// the runtime, which samples the settled net after each update. A subcircuit
/// is structural. Its internal nodes are listed as separate readers and must
/// pass the eligibility check in their own right.
fn reads_after_settle(kind: Kind) -> bool {
    matches!(kind, Kind::Terminal | Kind::Subcircuit)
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
    /// Setup takes O(N + E + M) time for N flat nodes, E reader edges, and M
    /// nets. Gate ordering uses O(N) auxiliary space. The plan retains one
    /// operation per compiled gate, a table of M nets if any gate compiles,
    /// and one reader entry per external input net per executor.
    pub(super) fn build(sim: &Simulator, nets: &mut [Net], active_nodes: &mut Vec<usize>) -> Self {
        let count = sim.nodes.len();
        // A scope is a leaf when it holds no usable subcircuit instance.
        // The root scope is never executed: its gates feed the top-level
        // devices and stay on the dirty scheduler.
        let mut leaf = vec![false; sim.scope_starts.len() + 1];
        for (offset, &start) in sim.scope_starts.iter().enumerate() {
            let end = sim.scope_starts.get(offset + 1).copied().unwrap_or(count);
            leaf[offset + 1] = (start..end).all(|index| !sim.nodes[index].node.module_usable());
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

        let mut order = GateOrder::new(count);
        let mut executors = Vec::new();
        let mut readers: Vec<Vec<usize>> = Vec::new();
        for (offset, &start) in sim.scope_starts.iter().enumerate() {
            let scope = offset + 1;
            if !leaf[scope] {
                continue;
            }
            let end = sim.scope_starts.get(scope).copied().unwrap_or(count);
            let ordered = order.select(
                start..end,
                &operations,
                nets,
                |input, net| {
                    if sim.view.wiring.alias[input] != NO_ROUTE {
                        return None;
                    }
                    Some(match net.drivers.as_slice() {
                        &[(driver, _)]
                            if operations[driver].is_some() && sim.nodes[driver].scope == scope =>
                        {
                            InputTiming::Compiled
                        }
                        _ => InputTiming::Delta,
                    })
                },
                |reader| reads_after_settle(sim.nodes[reader].node.kind),
            );
            let operations: Vec<_> = ordered
                .into_iter()
                .map(|index| operations[index].take().unwrap())
                .collect();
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
                        [(driver, _)] if order.is_compiled(*driver) && sim.nodes[*driver].scope == scope);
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
            net.readers.retain(|&node| !order.is_compiled(node));
        }
        active_nodes.retain(|&node| !order.is_compiled(node));
        let mut pending = Pending::new(executors.len());
        pending.reset(0..executors.len());
        Self {
            executors,
            readers,
            pending,
        }
    }

    /// O(E) time for E executors reading the net; O(1) auxiliary space.
    pub(super) fn net_changed(&mut self, net: usize) {
        if let Some(readers) = self.readers.get(net) {
            for &executor in readers {
                self.pending.insert(executor);
            }
        }
    }

    /// Per update: O(G) time for G gates in the pending executors, each
    /// operation evaluating one gate in O(1); O(1) auxiliary space.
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
