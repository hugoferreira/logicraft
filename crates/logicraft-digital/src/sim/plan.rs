use super::{
    GateFold, Lanes, OSCILLATION_LIMIT, Signal, Simulator,
    dirty::{Net, Pending},
};
use crate::circuit::connections::NetGroups;
use crate::circuit::{Kind, OSCILLATION_GRACE, mask};

pub(super) struct Operation {
    pub(super) node: usize,
    slot: usize,
    inputs: [usize; 2],
    pub(super) output: usize,
    kind: Kind,
    width: u8,
    fold: GateFold,
    inverted: bool,
    mask: u64,
}

impl Operation {
    pub(super) fn compile(sim: &Simulator, nets: &[Net], index: usize) -> Option<Self> {
        let node = &sim.nodes[index].node;
        if !Kind::GATES.contains(&node.kind)
            || node.async_invert != 0
            || node.library_options_unsupported()
        {
            return None;
        }
        let pins = &sim.view.connections.topology.pins[index];
        let [output] = *pins.outputs() else {
            return None;
        };
        if !nets[output].direct() || nets[output].drivers.len() != 1 {
            return None;
        }
        let inputs = match (node.kind, pins.inputs()) {
            (Kind::Not, &[input]) => [input, input],
            (_, &[left, right]) if node.kind != Kind::Not => [left, right],
            _ => return None,
        };
        Some(Self {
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
    }

    pub(super) fn inputs(&self) -> &[usize] {
        &self.inputs[..if self.kind == Kind::Not { 1 } else { 2 }]
    }

    fn evaluate(&self, nets: &[Lanes]) -> Signal {
        let left = nets[self.inputs[0]].known();
        let result = if self.kind == Kind::Not {
            let Some(value) = left else {
                return Signal::Unknown;
            };
            value
        } else {
            let right = nets[self.inputs[1]].known();
            let Some(value) = self.fold.binary(left, right, self.mask) else {
                return Signal::Unknown;
            };
            value
        };
        let result = if self.inverted { !result } else { result };
        Signal::Bits(result & self.mask, self.width)
    }

    pub(super) fn run(&self, sim: &mut Simulator) {
        let value = self.evaluate(&sim.view.nets);
        self.publish(sim, value);
    }

    fn publish(&self, sim: &mut Simulator, value: Signal) {
        let lanes = Lanes::of(value, self.mask);
        sim.view.nets[self.output] = lanes;
        sim.driven[self.slot] = lanes;
    }
}

/// When an input becomes available relative to the compiled graph.
pub(super) enum InputTiming {
    Undriven,
    Delta,
    Compiled,
}

#[derive(Clone, Copy)]
struct Dependencies {
    remaining: usize,
    input_depth: usize,
}

pub(super) struct GateOrder {
    waiting: Vec<Option<Dependencies>>,
    ready: Vec<usize>,
    compiled: Vec<bool>,
}

impl GateOrder {
    /// O(N) time and space for N flat nodes. Scratch can be reused across
    /// disjoint ranges of nodes, such as separate leaf subcircuits.
    pub(super) fn new(node_count: usize) -> Self {
        Self {
            waiting: vec![None; node_count],
            ready: Vec::new(),
            compiled: vec![false; node_count],
        }
    }

    /// Finds acyclic gates within the delta limit, then removes every path to
    /// a reader that needs its value during delta propagation.
    ///
    /// Ranges passed to the same order are disjoint. For N nodes in the range
    /// and E outgoing reader edges, each pass takes O(N + E) time and the
    /// queues and result take O(N) space. Each candidate has at most two inputs.
    pub(super) fn select(
        &mut self,
        range: std::ops::Range<usize>,
        operations: &[Option<Operation>],
        nets: &[Net],
        input_timing: impl Fn(usize, &Net) -> Option<InputTiming>,
        reads_after_settle: impl Fn(usize) -> bool,
    ) -> Vec<usize> {
        let Self {
            waiting,
            ready,
            compiled,
        } = self;
        for op in operations[range.clone()].iter().flatten() {
            let mut dependencies = Dependencies {
                remaining: 0,
                input_depth: 0,
            };
            let valid = op.inputs().iter().all(|&input| {
                let net = &nets[input];
                if !net.direct() {
                    return false;
                }
                match input_timing(input, net) {
                    Some(InputTiming::Undriven) => {}
                    Some(InputTiming::Delta) => dependencies.input_depth = 1,
                    Some(InputTiming::Compiled) => dependencies.remaining += 1,
                    None => return false,
                }
                true
            });
            if valid {
                waiting[op.node] = Some(dependencies);
                if dependencies.remaining == 0 {
                    ready.push(op.node);
                }
            }
        }
        let mut ordered = Vec::new();
        while let Some(index) = ready.pop() {
            let depth = waiting[index].unwrap().input_depth + 1;
            if depth > OSCILLATION_LIMIT + OSCILLATION_GRACE {
                continue;
            }
            let op = operations[index].as_ref().unwrap();
            compiled[index] = true;
            ordered.push(index);
            // Readers are stored once per input pin. A binary gate with
            // both inputs tied to the same net consumes two dependencies.
            for &reader in &nets[op.output].readers {
                if range.contains(&reader)
                    && let Some(dependencies) = &mut waiting[reader]
                {
                    dependencies.input_depth = dependencies.input_depth.max(depth);
                    dependencies.remaining -= 1;
                    if dependencies.remaining == 0 {
                        ready.push(reader);
                    }
                }
            }
        }
        for &index in ordered.iter().rev() {
            let op = operations[index].as_ref().unwrap();
            compiled[index] = nets[op.output].readers.iter().all(|&reader| {
                (range.contains(&reader) && compiled[reader]) || reads_after_settle(reader)
            });
        }
        ordered.retain(|&index| compiled[index]);
        ordered
    }

    pub(super) fn is_compiled(&self, node: usize) -> bool {
        self.compiled[node]
    }

    /// Removes compiled gates from the dirty scheduler in O(N + M + E) time
    /// and O(1) space for N active nodes, M nets, and E reader edges.
    pub(super) fn detach_compiled(&self, nets: &mut [Net], active_nodes: &mut Vec<usize>) {
        for net in nets {
            net.readers.retain(|&node| !self.is_compiled(node));
        }
        active_nodes.retain(|&node| !self.is_compiled(node));
    }
}

/// Net subscriptions built in compiled group order.
#[derive(Default)]
pub(super) struct BoundaryInputs {
    readers: Vec<Vec<usize>>,
}

impl BoundaryInputs {
    /// Adds each external input once per group in amortized O(G) time and
    /// O(G) additional space for G gates. The first group also allocates
    /// the M-net subscription table. Each gate has at most two inputs.
    pub(super) fn register(
        &mut self,
        group: usize,
        operations: &[Operation],
        nets: &[Net],
        internal_driver: impl Fn(usize) -> bool,
    ) {
        if self.readers.is_empty() {
            self.readers.resize_with(nets.len(), Vec::new);
        }
        for &input in operations.iter().flat_map(Operation::inputs) {
            if matches!(nets[input].drivers.as_slice(), [(driver, _)] if internal_driver(*driver)) {
                continue;
            }
            let readers = &mut self.readers[input];
            if readers.last() != Some(&group) {
                readers.push(group);
            }
        }
    }

    /// Schedules every compiled group for its initial evaluation in O(G)
    /// time and space for G groups.
    pub(super) fn schedule(self, groups: usize) -> CompiledSchedule {
        let mut pending = Pending::new(groups);
        pending.reset(0..groups);
        CompiledSchedule {
            inputs: self,
            pending,
        }
    }
}

#[derive(Default)]
pub(super) struct CompiledSchedule {
    inputs: BoundaryInputs,
    pending: Pending,
}

impl CompiledSchedule {
    /// Queues the U groups that read a net in amortized O(U) time with at
    /// most O(U) added queue slots and O(1) scratch.
    pub(super) fn net_changed(&mut self, net: usize) {
        if let Some(groups) = self.inputs.readers.get(net) {
            for &group in groups {
                self.pending.insert(group);
            }
        }
    }

    /// Borrows the pending queue without allocating.
    pub(super) fn drain(&mut self) -> std::vec::Drain<'_, usize> {
        self.pending.drain()
    }
}

/// Truth table for a small stateless region with scalar inputs and outputs.
/// Each row packs the values of all the region's gates in evaluation order.
struct RegionTable {
    inputs: Vec<usize>,
    rows: Vec<u64>,
}

impl RegionTable {
    fn build(operations: &[Operation]) -> Option<Self> {
        // Column i holds bit i of each Boolean input combination.
        const INPUT_COLUMNS: [u64; 6] = [
            0xaaaa_aaaa_aaaa_aaaa,
            0xcccc_cccc_cccc_cccc,
            0xf0f0_f0f0_f0f0_f0f0,
            0xff00_ff00_ff00_ff00,
            0xffff_0000_ffff_0000,
            0xffff_ffff_0000_0000,
        ];
        if !(4..=u64::BITS as usize).contains(&operations.len())
            || operations.iter().any(|op| op.width != 1)
        {
            return None;
        }
        let mut inputs = Vec::new();
        for &net in operations.iter().flat_map(Operation::inputs) {
            if !operations.iter().any(|op| op.output == net) && !inputs.contains(&net) {
                if inputs.len() == INPUT_COLUMNS.len() {
                    return None;
                }
                inputs.push(net);
            }
        }

        let mut columns = Vec::with_capacity(operations.len());
        for (index, op) in operations.iter().enumerate() {
            let column = |net| {
                if let Some(index) = inputs.iter().position(|&input| input == net) {
                    INPUT_COLUMNS[index]
                } else {
                    let earlier = operations[..index]
                        .iter()
                        .position(|op| op.output == net)
                        .unwrap();
                    columns[earlier]
                }
            };
            let mut result = column(op.inputs[0]);
            if op.kind != Kind::Not {
                result = op.fold.combine(result, column(op.inputs[1]));
            }
            columns.push(if op.inverted { !result } else { result });
        }

        let rows = (0..(1 << inputs.len()))
            .map(|row| {
                columns.iter().enumerate().fold(0, |packed, (bit, column)| {
                    packed | ((column >> row) & 1) << bit
                })
            })
            .collect();
        Some(Self { inputs, rows })
    }

    fn row(&self, nets: &[Lanes]) -> Option<u64> {
        let index = self
            .inputs
            .iter()
            .enumerate()
            .try_fold(0, |index, (bit, &net)| {
                nets[net]
                    .known()
                    .map(|value| index | ((value as usize & 1) << bit))
            })?;
        Some(self.rows[index])
    }
}

struct Region {
    operations: Vec<Operation>,
    inverter_width: Option<u8>,
    table: Option<RegionTable>,
}

impl Region {
    fn new(operations: Vec<Operation>) -> Self {
        let inverter_width = operations
            .first()
            .filter(|first| {
                first.kind == Kind::Not
                    && operations.windows(2).all(|pair| {
                        let previous = &pair[0];
                        let next = &pair[1];
                        next.kind == Kind::Not
                            && next.width == first.width
                            && next.inputs[0] == previous.output
                    })
            })
            .map(|first| first.width);
        let table = if inverter_width.is_none() {
            RegionTable::build(&operations)
        } else {
            None
        };
        Self {
            operations,
            inverter_width,
            table,
        }
    }

    fn run(&self, sim: &mut Simulator) {
        if let Some(width) = self.inverter_width {
            let input = self.operations[0].inputs[0];
            if let Some(value) = sim.view.nets[input].known() {
                let mask = mask(width);
                let mut value = value & mask;
                for operation in &self.operations {
                    value ^= mask;
                    operation.publish(sim, Signal::Bits(value, width));
                }
            } else {
                for operation in &self.operations {
                    operation.publish(sim, Signal::Unknown);
                }
            }
        } else if let Some(mut row) = self
            .table
            .as_ref()
            .and_then(|table| table.row(&sim.view.nets))
        {
            for operation in &self.operations {
                operation.publish(sim, Signal::Bits(row & 1, 1));
                row >>= 1;
            }
        } else {
            for operation in &self.operations {
                operation.run(sim);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Plan {
    regions: Vec<Region>,
    schedule: CompiledSchedule,
}

impl Plan {
    pub(super) fn build(sim: &Simulator, nets: &mut [Net], active_nodes: &mut Vec<usize>) -> Self {
        let count = sim.nodes.len();
        let mut operations: Vec<_> = (0..count)
            .map(|index| Operation::compile(sim, nets, index))
            .collect();

        let mut order = GateOrder::new(count);
        let ordered = order.select(
            0..count,
            &operations,
            nets,
            |_, net| match net.drivers.as_slice() {
                [] => Some(InputTiming::Undriven),
                &[(driver, _)] if operations[driver].is_some() => Some(InputTiming::Compiled),
                &[(driver, _)] if direct_source(sim.nodes[driver].node.kind) => {
                    Some(InputTiming::Delta)
                }
                _ => None,
            },
            |_| false,
        );
        if ordered.is_empty() {
            return Self::default();
        }
        let mut groups = NetGroups::new(count);
        for &index in &ordered {
            for &input in operations[index].as_ref().unwrap().inputs() {
                if let [(driver, _)] = nets[input].drivers.as_slice()
                    && order.is_compiled(*driver)
                {
                    groups.join_into(index, *driver);
                }
            }
        }

        let mut regions = Vec::new();
        let mut region_for_root = vec![None; count];
        for index in ordered {
            let root = groups.root(index);
            let region = *region_for_root[root].get_or_insert_with(|| {
                regions.push(Vec::new());
                regions.len() - 1
            });
            regions[region].push(operations[index].take().unwrap());
        }

        // Singleton regions with the same input nets always run together.
        // Keep larger regions intact so their existing specializations survive.
        let mut single_gates = std::collections::HashMap::<_, usize>::new();
        let mut merged = Vec::<Vec<Operation>>::new();
        let mut boundaries = BoundaryInputs::default();
        for operations in regions {
            let region = merged.len();
            if let [operation] = operations.as_slice() {
                let mut inputs = operation.inputs;
                inputs.sort_unstable();
                let previous = *single_gates.entry(inputs).or_insert(region);
                if previous != region {
                    merged[previous].extend(operations);
                    continue;
                }
            }
            boundaries.register(region, &operations, nets, |driver| {
                order.is_compiled(driver)
            });
            merged.push(operations);
        }
        order.detach_compiled(nets, active_nodes);
        Self {
            schedule: boundaries.schedule(merged.len()),
            regions: merged.into_iter().map(Region::new).collect(),
        }
    }

    pub(super) fn net_changed(&mut self, net: usize) {
        self.schedule.net_changed(net);
    }

    pub(super) fn run(&mut self, sim: &mut Simulator) {
        for region in self.schedule.drain() {
            self.regions[region].run(sim);
        }
    }
}

fn direct_source(kind: Kind) -> bool {
    kind.live_source() || matches!(kind, Kind::Constant | Kind::Ground | Kind::Power)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::{Circuit, Node, Point, Wire};
    use crate::sim::gate;

    #[test]
    fn scalar_region_table_keeps_every_gate_and_rejects_non_boolean_inputs() {
        let operations = [
            (Kind::Xor, [0, 1]),
            (Kind::Xor, [3, 2]),
            (Kind::And, [0, 1]),
            (Kind::And, [3, 2]),
            (Kind::Or, [5, 6]),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (kind, inputs))| Operation {
            node: index,
            slot: index,
            inputs,
            output: index + 3,
            kind,
            width: 1,
            fold: GateFold::of(kind),
            inverted: kind.inverted(),
            mask: 1,
        })
        .collect();
        let region = Region::new(operations);
        let table = region.table.unwrap();
        for word in 0..8 {
            let [a, b, c] = [word & 1, (word >> 1) & 1, word >> 2];
            let nets = [a, b, c].map(Lanes::carrying);
            let carry = a + b + c;
            let expected = (a ^ b)
                | ((carry & 1) << 1)
                | ((a & b) << 2)
                | (((a ^ b) & c) << 3)
                | ((carry >> 1) << 4);
            assert_eq!(table.row(&nets), Some(expected));
        }
        for input in [Signal::Z, Signal::Unknown, Signal::Conflict] {
            let mut nets = [Lanes::carrying(0); 3];
            nets[2] = Lanes::of(input, 1);
            assert_eq!(table.row(&nets), None);
        }
    }

    #[test]
    fn planned_gate_matches_the_reference_for_known_and_indeterminate_inputs() {
        for width in [1, 8, 64] {
            let mask = mask(width);
            let states = [
                Signal::Bits(0, width),
                Signal::Bits(mask, width),
                Signal::Bits(u64::MAX, 64),
                Signal::PartialBus {
                    value: 1,
                    driven: 1,
                    width: 8,
                },
                Signal::Z,
                Signal::Unknown,
                Signal::Conflict,
            ];
            for &kind in Kind::GATES {
                let op = Operation {
                    node: 0,
                    slot: 0,
                    inputs: [0, 1],
                    output: 2,
                    kind,
                    width,
                    fold: GateFold::of(kind),
                    inverted: kind.inverted(),
                    mask,
                };
                for left in states {
                    for right in states {
                        let inputs = [left, right].map(|signal| Lanes::of(signal, mask));
                        let known = op.inputs().iter().map(|&index| inputs[index].known());
                        assert_eq!(
                            op.evaluate(&inputs),
                            crate::sim::level(gate(kind, width, known), width),
                            "{kind:?} with {inputs:?} at width {width}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn planned_inverter_chain_publishes_intermediate_bus_values() {
        let mut circuit = Circuit::default();
        let mut source = Node::new(Kind::Input, Point(0, 0), "");
        source.bits = 8;
        circuit.nodes.push(source);
        let mut previous = Point(0, 0);
        let taps = std::array::from_fn::<_, 3, _>(|index| {
            let mut node = Node::new(Kind::Not, Point(100 * (index as i32 + 1), 0), "");
            node.bits = 8;
            let pins = node.pins();
            circuit
                .wires
                .push(Wire(previous, node.transform(pins[0].offset)));
            previous = node.transform(pins[1].offset);
            circuit.nodes.push(node);
            previous
        });
        let mut full = Simulator::new(&circuit);
        let mut planned = Simulator::with_kernel(&circuit, super::super::Kernel::Planned);
        for input in [Signal::Bits(0xa5, 8), Signal::Z, Signal::Bits(0x3c, 8)] {
            for sim in [&mut full, &mut planned] {
                sim.set_source(0, input);
                sim.settle();
            }
            assert_eq!(
                taps.map(|tap| planned.at(tap)),
                taps.map(|tap| full.at(tap))
            );
        }
    }
}
