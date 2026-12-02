use crate::circuit::topology::{
    Connectivity, ExpandedCircuit, ExpandedNode, ROOT_SCOPE, ScopedNode,
};
use crate::circuit::{
    ButtonMode, Circuit, Kind, MAX_BUS_WIDTH, MAX_DELAY_CYCLES, Node, OSCILLATION_LIMIT, Point,
    ShiftMode, Signal, mask, ram,
};
use crate::keypad::{KEY_BITS, KeypadMode};
use crate::matrix::{MatrixEffect, MatrixProtocol, MatrixState};
use crate::sdcard::{Card, ImageFactory};
use crate::terminal::{KeyboardMode, Screen, TelnetStatus, TerminalSettings};
use logicraft_circuit::{bus::BitRange, subcircuit::Module};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::hash::{BuildHasher, BuildHasherDefault, Hasher, RandomState};
use std::sync::{Arc, OnceLock};

#[path = "sim/dirty.rs"]
mod dirty;
#[path = "sim/execute.rs"]
mod execute;
#[path = "sim/feed.rs"]
mod feed;
#[path = "sim/instructions.rs"]
mod instructions;
#[path = "sim/memory.rs"]
mod memory;
pub use instructions::Instruction;
use instructions::InstructionTrace;
pub use memory::RegisterWords;
use memory::SramWrite;
#[path = "sim/mos6502.rs"]
mod mos6502;
#[path = "sim/plan.rs"]
mod plan;
#[path = "sim/vectors.rs"]
pub mod vectors;
use dirty::DirtyScheduler;
use feed::FeedForward;
use mos6502::Cpu;

/// Hashes a node index with one multiplication. The keys are dense indices
/// chosen by the simulator, so they need no flooding resistance.
#[derive(Default)]
struct NodeIndexHasher(u64);

impl Hasher for NodeIndexHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_usize(usize::from(byte));
        }
    }

    #[inline]
    fn write_usize(&mut self, index: usize) {
        self.0 = (self.0.rotate_left(5) ^ index as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

/// Per-component state keyed by expanded node index.
type NodeMap<T> = HashMap<usize, T, BuildHasherDefault<NodeIndexHasher>>;

#[derive(Clone, Copy)]
pub enum SignalTarget {
    Source(usize),
    Net(usize),
}

pub struct SpeakerTap {
    pub net: usize,
    pub gain: f32,
    pub buffer_ms: u16,
}

#[derive(Clone, Copy)]
struct NetBias {
    width_conflict: bool,
    pull: Signal,
}

impl NetBias {
    const NONE: Self = Self {
        width_conflict: false,
        pull: Signal::Z,
    };

    /// Whether every lane of the net is in conflict.
    fn conflict(self) -> bool {
        self.width_conflict || self.pull == Signal::Conflict
    }

    fn direct(self) -> bool {
        !self.width_conflict && self.pull == Signal::Z
    }

    fn issue(self) -> Option<NetIssue> {
        if self.width_conflict {
            Some(NetIssue::WidthMismatch)
        } else if self.pull == Signal::Conflict {
            Some(NetIssue::ConflictingPulls)
        } else {
            None
        }
    }
}

/// Electrical diagnostics for a digital net.
#[derive(Clone, Copy)]
pub enum NetIssue {
    WidthMismatch,
    ConflictingPulls,
    ConflictingDrivers,
}

impl NetIssue {
    pub fn code(self) -> &'static str {
        match self {
            Self::WidthMismatch => "widthMismatch",
            Self::ConflictingPulls => "conflictingPulls",
            Self::ConflictingDrivers => "conflictingDrivers",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::WidthMismatch => "Pins with different bit widths share this wire.",
            Self::ConflictingPulls => "Pull-up and pull-down resistors share this bus.",
            Self::ConflictingDrivers => "Connected or upstream outputs drive different values.",
        }
    }
}

/// The outputs that drive one net, in circuit order.
enum DriverSlots {
    Empty,
    Single(u32),
    Pair(u32, u32),
    Many(Box<[u32]>),
}

struct NetDrivers {
    // Positions in the simulator's table of driven lanes.
    slots: DriverSlots,
    mask: u64,
    // Every lane is in conflict, whatever the outputs drive.
    conflict: bool,
    pull: Lanes,
}

impl NetDrivers {
    fn new(mut slots: impl ExactSizeIterator<Item = u32>, bias: NetBias, mask: u64) -> Self {
        let slots = match slots.len() {
            0 => DriverSlots::Empty,
            1 => DriverSlots::Single(slots.next().unwrap()),
            2 => DriverSlots::Pair(slots.next().unwrap(), slots.next().unwrap()),
            _ => DriverSlots::Many(slots.collect()),
        };
        Self {
            slots,
            mask,
            conflict: bias.conflict(),
            pull: Lanes::of(bias.pull, mask),
        }
    }

    #[inline(always)]
    fn resolve(&self, driven: &[Lanes]) -> Lanes {
        if self.conflict {
            return Lanes::conflict(self.mask);
        }
        // Start with the first driver and preserve circuit order thereafter.
        let mut net = match &self.slots {
            DriverSlots::Empty => Lanes::floating(self.mask),
            DriverSlots::Single(slot) => driven[*slot as usize],
            DriverSlots::Pair(first, second) => {
                let mut net = driven[*first as usize];
                net.drive(driven[*second as usize]);
                net
            }
            DriverSlots::Many(slots) => {
                let mut net = driven[slots[0] as usize];
                for &slot in &slots[1..] {
                    net.drive(driven[slot as usize]);
                }
                net
            }
        };
        net.pull(self.pull);
        net
    }
}

/// The lanes of a net or of an output, as bit planes. A lane carries its
/// `value` bit unless it is floating or in fault. A lane in fault is
/// unknown, or in conflict when its `value` bit is set. A floating lane and
/// a lane beyond the width have no `value` bit.
#[derive(Clone, Copy, Debug, Eq)]
struct Lanes {
    value: u64,
    floating: u64,
    fault: u64,
}

impl PartialEq for Lanes {
    #[inline(always)]
    fn eq(&self, other: &Self) -> bool {
        self.changed(*other) == 0
    }
}

impl Lanes {
    #[inline(always)]
    fn floating(mask: u64) -> Self {
        Self {
            value: 0,
            floating: mask,
            fault: 0,
        }
    }

    #[inline(always)]
    fn unknown(mask: u64) -> Self {
        Self {
            value: 0,
            floating: 0,
            fault: mask,
        }
    }

    #[inline(always)]
    fn conflict(mask: u64) -> Self {
        Self {
            value: mask,
            floating: 0,
            fault: mask,
        }
    }

    /// Lanes that all carry the bits of `value`.
    #[inline(always)]
    fn carrying(value: u64) -> Self {
        Self {
            value,
            floating: 0,
            fault: 0,
        }
    }

    /// The lanes of a signal on a net with the lanes in `mask`.
    #[inline(always)]
    fn of(signal: Signal, mask: u64) -> Self {
        match signal {
            Signal::Bits(value, _) => Self::carrying(value & mask),
            Signal::PartialBus { value, driven, .. } => Self {
                value: value & driven & mask,
                floating: !driven & mask,
                fault: 0,
            },
            Signal::Unknown => Self::unknown(mask),
            Signal::Conflict => Self::conflict(mask),
            Signal::Z => Self::floating(mask),
        }
    }

    /// The value, when every lane carries one.
    #[inline(always)]
    fn known(self) -> Option<u64> {
        (self.floating | self.fault == 0).then_some(self.value)
    }

    /// The lanes that differ from `other`.
    #[inline(always)]
    fn changed(self, other: Self) -> u64 {
        (self.value ^ other.value) | (self.floating ^ other.floating) | (self.fault ^ other.fault)
    }

    /// Adds an output to the lanes of a net. Two outputs with different
    /// values put a lane in conflict.
    #[inline(always)]
    fn drive(&mut self, output: Self) {
        let fault = self.fault | output.fault;
        let carried = !(self.floating | output.floating | fault);
        let clash = carried & (self.value ^ output.value);
        let conflict = (self.fault & self.value) | (output.fault & output.value);
        // A clash already has a set value bit in one driver; setting the
        // resulting fault bit turns that value bit into a conflict.
        self.value = ((self.value | output.value) & !fault) | conflict;
        self.floating &= output.floating;
        self.fault = fault | clash;
    }

    /// Gives the floating lanes the level of a pull resistor.
    #[inline(always)]
    fn pull(&mut self, pull: Self) {
        self.value |= pull.value & self.floating;
        self.floating &= pull.floating;
    }

    /// Replaces the lanes that `piece` fills with those of its source.
    #[inline(always)]
    fn place(&mut self, piece: Piece, source: Self) {
        let keep = !piece.project(piece.mask);
        let moved = |plane| piece.project(plane);
        self.value = self.value & keep | moved(source.value);
        self.floating = self.floating & keep | moved(source.floating);
        self.fault = self.fault & keep | moved(source.fault);
    }

    /// Lane `bit` alone.
    #[inline(always)]
    fn lane(self, bit: usize) -> Self {
        Self {
            value: self.value >> bit & 1,
            floating: self.floating >> bit & 1,
            fault: self.fault >> bit & 1,
        }
    }

    /// Gathers the low lane of each terminal into a bus.
    #[inline(always)]
    fn gather(width: u8, read: impl Fn(usize) -> Self) -> Self {
        let mut bus = Self::carrying(0);
        for bit in 0..usize::from(width) {
            let lane = read(bit).lane(0);
            bus.value |= lane.value << bit;
            bus.floating |= lane.floating << bit;
            bus.fault |= lane.fault << bit;
        }
        bus
    }

    /// The lanes in `mask`.
    #[inline(always)]
    fn within(self, mask: u64) -> Self {
        Self {
            value: self.value & mask,
            floating: self.floating & mask,
            fault: self.fault & mask,
        }
    }

    /// The lanes as one signal. A fault on any lane is the state of the
    /// whole signal, and a conflict comes before an unknown lane.
    #[inline(always)]
    fn signal(self, width: u8) -> Signal {
        if self.fault & self.value != 0 {
            Signal::Conflict
        } else if self.fault != 0 {
            Signal::Unknown
        } else {
            Signal::from_driven_lanes(self.value, !self.floating, width)
        }
    }
}

/// Lanes of the net `root` that reach a splitter output. `mask` selects
/// them in the root, from lane `from`. They land at lane `to` of the output.
#[derive(Clone, Copy)]
struct Piece {
    root: u32,
    from: u8,
    to: u8,
    mask: u64,
}

/// One output of a splitter that only redirects wires.
struct Route {
    net: usize,
    // The position of the output in the simulator's output table.
    slot: usize,
    width: u8,
    // The positions of its pieces in the wiring.
    pieces: (u32, u32),
    // The output is the only driver of its net. The net takes its value
    // from the pieces and the output table has no entry for it.
    alias: bool,
    drivers: NetDrivers,
}

impl Piece {
    #[inline(always)]
    fn project(self, plane: u64) -> u64 {
        ((plane & self.mask) >> self.from) << self.to
    }
}

const NO_ROUTE: u32 = u32::MAX;

/// Splitters that only redirect wires. Their outputs follow the nets that
/// components drive within the same simulation step, lane by lane.
#[derive(Default)]
struct Wiring {
    free: Vec<bool>,
    // The alias route of each net, or `NO_ROUTE`.
    alias: Vec<u32>,
    // Every route comes after the routes of the splitters that drive the
    // nets of its pieces.
    routes: Vec<Route>,
    // No piece refers to the net of an alias route.
    pieces: Vec<Piece>,
}

impl Wiring {
    fn new(nodes: &[ExpandedNode], connections: &Connections, output_starts: &[usize]) -> Self {
        let pins = &connections.topology.pins;
        let net_count = connections.topology.width_masks.len();
        let splitters: Vec<_> = (0..nodes.len())
            .filter(|&index| {
                let node = &nodes[index].node;
                node.kind == Kind::Splitter
                    && !node.library_options_unsupported()
                    && node.splitter.as_ref().is_some_and(|s| s.ports.is_ok())
                    && !pins[index].outputs().is_empty()
            })
            .collect();
        let mut free = vec![false; nodes.len()];
        let mut alias = vec![NO_ROUTE; net_count];
        if splitters.is_empty() {
            return Self {
                free,
                alias,
                ..Self::default()
            };
        }
        let mut readers = vec![Vec::new(); net_count];
        for &index in &splitters {
            for &net in pins[index].inputs() {
                readers[net].push(index);
            }
        }
        let mut waiting = vec![0_usize; nodes.len()];
        for &index in &splitters {
            for &net in pins[index].outputs() {
                for &reader in &readers[net] {
                    waiting[reader] += 1;
                }
            }
        }
        // A splitter in a loop of splitters keeps the delay of a component.
        let mut order: Vec<_> = (splitters.iter().copied())
            .filter(|&index| waiting[index] == 0)
            .collect();
        let mut next = 0;
        while let Some(&index) = order.get(next) {
            next += 1;
            for &net in pins[index].outputs() {
                for &reader in &readers[net] {
                    waiting[reader] -= 1;
                    if waiting[reader] == 0 {
                        order.push(reader);
                    }
                }
            }
        }
        let mut slots = vec![Vec::new(); net_count];
        for (index, pins) in pins.iter().enumerate() {
            for (output, &net) in pins.outputs().iter().enumerate() {
                slots[net].push((output_starts[index] + output) as u32);
            }
        }
        let mut routes: Vec<Route> = Vec::new();
        let mut pieces: Vec<Piece> = Vec::new();
        for index in order {
            free[index] = true;
            let ports = nodes[index].node.splitter.as_ref().unwrap();
            let ports = ports.ports.as_ref().unwrap();
            let outputs = pins[index].outputs().iter().zip(&ports.outputs);
            for (output, (&net, &range)) in outputs.enumerate() {
                let start = pieces.len() as u32;
                // Adjacent lanes from the same root with the same shift
                // can be copied together, even through several splitters.
                let append = |pieces: &mut Vec<Piece>, piece: Piece| {
                    if let Some(previous) = pieces[start as usize..].last_mut()
                        && previous.root == piece.root
                    {
                        let width = previous.mask.count_ones() as u8;
                        if previous.from + width == piece.from && previous.to + width == piece.to {
                            previous.mask |= piece.mask;
                            return;
                        }
                    }
                    pieces.push(piece);
                };
                for (&input, &lanes) in pins[index].inputs().iter().zip(&ports.inputs) {
                    let low = range.start.max(lanes.start);
                    let high = (range.start + range.width).min(lanes.start + lanes.width);
                    if low >= high {
                        continue;
                    }
                    // The lanes `first..end` of the input reach the output.
                    let (first, end) = (low - lanes.start, high - lanes.start);
                    let to = low - range.start;
                    let source = alias[input];
                    if source == NO_ROUTE {
                        append(
                            &mut pieces,
                            Piece {
                                root: input as u32,
                                from: first,
                                to,
                                mask: mask(end - first) << first,
                            },
                        );
                        continue;
                    }
                    let (source_start, source_end): (u32, u32) = routes[source as usize].pieces;
                    for piece in source_start..source_end {
                        let piece = pieces[piece as usize];
                        let low = first.max(piece.to);
                        let high = end.min(piece.to + piece.mask.count_ones() as u8);
                        if low < high {
                            let from = piece.from + (low - piece.to);
                            append(
                                &mut pieces,
                                Piece {
                                    root: piece.root,
                                    from,
                                    to: to + (low - first),
                                    mask: mask(high - low) << from,
                                },
                            );
                        }
                    }
                }
                let bias = connections.bias(net);
                let sole = slots[net].len() == 1 && bias.direct();
                if sole {
                    alias[net] = routes.len() as u32;
                }
                routes.push(Route {
                    net,
                    slot: output_starts[index] + output,
                    width: range.width,
                    pieces: (start, pieces.len() as u32),
                    alias: sole,
                    drivers: NetDrivers::new(
                        slots[net].iter().copied(),
                        bias,
                        connections.masks[net],
                    ),
                });
            }
        }
        Self {
            free,
            alias,
            routes,
            pieces,
        }
    }

    fn free(&self, node: usize) -> bool {
        self.free[node]
    }

    fn pieces(&self, route: &Route) -> &[Piece] {
        &self.pieces[route.pieces.0 as usize..route.pieces.1 as usize]
    }

    /// The lanes of a route, gathered from `nets`. A lane that no piece
    /// fills is floating.
    fn lanes(&self, route: &Route, nets: &[Lanes]) -> Lanes {
        let mut lanes = Lanes::floating(mask(route.width));
        for &piece in self.pieces(route) {
            lanes.place(piece, nets[piece.root as usize]);
        }
        lanes
    }
}

/// Writes the outputs of a splitter from the lanes and value of each input.
#[inline(always)]
fn split(
    inputs: impl Iterator<Item = (BitRange, Signal)>,
    ranges: &[BitRange],
    outputs: &mut [Signal],
) {
    let mut lanes = BusLanes::default();
    let (mut unknown, mut conflict) = (0, 0);
    for (range, signal) in inputs {
        let width_mask = mask(range.width);
        let start = usize::from(range.start);
        match signal {
            Signal::Bits(value, _) => {
                lanes.place(start, value & width_mask, width_mask);
            }
            Signal::PartialBus { value, driven, .. } => {
                lanes.place(start, value & width_mask, driven & width_mask);
            }
            Signal::Unknown => unknown |= width_mask << start,
            Signal::Conflict => conflict |= width_mask << start,
            Signal::Z => {}
        }
    }
    for (out, range) in outputs.iter_mut().zip(ranges) {
        let region = mask(range.width) << range.start;
        *out = if conflict & region != 0 {
            Signal::Conflict
        } else if unknown & region != 0 {
            Signal::Unknown
        } else {
            match lanes.project(usize::from(range.start), range.width) {
                Signal::PartialBus { .. } => Signal::Unknown,
                signal => signal,
            }
        };
    }
}

#[derive(Default)]
struct Connections {
    topology: Connectivity,
    biases: Vec<(usize, NetBias)>,
    // The lanes and the width of each net. A net whose pins declare no
    // width has every lane.
    masks: Vec<u64>,
    widths: Vec<u8>,
}

impl Connections {
    fn bias(&self, net: usize) -> NetBias {
        self.biases
            .binary_search_by_key(&net, |&(index, _)| index)
            .map_or(NetBias::NONE, |index| self.biases[index].1)
    }

    fn new(circuit: &ExpandedCircuit) -> Self {
        let topology = Connectivity::new(circuit);
        let mut biases = BTreeMap::new();
        for (net, widths) in topology.width_masks.iter().enumerate() {
            if widths.count_ones() > 1 {
                biases.insert(
                    net,
                    NetBias {
                        width_conflict: true,
                        ..NetBias::NONE
                    },
                );
            }
        }
        for (entry, pins) in circuit.nodes.iter().zip(&topology.pins) {
            if entry.node.kind.pull() {
                let value = if entry.node.kind == Kind::PullUp {
                    mask(entry.node.bits)
                } else {
                    0
                };
                let bias = biases.entry(pins.nets[0]).or_insert(NetBias::NONE);
                drive(&mut bias.pull, bits(value, entry.node.bits));
            }
        }
        let biases = biases.into_iter().collect();
        let widths: Vec<_> = (topology.width_masks.iter())
            .map(|&widths| match widths {
                0 => MAX_BUS_WIDTH,
                _ => (u64::BITS - widths.leading_zeros()) as u8,
            })
            .collect();
        Self {
            masks: widths.iter().map(|&width| mask(width)).collect(),
            widths,
            topology,
            biases,
        }
    }
}

#[derive(Clone, Default)]
pub struct SignalView {
    connections: Arc<Connections>,
    scopes: Arc<HashMap<Vec<usize>, usize>>,
    sources: Vec<Signal>,
    // The lanes of each net that a component drives. A kernel may leave
    // the net of an alias route out of date. `net` reads any net.
    nets: Vec<Lanes>,
    // A frame can carry just the nets used by the visible scopes. The
    // simulator itself always holds the full lane state above.
    observed: Option<(Arc<[usize]>, Vec<Signal>)>,
    wiring: Arc<Wiring>,
    pub hierarchy_truncated: bool,
    // The words of each writable memory, in the order of `bank_keys`.
    banks: Arc<Vec<Arc<RegisterWords>>>,
    bank_keys: Arc<Vec<ScopedNode>>,
    matrices: Arc<HashMap<ScopedNode, MatrixFrame>>,
    tone_keys: Arc<HashMap<ScopedNode, u8>>,
    terminals: Arc<HashMap<ScopedNode, TerminalView>>,
    mounted_sd_images: Arc<HashMap<String, ImageFactory>>,
    sd_errors: Arc<HashMap<ScopedNode, Arc<str>>>,
    pub oscillating: bool,
    // A deletion can be displayed before the worker publishes the new topology.
    root_nodes: Option<Vec<usize>>,
}

pub struct NetReading<'a> {
    view: &'a SignalView,
    pub index: usize,
}

impl NetReading<'_> {
    pub fn signal(&self) -> Signal {
        self.view.net(self.index)
    }

    pub fn width(&self) -> Option<u8> {
        let widths = self.view.connections.topology.width_masks[self.index];
        widths
            .is_power_of_two()
            .then(|| (widths.trailing_zeros() + 1) as u8)
    }

    pub fn widths(&self) -> impl Iterator<Item = u8> {
        let mut widths = self.view.connections.topology.width_masks[self.index];
        std::iter::from_fn(move || {
            if widths == 0 {
                return None;
            }
            let width = widths.trailing_zeros() + 1;
            widths &= widths - 1;
            Some(width as u8)
        })
    }

    pub fn issue(&self) -> Option<&'static str> {
        self.diagnostic().map(NetIssue::message)
    }

    pub fn diagnostic(&self) -> Option<NetIssue> {
        self.view.connections.bias(self.index).issue().or_else(|| {
            (self.signal() == Signal::Conflict).then_some(NetIssue::ConflictingDrivers)
        })
    }
}

#[derive(Clone)]
pub struct TerminalView {
    pub screen: Arc<Screen>,
    pub telnet: TelnetStatus,
}

#[derive(Clone)]
struct MatrixFrame {
    pixels: Arc<Vec<u32>>,
    visible: bool,
}

pub struct Simulator {
    view: SignalView,
    nodes: Vec<ExpandedNode>,
    scope_starts: Vec<usize>,
    // Scratch signals for the general evaluator. Stateful devices can retain
    // previous outputs. Node `i` uses `outputs[output_starts[i]..output_starts[i + 1]]`.
    outputs: Vec<Signal>,
    output_starts: Vec<usize>,
    // The lanes that each output drives on its net. The output of an alias
    // route has no entry.
    driven: Vec<Lanes>,
    memory: Vec<Signal>,
    last_clock: Vec<bool>,
    pending_delays: NodeMap<VecDeque<Signal>>,
    propagation: NodeMap<VecDeque<Signal>>,
    random_states: NodeMap<u64>,
    button_pulses: NodeMap<u16>,
    matrices: NodeMap<MatrixState>,
    sd_cards: NodeMap<Card>,
    cpus: NodeMap<Cpu>,
    sram_writes: NodeMap<SramWrite>,
    // The position of each node's words in the view's `banks`.
    bank_slots: Vec<u32>,
    instructions: Option<(usize, InstructionTrace)>,
    next_nets: Vec<Lanes>,
    scheduler: Scheduler,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kernel {
    #[default]
    FullScan,
    Dirty,
    Planned,
    /// Whole-subcircuit execution. Optimizes each subcircuit instance as
    /// one unit; not listed in the UI or the MCP kernel names.
    Execute,
}

impl Kernel {
    /// The label the Solver panel and the docs use for this kernel.
    pub fn name(self) -> &'static str {
        match self {
            Kernel::FullScan => "Full scan",
            Kernel::Dirty => "Changed signals",
            Kernel::Planned => "Combinational plan",
            Kernel::Execute => "Subcircuit execution",
        }
    }
}

enum Scheduler {
    FullScan,
    Dirty(Box<DirtyScheduler>),
    FeedForward(Box<FeedForward>),
}

struct Evaluator<'a> {
    view: &'a mut SignalView,
    memory: &'a mut [Signal],
    last_clock: &'a mut [bool],
    pending_delays: &'a mut NodeMap<VecDeque<Signal>>,
    propagation: &'a mut NodeMap<VecDeque<Signal>>,
    random_states: &'a mut NodeMap<u64>,
    button_pulses: &'a mut NodeMap<u16>,
    matrices: &'a mut NodeMap<MatrixState>,
    sd_cards: &'a mut NodeMap<Card>,
    cpus: &'a mut NodeMap<Cpu>,
    sram_writes: &'a mut NodeMap<SramWrite>,
    bank_slots: &'a [u32],
    instructions: &'a mut Option<(usize, InstructionTrace)>,
}

/// The state that the evaluations of one pass read and write.
struct Evaluation<'a> {
    evaluator: Evaluator<'a>,
    nodes: &'a [ExpandedNode],
    outputs: &'a mut [Signal],
    // Where the outputs of each node start.
    starts: &'a [usize],
    driven: &'a mut [Lanes],
}

impl SignalView {
    fn bank_slot(&self, key: ScopedNode) -> Option<usize> {
        self.bank_keys.binary_search(&key).ok()
    }

    /// The value of a net. The net of an alias route follows from the nets
    /// that its lanes come from.
    fn net(&self, index: usize) -> Signal {
        if let Some((indices, values)) = &self.observed {
            return indices
                .binary_search(&index)
                .ok()
                .map_or(Signal::Z, |at| values[at]);
        }
        self.resolved_net(index)
    }

    fn resolved_net(&self, index: usize) -> Signal {
        let lanes = match self.wiring.alias.get(index) {
            Some(&route) if route != NO_ROUTE => {
                (self.wiring).lanes(&self.wiring.routes[route as usize], &self.nets)
            }
            _ => self.nets[index],
        };
        lanes.signal(self.connections.widths[index])
    }
}

impl std::ops::Deref for Simulator {
    type Target = SignalView;

    fn deref(&self) -> &SignalView {
        &self.view
    }
}

const JAVA_RANDOM_MULTIPLIER: u64 = 0x5deece66d;

fn random_word(state: &mut u64) -> u64 {
    let mut next = || {
        *state = state.wrapping_mul(JAVA_RANDOM_MULTIPLIER).wrapping_add(11) & mask(48);
        (*state >> 16) as i32
    };
    ((i64::from(next()) << 32).wrapping_add(i64::from(next()))) as u64
}

fn bits(value: u64, width: u8) -> Signal {
    Signal::Bits(value & mask(width), width)
}

#[derive(Clone, Copy, Default)]
struct BusLanes {
    value: u64,
    driven: u64,
}

impl BusLanes {
    fn place(&mut self, start: usize, value: u64, driven: u64) {
        self.value |= value << start;
        self.driven |= driven << start;
    }

    fn project(self, start: usize, width: u8) -> Signal {
        Signal::from_driven_lanes(self.value >> start, self.driven >> start, width)
    }
}

fn signed(value: u64, width: u8) -> i64 {
    let shift = MAX_BUS_WIDTH - width;
    ((value << shift) as i64) >> shift
}

fn shift_word(node: &Node, data: u64, amount: u64) -> u64 {
    let amount = if node.signed {
        signed(amount, node.shift_width())
    } else {
        amount as i64
    };
    let amount = if node.shift_right { -amount } else { amount };
    let width = u32::from(node.bits);
    let distance = amount.unsigned_abs() as u32;
    if node.shift_mode == ShiftMode::Rotate {
        let count = distance % width;
        if count == 0 {
            return data;
        }
        return if amount < 0 {
            (data >> count) | (data << (width - count))
        } else {
            (data << count) | (data >> (width - count))
        };
    }
    if amount >= 0 {
        data.checked_shl(distance).unwrap_or(0)
    } else if node.shift_mode == ShiftMode::Arithmetic {
        (signed(data, node.bits) >> distance.min(u32::from(MAX_BUS_WIDTH - 1))) as u64
    } else {
        data.checked_shr(distance).unwrap_or(0)
    }
}

fn count_next(
    node: &Node,
    current: Signal,
    down: Option<u64>,
    known: impl Fn(usize) -> Option<u64>,
) -> Signal {
    let preset = node.kind == Kind::CounterPreset;
    match known(if preset { 5 } else { 2 }) {
        Some(1) => return bits(0, node.bits),
        Some(_) => {}
        None => return Signal::Unknown,
    }
    if preset {
        match known(4) {
            Some(1) => return known(3).map_or(Signal::Unknown, |data| bits(data, node.bits)),
            Some(_) => {}
            None => return Signal::Unknown,
        }
    }
    match (known(0), down, current) {
        (Some(0), _, _) => current,
        (Some(1), Some(1), Signal::Bits(value, _)) => bits(
            if value == 0 {
                node.count_limit()
            } else {
                value - 1
            },
            node.bits,
        ),
        (Some(1), Some(0), Signal::Bits(value, _)) => bits(
            if value == node.count_limit() {
                0
            } else {
                value.wrapping_add(1)
            },
            node.bits,
        ),
        _ => Signal::Unknown,
    }
}

impl Simulator {
    pub fn new(circuit: &Circuit) -> Self {
        Self::with_kernel(circuit, Kernel::FullScan)
    }

    pub fn with_kernel(circuit: &Circuit, kernel: Kernel) -> Self {
        let mut sim = Self::unsettled(circuit, kernel);
        sim.settle();
        if sim.release_startup_resets() {
            sim.settle();
        }
        sim
    }

    fn release_startup_resets(&mut self) -> bool {
        let mut changed = false;
        for (index, entry) in self.nodes.iter().enumerate() {
            if entry.node.kind == Kind::StartupReset {
                self.view.sources[index] = bits(0, 1);
                if let Scheduler::Dirty(dirty) = &mut self.scheduler {
                    dirty.queue(index);
                }
                changed = true;
            }
        }
        changed
    }

    fn unsettled(circuit: &Circuit, kernel: Kernel) -> Self {
        let expanded = ExpandedCircuit::new(circuit);
        let connections = Connections::new(&expanded);
        let size = expanded.nodes.len();
        let mut output_starts = Vec::with_capacity(size + 1);
        let mut output_count = 0;
        for pins in &connections.topology.pins {
            output_starts.push(output_count);
            output_count += pins.outputs().len();
        }
        output_starts.push(output_count);
        let outputs = vec![Signal::Z; output_count];
        let driven = (connections.topology.pins.iter())
            .flat_map(|pins| pins.outputs())
            .map(|&net| Lanes::floating(connections.masks[net]))
            .collect();
        let wiring = Wiring::new(&expanded.nodes, &connections, &output_starts);
        let sources = expanded
            .nodes
            .iter()
            .map(|entry| {
                let node = &entry.node;
                if node.kind == Kind::StartupReset {
                    bits(1, 1)
                } else if node.high_z {
                    Signal::Z
                } else if node.kind == Kind::Terminal {
                    bits(1, 1)
                } else if node.kind == Kind::Keyboard {
                    match node.terminal.keyboard_mode {
                        KeyboardMode::Uart => bits(1, 1),
                        KeyboardMode::Ps2 => bits(3, 2),
                        KeyboardMode::Matrix => bits(0, 64),
                    }
                } else {
                    bits(node.initial, node.bits)
                }
            })
            .collect();
        let mut memories: Vec<_> = (expanded.nodes.iter().enumerate())
            .filter(|(_, entry)| entry.node.kind.writable_memory())
            .map(|(index, entry)| (entry.scoped_index(), index))
            .collect();
        memories.sort_unstable();
        let mut bank_slots = vec![u32::MAX; size];
        for (slot, &(_, index)) in memories.iter().enumerate() {
            bank_slots[index] = slot as u32;
        }
        let banks: Vec<_> = (memories.iter())
            .map(|&(_, index)| Arc::new(RegisterWords::new(&expanded.nodes[index].node)))
            .collect();
        let bank_keys = memories.into_iter().map(|(key, _)| key).collect();
        let mut sim = Self {
            next_nets: Vec::new(),
            scheduler: Scheduler::FullScan,
            view: SignalView {
                observed: None,
                nets: (connections.masks.iter())
                    .map(|&mask| Lanes::floating(mask))
                    .collect(),
                connections: Arc::new(connections),
                wiring: Arc::new(wiring),
                scopes: Arc::new(expanded.scopes),
                sources,
                hierarchy_truncated: expanded.truncated,
                banks: Arc::new(banks),
                bank_keys: Arc::new(bank_keys),
                matrices: Arc::default(),
                tone_keys: Arc::default(),
                terminals: Arc::default(),
                mounted_sd_images: Arc::default(),
                sd_errors: Arc::default(),
                oscillating: false,
                root_nodes: None,
            },
            outputs,
            output_starts,
            driven,
            memory: expanded
                .nodes
                .iter()
                .map(|entry| bits(entry.node.initial, entry.node.bits))
                .collect(),
            last_clock: vec![false; size],
            pending_delays: NodeMap::default(),
            propagation: NodeMap::default(),
            random_states: NodeMap::default(),
            button_pulses: NodeMap::default(),
            matrices: NodeMap::default(),
            sd_cards: NodeMap::default(),
            cpus: NodeMap::default(),
            sram_writes: NodeMap::default(),
            bank_slots,
            instructions: None,
            nodes: expanded.nodes,
            scope_starts: expanded.scope_starts,
        };
        sim.set_kernel(kernel);
        sim
    }

    pub fn kernel(&self) -> Kernel {
        match self.scheduler {
            Scheduler::FullScan => Kernel::FullScan,
            Scheduler::Dirty(ref scheduler) => scheduler.kernel(),
            Scheduler::FeedForward(_) => Kernel::Planned,
        }
    }

    pub fn set_kernel(&mut self, kernel: Kernel) {
        if kernel != Kernel::Planned && matches!(self.scheduler, Scheduler::FeedForward(_)) {
            // The feed-forward plan reads some slices directly. The next
            // kernel needs their stored values for its first pass.
            let wiring = &self.view.wiring;
            for route in wiring.routes.iter().filter(|route| route.alias) {
                let lanes = wiring.lanes(route, &self.view.nets);
                self.view.nets[route.net] = lanes;
            }
        }
        match kernel {
            Kernel::FullScan => {
                self.next_nets.clone_from(&self.view.nets);
                self.scheduler = Scheduler::FullScan;
            }
            Kernel::Dirty | Kernel::Planned | Kernel::Execute
                if self.kernel() != kernel =>
            {
                self.scheduler = if kernel == Kernel::Planned
                    && let Some(plan) = FeedForward::build(self)
                {
                    Scheduler::FeedForward(Box::new(plan))
                } else {
                    Scheduler::Dirty(Box::new(DirtyScheduler::new(self, kernel)))
                };
                self.next_nets = Vec::new();
            }
            Kernel::Dirty | Kernel::Planned | Kernel::Execute => {}
        }
    }

    pub fn after_edit(&self, before: &Circuit, after: &Circuit) -> Self {
        let positions = crate::circuit::EditPositions::for_reuse(&before.nodes, &after.nodes);
        self.after_edit_with_positions(before, after, &positions)
    }

    pub fn after_edit_with_positions(
        &self,
        before: &Circuit,
        after: &Circuit,
        positions: &crate::circuit::EditPositions,
    ) -> Self {
        let mut sim = Self::unsettled(after, self.kernel());
        sim.view.mounted_sd_images = Arc::clone(&self.view.mounted_sd_images);
        let old_scope_starts = self.previous_scope_starts(&sim, before, after, positions);
        for (new_index, entry) in sim.nodes.iter().enumerate() {
            let old_index = if entry.scope == ROOT_SCOPE {
                positions.before_index(entry.index)
            } else {
                old_scope_starts[entry.scope - 1].map(|start| start + entry.index)
            };
            let Some(old_index) = old_index else {
                continue;
            };
            let old = &self.nodes[old_index].node;
            let new = &entry.node;
            if old.kind != new.kind || old.initial != new.initial || old.high_z != new.high_z {
                continue;
            }
            if new.kind == Kind::MatrixDisplay && old.matrix == new.matrix {
                if let Some(state) = self.matrices.get(&old_index) {
                    sim.matrices.insert(new_index, state.clone());
                }
                let old_key = self.nodes[old_index].scoped_index();
                if let Some(frame) = self.view.matrices.get(&old_key) {
                    Arc::make_mut(&mut sim.view.matrices)
                        .insert(entry.scoped_index(), frame.clone());
                }
            }
            if new.kind == Kind::SdCard
                && old.sd_card == new.sd_card
                && let Some(card) = self.sd_cards.get(&old_index)
            {
                sim.sd_cards.insert(new_index, card.clone());
            }
            if new.kind == Kind::Mos6502
                && let Some(cpu) = self.cpus.get(&old_index)
            {
                sim.cpus.insert(new_index, cpu.reconnect());
            }
            if matches!(new.kind, Kind::Terminal | Kind::ParallelTerminal)
                && old.terminal.columns == new.terminal.columns
                && old.terminal.rows == new.terminal.rows
                && let Some(frame) = self
                    .view
                    .terminals
                    .get(&self.nodes[old_index].scoped_index())
            {
                Arc::make_mut(&mut sim.view.terminals).insert(entry.scoped_index(), frame.clone());
            }
            if new.kind == Kind::DigitKeypad
                && old.keypad_mode != KeypadMode::Tone
                && new.keypad_mode != KeypadMode::Tone
            {
                sim.view.sources[new_index] = self.view.sources[old_index];
            }
            if new.kind.button() && old.button == new.button {
                sim.view.sources[new_index] = self.view.sources[old_index];
                sim.last_clock[new_index] = self.last_clock[old_index];
                if let Some(&remaining) = self.button_pulses.get(&old_index) {
                    sim.button_pulses.insert(new_index, remaining);
                }
            }
            if new.kind.live_source() {
                sim.view.sources[new_index] = match self.view.sources[old_index] {
                    Signal::Bits(value, _) => bits(value, new.bits),
                    Signal::Z if !new.can_float() => bits(new.initial, new.bits),
                    other => other,
                };
            }
            if new.kind == Kind::Prng
                && old.bits == new.bits
                && let Some(&state) = self.random_states.get(&old_index)
            {
                sim.random_states.insert(new_index, state);
            }
            if new.kind == Kind::PropagationDelay
                && old.bits == new.bits
                && old.delay_cycles == new.delay_cycles
            {
                sim.memory[new_index] = self.memory[old_index];
            }
            if new.kind == Kind::DelayedBuffer {
                sim.last_clock[new_index] = self.last_clock[old_index];
                if old.bits == new.bits && old.delay_cycles == new.delay_cycles {
                    sim.memory[new_index] = self.memory[old_index];
                    if let Some(pending) = self.pending_delays.get(&old_index) {
                        sim.pending_delays.insert(new_index, pending.clone());
                    }
                }
            } else if new.kind.stores_data() && old.bits == new.bits {
                sim.memory[new_index] = self.memory[old_index];
                sim.last_clock[new_index] = self.last_clock[old_index];
                if new.kind.writable_memory()
                    && old.address_bits == new.address_bits
                    && old.ram_image == new.ram_image
                {
                    let old_key = self.nodes[old_index].scoped_index();
                    let new_key = entry.scoped_index();
                    if let (Some(old), Some(new)) =
                        (self.view.bank_slot(old_key), sim.view.bank_slot(new_key))
                    {
                        Arc::make_mut(&mut sim.view.banks)[new] = Arc::clone(&self.view.banks[old]);
                    }
                }
            }
        }
        sim.release_startup_resets();
        sim.settle();
        sim
    }

    fn previous_scope_starts(
        &self,
        sim: &Self,
        before: &Circuit,
        after: &Circuit,
        positions: &crate::circuit::EditPositions,
    ) -> Vec<Option<usize>> {
        let mut starts = vec![None; sim.scope_starts.len()];
        let mut remapped = Vec::new();
        for (path, &scope) in sim.view.scopes.iter() {
            let new_root = path[0];
            let Some(old_root) = positions.before_index(new_root) else {
                continue;
            };
            let same_module = before.nodes[old_root]
                .module
                .as_ref()
                .zip(after.nodes[new_root].module.as_ref())
                .is_some_and(|(before, after)| Arc::ptr_eq(before, after));
            if !same_module {
                continue;
            }
            let previous_path = if old_root == new_root {
                path.as_slice()
            } else {
                remapped.clear();
                remapped.extend_from_slice(path);
                remapped[0] = old_root;
                &remapped
            };
            if let Some(&old_scope) = self.view.scopes.get(previous_path) {
                starts[scope - 1] = Some(self.scope_starts[old_scope - 1]);
            }
        }
        starts
    }

    pub fn set_source(&mut self, index: usize, value: Signal) {
        if self.view.sources[index] != value {
            match &mut self.scheduler {
                Scheduler::FullScan => {}
                Scheduler::Dirty(dirty) => dirty.queue(index),
                Scheduler::FeedForward(plan) => plan.queue(index),
            }
        }
        self.view.sources[index] = value;
    }

    /// One-bit clocks that drive their own nets. The parent drives clocks
    /// exposed as inputs. Traversal takes O(n) time for n expanded nodes
    /// and uses O(1) auxiliary space.
    pub fn clock_nodes(&self) -> impl Iterator<Item = (usize, &Node)> {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.node.kind == Kind::Clock && entry.node.bits == 1 && !entry.driven_in_parent()
            })
            .map(|(index, entry)| (index, &entry.node))
    }

    /// Queues a clock edge in amortized O(1) time with one extra queue slot.
    /// A malformed clock keeps its source value.
    pub fn toggle_clock(&mut self, index: usize) -> Signal {
        let node = &self.nodes[index].node;
        let source = self.view.sources[index];
        if node.bits != 1 {
            return source;
        }
        let value = node.next_single_bit_value(source);
        self.set_source(index, value);
        value
    }

    /// Looks up a clock in an instance path of depth D in expected O(D) time
    /// with O(D) maximum scratch for path remapping.
    pub fn pulse_instance_clock(
        &mut self,
        instance: &[usize],
        node: usize,
    ) -> Option<(usize, Signal)> {
        let index = self.instance_clock_index(instance, node)?;
        Some((index, self.toggle_clock(index)))
    }

    /// Resolves a locally driven one-bit clock, including at the root.
    pub fn instance_clock_index(&self, instance: &[usize], node: usize) -> Option<usize> {
        let scope = if instance.is_empty() {
            ROOT_SCOPE
        } else {
            self.scope(instance)?
        };
        let index = self.runtime_index((scope, node))?;
        let entry = &self.nodes[index];
        (entry.node.kind == Kind::Clock && entry.node.bits == 1 && !entry.driven_in_parent())
            .then_some(index)
    }

    pub fn previous_clock_indices<'a>(
        &'a self,
        next: &'a Self,
        before: &Circuit,
        after: &Circuit,
        positions: &'a crate::circuit::EditPositions,
    ) -> impl Iterator<Item = Option<usize>> + 'a {
        let scopes = self.previous_scope_starts(next, before, after, positions);
        next.clock_nodes()
            .filter(|(_, node)| node.realtime && !node.clock_unpaced())
            .map(move |(index, _)| {
                let entry = &next.nodes[index];
                if entry.scope == ROOT_SCOPE {
                    positions.before_index(entry.index)
                } else {
                    scopes[entry.scope - 1].map(|start| start + entry.index)
                }
            })
    }

    /// Resolves a scoped node to its expanded simulator index in O(1) time and space.
    pub fn runtime_index(&self, key: ScopedNode) -> Option<usize> {
        let (scope, node) = key;
        let start = if scope == ROOT_SCOPE {
            0
        } else {
            *self.scope_starts.get(scope - 1)?
        };
        let index = start.checked_add(node)?;
        (self.nodes.get(index)?.scoped_index() == key).then_some(index)
    }

    /// Validates and queues one internal input change in amortized O(1) time
    /// with O(1) scratch and at most one added queue slot.
    pub fn drive_local_input(&mut self, key: ScopedNode, value: Option<Signal>) -> bool {
        let Some(index) = self.runtime_index(key) else {
            return false;
        };
        let entry = &self.nodes[index];
        let node = &entry.node;
        if entry.driven_in_parent() || !matches!(node.kind, Kind::Input | Kind::DipSwitch) {
            return false;
        }
        let value = match value {
            Some(Signal::Bits(value, width)) if width == node.bits && value & !mask(width) == 0 => {
                Signal::Bits(value, width)
            }
            Some(Signal::Z) if node.can_float() => Signal::Z,
            None if node.kind == Kind::Input && node.bits == 1 => {
                node.next_single_bit_value(self.view.sources[index])
            }
            _ => return false,
        };
        self.set_source(index, value);
        true
    }

    /// Resolves a node within a known scope and queues its toggle in amortized O(1)
    /// time, with O(1) scratch and at most one added queue slot.
    pub fn toggle_control_bit(&mut self, key: ScopedNode, bit: u8) -> bool {
        let Some(index) = self.runtime_index(key) else {
            return false;
        };
        let node = &self.nodes[index].node;
        if node.toggle_bit_count().is_none_or(|count| bit >= count) {
            return false;
        }
        let value = match self.view.sources[index] {
            Signal::Bits(value, _) => value,
            _ => 0,
        };
        self.set_source(index, Signal::Bits(value ^ (1 << bit), node.bits));
        true
    }

    pub fn trace_cpu(&mut self, target: Option<(Vec<usize>, usize)>) {
        self.instructions = target.and_then(|(instance, node)| {
            let scope = if instance.is_empty() {
                0
            } else {
                self.scope(&instance)?
            };
            let index = self.runtime_index((scope, node))?;
            (self.nodes[index].node.kind == Kind::Mos6502)
                .then(|| (index, InstructionTrace::default()))
        });
    }

    pub fn instructions(&self) -> Option<&VecDeque<Instruction>> {
        self.instructions.as_ref().map(|(_, trace)| &trace.rows)
    }

    pub fn patch_ram(
        &mut self,
        scope: usize,
        node: usize,
        start: u32,
        image: &crate::rom::RomImage,
    ) {
        let key = (scope, node);
        let Some(index) = self.runtime_index(key) else {
            return;
        };
        let entry = &self.nodes[index];
        if !image.fits(start, 1 << entry.node.address_bits, mask(entry.node.bits)) {
            return;
        }
        if let Some(slot) = self.view.bank_slot(key) {
            let words = &mut Arc::make_mut(&mut self.view.banks)[slot];
            Arc::make_mut(words).patch(start as usize, image);
            if let Scheduler::Dirty(scheduler) = &mut self.scheduler {
                scheduler.queue(index);
            }
        }
    }

    pub fn mount_sd_image(&mut self, image: String, open: ImageFactory) {
        if image.is_empty() || self.view.mounted_sd_images.contains_key(&image) {
            return;
        }
        if let Scheduler::Dirty(scheduler) = &mut self.scheduler {
            for (index, entry) in self.nodes.iter().enumerate() {
                if entry.node.kind == Kind::SdCard && entry.node.sd_card.image == image {
                    scheduler.queue(index);
                }
            }
        }
        Arc::make_mut(&mut self.view.mounted_sd_images).insert(image, open);
    }

    pub fn press_button(&mut self, index: usize, pressed: bool) {
        let Some(entry) = self
            .nodes
            .get(index)
            .filter(|entry| entry.node.kind.button())
        else {
            return;
        };
        match entry.node.button.mode {
            ButtonMode::Hold => self.set_source(index, bits(u64::from(pressed), 1)),
            ButtonMode::Toggle if pressed => {
                let active = self.view.sources[index] == bits(1, 1);
                self.set_source(index, bits(u64::from(!active), 1));
            }
            ButtonMode::Clocked if pressed => {
                self.button_pulses.insert(index, entry.node.button.cycles);
                if let Scheduler::Dirty(dirty) = &mut self.scheduler {
                    dirty.queue(index);
                }
            }
            _ => {}
        }
    }

    /// Resolves an instance path of depth D in expected O(D) time and at most
    /// O(D) scratch space for path remapping. The caller settles propagation.
    pub fn press_instance_button(
        &mut self,
        instance: &[usize],
        node: usize,
        pressed: bool,
    ) -> bool {
        let Some(index) = self
            .scope(instance)
            .and_then(|scope| self.runtime_index((scope, node)))
            .filter(|&index| self.nodes[index].node.kind.button())
        else {
            return false;
        };
        self.press_button(index, pressed);
        true
    }

    pub fn terminal_nodes(&mut self) -> Vec<(usize, ScopedNode, Kind, TerminalSettings)> {
        let mut nodes = Vec::new();
        for (index, entry) in self.nodes.iter().enumerate() {
            if matches!(entry.node.kind, Kind::Terminal | Kind::Keyboard) {
                let key = entry.scoped_index();
                let settings = entry.node.terminal;
                if entry.node.kind == Kind::Terminal && !self.view.terminals.contains_key(&key) {
                    Arc::make_mut(&mut self.view.terminals).insert(
                        key,
                        TerminalView {
                            screen: Arc::new(Screen::new(settings)),
                            telnet: TelnetStatus::Off,
                        },
                    );
                }
                nodes.push((index, key, entry.node.kind, settings));
            }
        }
        nodes
    }

    pub fn tone_keypads(&self) -> impl Iterator<Item = usize> + '_ {
        self.nodes.iter().enumerate().filter_map(|(index, entry)| {
            (entry.node.kind == Kind::DigitKeypad && entry.node.keypad_mode == KeypadMode::Tone)
                .then_some(index)
        })
    }

    /// Updates the pressed-key state in amortized O(1) time and space. A shared
    /// frame can require copying K held keys in O(K) time and space.
    pub fn set_tone_key(&mut self, index: usize, key: Option<u8>) {
        let key = key.filter(|&key| key < KEY_BITS);
        let target = self.nodes[index].scoped_index();
        if self.view.tone_keys.get(&target).copied() != key {
            let keys = Arc::make_mut(&mut self.view.tone_keys);
            if let Some(key) = key {
                keys.insert(target, key);
            } else {
                keys.remove(&target);
            }
        }
        self.set_source(index, bits(key.map_or(0, |key| 1 << key), KEY_BITS));
    }

    pub fn set_keypad_pwm(&mut self, index: usize, high: bool) {
        let value = bits(u64::from(high), 1);
        if let Scheduler::Dirty(dirty) = &mut self.scheduler
            && self.memory[index] != value
        {
            dirty.queue(index);
        }
        self.memory[index] = value;
    }

    pub fn terminal_status(&mut self, key: ScopedNode, status: TelnetStatus) -> bool {
        if self
            .view
            .terminals
            .get(&key)
            .is_some_and(|entry| entry.telnet != status)
        {
            Arc::make_mut(&mut self.view.terminals)
                .get_mut(&key)
                .unwrap()
                .telnet = status;
            true
        } else {
            false
        }
    }

    pub fn terminal_byte(&mut self, key: ScopedNode, byte: u8) -> Option<&'static [u8]> {
        let entry = Arc::make_mut(&mut self.view.terminals).get_mut(&key)?;
        Arc::make_mut(&mut entry.screen).put(byte)
    }

    pub fn peripheral_input(&self, index: usize, pin: usize) -> Signal {
        (self.view).net(self.view.connections.topology.pins[index].nets[pin])
    }

    pub fn speaker_taps(&self) -> Vec<SpeakerTap> {
        self.nodes
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let node = &entry.node;
                if node.kind == Kind::Speaker && node.volume > 0 {
                    self.view.connections.topology.pins[index]
                        .primary_net
                        .map(|net| SpeakerTap {
                            net,
                            gain: f32::from(node.volume) / 100.0,
                            buffer_ms: node.speaker_buffer_ms,
                        })
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn net_signal(&self, net: usize) -> Signal {
        self.view.net(net)
    }

    pub fn isolated_speaker_clock(&self, net: usize) -> Option<(usize, [f64; 2])> {
        let connections = &self.view.connections;
        if !connections.bias(net).direct() {
            return None;
        }
        let mut clock = None;
        for (index, (entry, pins)) in self
            .nodes
            .iter()
            .zip(&connections.topology.pins)
            .enumerate()
        {
            if !pins.nets.contains(&net) {
                continue;
            }
            let node = &entry.node;
            match node.kind {
                Kind::Speaker => {}
                Kind::Clock
                    if clock.is_none()
                        && entry.scope == ROOT_SCOPE
                        && node.realtime
                        && !node.clock_unpaced()
                        && node.bits == 1
                        && !node.high_z
                        && !node.library_options_unsupported()
                        && pins.inputs().is_empty()
                        && pins.nets.as_slice() == [net] =>
                {
                    clock = Some((index, node.clock_durations()));
                }
                _ => return None,
            }
        }
        clock
    }

    pub fn signal_view(&self) -> SignalView {
        self.view.clone()
    }

    /// Build a reusable selection for publishing the root and visible instance.
    pub fn observed_nets(&self, instance: &[usize]) -> Option<Arc<[usize]>> {
        if self.view.scopes.is_empty() {
            return None;
        }
        let scope = self.scope(instance).unwrap_or(ROOT_SCOPE);
        let mut indices: Vec<_> = self
            .view
            .connections
            .topology
            .points
            .iter()
            .filter_map(|(&(owner, _), &net)| {
                (owner == ROOT_SCOPE || owner == scope).then_some(net)
            })
            .collect();
        indices.sort_unstable();
        indices.dedup();
        // A dense copy is cheaper when most lanes would be visible anyway.
        (indices.len().saturating_mul(2) < self.view.nets.len()).then(|| Arc::from(indices))
    }

    pub fn observed_signal_view(&self, indices: &Arc<[usize]>) -> SignalView {
        let view = &self.view;
        let root_count = self
            .scope_starts
            .first()
            .copied()
            .unwrap_or(view.sources.len());
        SignalView {
            connections: view.connections.clone(),
            scopes: view.scopes.clone(),
            sources: view.sources[..root_count].to_vec(),
            nets: Vec::new(),
            observed: Some((
                indices.clone(),
                indices.iter().map(|&net| view.resolved_net(net)).collect(),
            )),
            wiring: view.wiring.clone(),
            hierarchy_truncated: view.hierarchy_truncated,
            banks: view.banks.clone(),
            bank_keys: view.bank_keys.clone(),
            matrices: view.matrices.clone(),
            tone_keys: view.tone_keys.clone(),
            terminals: view.terminals.clone(),
            mounted_sd_images: view.mounted_sd_images.clone(),
            sd_errors: view.sd_errors.clone(),
            oscillating: view.oscillating,
            root_nodes: view.root_nodes.clone(),
        }
    }

    pub fn settle(&mut self) {
        self.view.oscillating = false;
        match std::mem::replace(&mut self.scheduler, Scheduler::FullScan) {
            Scheduler::FullScan => self.settle_full_scan(),
            Scheduler::Dirty(mut dirty) => {
                dirty.settle(self);
                self.scheduler = Scheduler::Dirty(dirty);
            }
            Scheduler::FeedForward(mut plan) => {
                plan.run(self);
                self.scheduler = Scheduler::FeedForward(plan);
            }
        }
    }

    fn settle_full_scan(&mut self) {
        for i in 0..=OSCILLATION_LIMIT + super::circuit::OSCILLATION_GRACE {
            self.delta();
            if self.view.nets == self.next_nets && self.propagation.is_empty() {
                return;
            }
            if i == OSCILLATION_LIMIT + super::circuit::OSCILLATION_GRACE {
                self.view.oscillating = true;
                let masks = &self.view.connections.masks;
                for ((value, next), &mask) in
                    self.view.nets.iter_mut().zip(&self.next_nets).zip(masks)
                {
                    if value != next {
                        *value = Lanes::unknown(mask);
                    }
                }
                return;
            }
            std::mem::swap(&mut self.view.nets, &mut self.next_nets);
        }
    }

    fn delta(&mut self) {
        let Evaluation {
            mut evaluator,
            nodes,
            outputs,
            starts,
            ..
        } = self.evaluation();
        for (index, node) in nodes.iter().enumerate() {
            if !evaluator.view.wiring.free(index) {
                evaluator.evaluate(index, node, &mut outputs[starts[index]..starts[index + 1]]);
            }
        }
        let wiring = &self.view.wiring;
        let connections = &self.view.connections;
        for (net, &mask) in self.next_nets.iter_mut().zip(&connections.masks) {
            *net = Lanes::floating(mask);
        }
        for (index, pins) in connections.topology.pins.iter().enumerate() {
            if wiring.free(index) {
                continue;
            }
            let start = self.output_starts[index];
            for (output, &net) in pins.outputs().iter().enumerate() {
                let lanes = Lanes::of(self.outputs[start + output], connections.masks[net]);
                self.driven[start + output] = lanes;
                self.next_nets[net].drive(lanes);
            }
        }
        for &(net, bias) in &connections.biases {
            let mask = connections.masks[net];
            if bias.conflict() {
                self.next_nets[net] = Lanes::conflict(mask);
            } else {
                self.next_nets[net].pull(Lanes::of(bias.pull, mask));
            }
        }
        for route in &wiring.routes {
            let lanes = wiring.lanes(route, &self.next_nets);
            if route.alias {
                self.next_nets[route.net] = lanes;
            } else {
                self.driven[route.slot] = lanes;
                self.next_nets[route.net] = route.drivers.resolve(&self.driven);
            }
        }
    }

    fn evaluation(&mut self) -> Evaluation<'_> {
        Evaluation {
            evaluator: Evaluator {
                view: &mut self.view,
                memory: &mut self.memory,
                last_clock: &mut self.last_clock,
                pending_delays: &mut self.pending_delays,
                propagation: &mut self.propagation,
                random_states: &mut self.random_states,
                button_pulses: &mut self.button_pulses,
                matrices: &mut self.matrices,
                sd_cards: &mut self.sd_cards,
                cpus: &mut self.cpus,
                sram_writes: &mut self.sram_writes,
                bank_slots: &self.bank_slots,
                instructions: &mut self.instructions,
            },
            nodes: &self.nodes,
            outputs: &mut self.outputs,
            starts: &self.output_starts,
            driven: &mut self.driven,
        }
    }
}

impl Evaluator<'_> {
    #[inline(always)]
    fn evaluate(&mut self, index: usize, entry: &ExpandedNode, outputs: &mut [Signal]) {
        let node = &entry.node;
        if node.kind == Kind::MatrixDisplay {
            let pins = &self.view.connections.topology.pins[index].nets;
            let read = |pin: usize| self.view.nets[pins[pin]].known();
            let settings = node.matrix;
            let state = self
                .matrices
                .entry(index)
                .or_insert_with(|| MatrixState::new(settings));
            if let Some(effect) = state.tick(settings, read) {
                let key = entry.scoped_index();
                let frame = Arc::make_mut(&mut self.view.matrices)
                    .entry(key)
                    .or_insert_with(|| MatrixFrame {
                        pixels: Arc::default(),
                        visible: settings.protocol != MatrixProtocol::Ili9341,
                    });
                match effect {
                    MatrixEffect::Pixel(pixel, color) => {
                        if frame.pixels.get(pixel).copied().unwrap_or(0) != color {
                            let pixels = Arc::make_mut(&mut frame.pixels);
                            if pixels.is_empty() {
                                pixels.resize(settings.pixel_count(), 0);
                            }
                            pixels[pixel] = color;
                        }
                    }
                    MatrixEffect::Visible(visible) => frame.visible = visible,
                }
            }
            return;
        }
        if node.kind == Kind::ParallelTerminal {
            let pins = &self.view.connections.topology.pins[index].nets;
            let read = |pin: usize| self.view.nets[pins[pin]].known();
            let key = entry.scoped_index();
            if !self.view.terminals.contains_key(&key) {
                Arc::make_mut(&mut self.view.terminals).insert(
                    key,
                    TerminalView {
                        screen: Arc::new(Screen::new(node.terminal)),
                        telnet: TelnetStatus::Off,
                    },
                );
            }
            if rising_edge(&mut self.last_clock[index], read(1))
                && read(2) == Some(1)
                && let Some(byte @ 1..=255) = read(0)
            {
                let terminal = Arc::make_mut(&mut self.view.terminals)
                    .get_mut(&key)
                    .unwrap();
                Arc::make_mut(&mut terminal.screen).put(byte as u8);
            }
            return;
        }
        if outputs.is_empty() {
            return;
        }
        if node.library_options_unsupported() {
            outputs.fill(Signal::Unknown);
            return;
        }
        let values = self.view.connections.topology.pins[index].inputs();
        let read =
            |i: usize| self.view.nets[values[i]].signal(self.view.connections.widths[values[i]]);
        let known = |i: usize| self.view.nets[values[i]].known();
        let logic = |pin: usize, invert_bit: u8| {
            known(pin).map(|value| value ^ u64::from(node.async_invert & (1 << invert_bit) != 0))
        };
        let sampled =
            |pin: usize| known(pin).map_or(Signal::Unknown, |value| bits(value, node.bits));
        match node.kind {
            Kind::DiodeForward | Kind::DiodeBackward => {
                let pass = u64::from(node.kind == Kind::DiodeForward);
                outputs[0] = if node.initial != 0 {
                    Signal::Z
                } else {
                    match read(0) {
                        Signal::Bits(value, _) if value == pass => bits(pass, 1),
                        Signal::Bits(..) | Signal::Z => Signal::Z,
                        other => other,
                    }
                };
            }
            Kind::StartupReset => {
                let active = self.view.sources[index] == bits(1, 1);
                outputs[0] = bits(u64::from(active ^ node.invert_output), 1);
            }
            Kind::Button | Kind::ResetButton => {
                let active = if node.button.mode == ButtonMode::Clocked {
                    // The reset stays asserted for logic sampling the final rising edge.
                    // The updated output takes effect on the following propagation step.
                    let rising = rising_edge(&mut self.last_clock[index], known(0));
                    match self.button_pulses.get_mut(&index) {
                        Some(remaining) => {
                            *remaining = remaining.saturating_sub(u16::from(rising));
                            *remaining != 0
                        }
                        None => false,
                    }
                } else {
                    self.view.sources[index] == bits(1, 1)
                };
                outputs[0] = bits(u64::from(active ^ node.button.active_low), 1);
            }
            Kind::Buffer => {
                outputs[0] = match read(0) {
                    Signal::Z => Signal::Unknown,
                    other => other,
                };
            }
            Kind::PropagationDelay => {
                let input = sampled(0);
                let held = self.memory[index];
                let delay = usize::from(node.delay_cycles.clamp(1, 20));
                if delay == 1 {
                    self.memory[index] = input;
                } else if input != held || self.propagation.contains_key(&index) {
                    let history = self
                        .propagation
                        .entry(index)
                        .or_insert_with(|| VecDeque::from(vec![held; delay - 1]));
                    history.push_back(input);
                    let output = history.pop_front().unwrap();
                    self.memory[index] = output;
                    if history.iter().all(|value| *value == output) {
                        self.propagation.remove(&index);
                    }
                }
                outputs[0] = self.memory[index];
            }
            Kind::Prng => {
                let state = self.random_states.entry(index).or_insert_with(|| {
                    let state = RandomState::new().hash_one(index) & mask(48);
                    let mut state = state;
                    self.memory[index] = bits(random_word(&mut state), node.bits);
                    state
                });
                if rising_edge(&mut self.last_clock[index], known(3)) {
                    if known(1) == Some(1)
                        && let Some(seed) = known(0)
                    {
                        *state = (seed ^ JAVA_RANDOM_MULTIPLIER) & mask(48);
                    }
                    if known(2) == Some(1) {
                        self.memory[index] = bits(random_word(state), node.bits);
                    }
                }
                outputs[0] = self.memory[index];
            }
            Kind::DelayedBuffer => {
                if rising_edge(&mut self.last_clock[index], known(1)) {
                    let cycles = usize::from(node.delay_cycles.clamp(1, MAX_DELAY_CYCLES));
                    let pending = self.pending_delays.entry(index).or_default();
                    if pending.len() == cycles {
                        self.memory[index] = pending.pop_front().unwrap();
                    }
                    pending.push_back(sampled(0));
                }
                outputs[0] = self.memory[index];
            }
            Kind::DLatch => {
                if known(1) == Some(1) {
                    self.memory[index] = sampled(0);
                }
                outputs[0] = self.memory[index];
            }
            Kind::SrLatch => {
                let held = self.memory[index];
                self.memory[index] = match (logic(0, 0), logic(1, 1)) {
                    (Some(1), Some(0)) => bits(1, 1),
                    (Some(0), Some(1)) => bits(0, 1),
                    (Some(1), Some(1)) => Signal::Conflict,
                    (Some(0), Some(0)) if held == Signal::Conflict => Signal::Unknown,
                    _ => held,
                };
                outputs.copy_from_slice(&if self.memory[index] == Signal::Conflict {
                    [bits(0, 1); 2]
                } else {
                    [self.memory[index], complement(self.memory[index])]
                });
            }
            Kind::SrFlipFlop | Kind::JkAsync => {
                let jk = node.kind == Kind::JkAsync;
                let clock = if jk { 2 } else { 1 };
                if rising_edge(&mut self.last_clock[index], logic(clock, clock as u8)) {
                    let j = if jk { 1 } else { 0 };
                    let k = if jk { 3 } else { 2 };
                    let held = self.memory[index];
                    self.memory[index] = match (logic(j, j as u8), logic(k, k as u8)) {
                        (Some(0), Some(0)) => held,
                        (Some(1), Some(0)) => bits(1, 1),
                        (Some(0), Some(1)) => bits(0, 1),
                        (Some(1), Some(1)) if jk => complement(held),
                        _ => Signal::Unknown,
                    };
                }
                let q = if jk {
                    let override_value = match (logic(0, 0), logic(4, 4)) {
                        (Some(1), _) => Some(bits(1, 1)),
                        (Some(0), Some(1)) => Some(bits(0, 1)),
                        (Some(0), Some(0)) => Some(self.memory[index]),
                        _ => None,
                    };
                    if let Some(value) = override_value {
                        self.memory[index] = value;
                    }
                    override_value.unwrap_or(Signal::Unknown)
                } else {
                    self.memory[index]
                };
                outputs.copy_from_slice(&[q, complement(q)]);
            }
            Kind::JkFlipFlop | Kind::TFlipFlop => {
                let jk = node.kind == Kind::JkFlipFlop;
                let clock_pin = usize::from(jk || node.with_enable);
                if rising_edge(&mut self.last_clock[index], logic(clock_pin, 1)) {
                    let signals = if jk {
                        (logic(0, 0), logic(2, 2))
                    } else {
                        let enable = if node.with_enable {
                            logic(0, 0)
                        } else {
                            Some(1)
                        };
                        (enable, enable)
                    };
                    let held = self.memory[index];
                    self.memory[index] = match signals {
                        (Some(0), Some(0)) => held,
                        (Some(1), Some(0)) => bits(1, 1),
                        (Some(0), Some(1)) => bits(0, 1),
                        (Some(1), Some(1)) => complement(held),
                        _ => Signal::Unknown,
                    };
                }
                outputs.copy_from_slice(&[self.memory[index], complement(self.memory[index])]);
            }
            Kind::ShiftRegister => {
                if rising_edge(&mut self.last_clock[index], known(1)) {
                    self.memory[index] = match (known(3), known(2), known(0), self.memory[index]) {
                        (Some(1), _, _, _) => bits(0, node.bits),
                        (Some(0), Some(0), _, held) => held,
                        (Some(0), Some(1), Some(serial), Signal::Bits(value, _)) => {
                            bits((value << 1) | serial, node.bits)
                        }
                        _ => Signal::Unknown,
                    };
                }
                outputs[0] = self.memory[index];
            }
            Kind::PinPriorityEncoder => {
                let mut index = None;
                let mut unknown = false;
                for pin in (0..values.len()).rev() {
                    match known(pin) {
                        Some(1) => {
                            index = Some(pin);
                            break;
                        }
                        Some(0) => {}
                        _ => unknown = true,
                    }
                }
                outputs[0] = if unknown {
                    Signal::Unknown
                } else {
                    bits(index.unwrap_or(0) as u64, node.selector_bits)
                };
                outputs[1] = match (index, unknown) {
                    (Some(_), _) => bits(1, 1),
                    (None, false) => bits(0, 1),
                    (None, true) => Signal::Unknown,
                };
            }
            Kind::DigitalDivide => {
                if let Some((a, b)) = known(0).zip(known(1)) {
                    let (q, r) = if node.signed {
                        let a = i128::from(signed(a, node.bits));
                        let b = if b == 0 {
                            1
                        } else {
                            i128::from(signed(b, node.bits))
                        };
                        let (q, r) = if node.remainder_positive {
                            (a.div_euclid(b), a.rem_euclid(b))
                        } else {
                            (a / b, a % b)
                        };
                        (q as u64, r as u64)
                    } else {
                        let b = b.max(1);
                        (a / b, a % b)
                    };
                    outputs.copy_from_slice(&[bits(q, node.bits), bits(r, node.bits)]);
                } else {
                    outputs.fill(Signal::Unknown);
                }
            }
            Kind::PriorityEncoder => {
                let width = node.priority_width();
                match (known(1), known(0)) {
                    (Some(0), _) | (Some(1), Some(0)) => {
                        outputs.copy_from_slice(&[bits(0, width), bits(0, 1)]);
                    }
                    (Some(1), Some(data)) => {
                        outputs
                            .copy_from_slice(&[bits(u64::from(data.ilog2()), width), bits(1, 1)]);
                    }
                    _ => outputs.fill(Signal::Unknown),
                }
            }
            Kind::Divide => {
                let divisor = known(1);
                outputs[2] = divisor.map_or(Signal::Unknown, |d| bits(u64::from(d == 0), 1));
                if let (Some(a), Some(b)) = (known(0), divisor.filter(|&b| b != 0)) {
                    outputs[0] = bits(a / b, node.bits);
                    outputs[1] = bits(a % b, node.bits);
                } else {
                    outputs[..2].fill(Signal::Unknown);
                }
            }
            Kind::Sram => {
                let controls = [known(2), known(3), known(4)];
                let address = known(0).map(|value| value as usize);
                let written = self.sram_writes.entry(index).or_default().update(
                    controls,
                    address,
                    sampled(1),
                );
                if let Some((address, data)) = written {
                    let bank =
                        &mut Arc::make_mut(&mut self.view.banks)[self.bank_slots[index] as usize];
                    Arc::make_mut(bank).write(address, data);
                }
                outputs[0] = match controls {
                    [Some(1), _, _] | [_, Some(1), _] | [_, _, Some(0)] => Signal::Z,
                    [Some(0), Some(0), Some(1)] => address.map_or(Signal::Unknown, |address| {
                        self.view.banks[self.bank_slots[index] as usize].get(address)
                    }),
                    _ => Signal::Unknown,
                };
            }
            Kind::BusTransceiver => {
                let nets = &self.view.nets;
                let terminal = |bit: usize| nets[values[2 + bit]];
                let (bus, terminals) =
                    bus_transceiver(known(0), node.bits, nets[values[1]], terminal);
                outputs[0] = bus.signal(node.bits);
                for (bit, output) in outputs[1..].iter_mut().enumerate() {
                    *output = terminals.lane(bit).signal(1);
                }
            }
            Kind::Eeprom => {
                let state = (&mut self.memory[index], &mut self.last_clock[index]);
                let slot = self.bank_slots[index] as usize;
                let nets = &self.view.nets;
                let known = |pin: usize| nets[values[pin]].known();
                outputs[0] = eeprom(node, known, state, &mut self.view.banks, slot);
            }
            kind if let Some(layout) = ram::layout(kind) => {
                let state = (&mut self.memory[index], &mut self.last_clock[index]);
                let slot = self.bank_slots[index] as usize;
                let (nets, widths) = (&self.view.nets, &self.view.connections.widths);
                let known = |pin: usize| nets[values[pin]].known();
                let read = |pin: usize| nets[values[pin]].signal(widths[values[pin]]);
                let banks = &mut self.view.banks;
                ram(node, layout, (known, read), state, banks, slot, outputs);
            }
            Kind::RegisterBank => {
                if rising_edge(&mut self.last_clock[index], known(3))
                    && let (Some(1), Some(address)) = (known(1), known(2))
                {
                    let address = address as usize;
                    let value = sampled(0);
                    let words = &self.view.banks[self.bank_slots[index] as usize];
                    if words.get(address) != value || words.last_write != Some(address) {
                        let words = &mut Arc::make_mut(&mut self.view.banks)
                            [self.bank_slots[index] as usize];
                        Arc::make_mut(words).write(address, value);
                    }
                }
                let words = &self.view.banks[self.bank_slots[index] as usize];
                for (port, output) in outputs.iter_mut().enumerate() {
                    *output = known(4 + port)
                        .map_or(Signal::Unknown, |address| words.get(address as usize));
                }
            }
            Kind::DffAsync => {
                let (memory, last_clock) = (&mut self.memory[index], &mut self.last_clock[index]);
                let q = flip_flop_async(node.async_invert, node.bits, known, memory, last_clock);
                outputs[0] = level(q, node.bits);
                outputs[1] = level(q.map(|value| !value), node.bits);
            }
            Kind::Dff | Kind::Register => {
                if let Some(clock) = logic(1, 1) {
                    if clock == 1 && !self.last_clock[index] {
                        let enable = if node.kind == Kind::Dff {
                            Some(1)
                        } else {
                            known(2)
                        };
                        self.memory[index] = match enable {
                            Some(1) => {
                                known(0).map_or(Signal::Unknown, |value| bits(value, node.bits))
                            }
                            Some(_) => self.memory[index],
                            None => Signal::Unknown,
                        };
                    }
                    self.last_clock[index] = clock == 1;
                }
                let q = self.memory[index];
                outputs[0] = q;
                if node.kind == Kind::Dff {
                    outputs[1] = match q {
                        Signal::Bits(value, width) => bits(!value, width),
                        _ => Signal::Unknown,
                    };
                }
            }
            Kind::Counter | Kind::CounterPreset => {
                let down = if node.kind == Kind::CounterPreset {
                    known(2)
                } else {
                    Some(0)
                };
                if let Some(clock) = logic(1, 1) {
                    if clock == 1 && !self.last_clock[index] {
                        self.memory[index] = count_next(node, self.memory[index], down, known);
                    }
                    self.last_clock[index] = clock == 1;
                }
                let count = self.memory[index];
                outputs[0] = count;
                outputs[1] = match (known(0), down, count) {
                    (Some(0), _, _) => bits(0, 1),
                    (Some(1), Some(direction), Signal::Bits(value, _)) => bits(
                        u64::from(
                            value
                                == if direction == 1 {
                                    0
                                } else {
                                    node.count_limit()
                                },
                        ),
                        1,
                    ),
                    _ => Signal::Unknown,
                };
            }
            Kind::Multiply | Kind::Compare => {
                if let (Some(a), Some(b)) = (known(0), known(1)) {
                    if node.kind == Kind::Multiply {
                        let product = if node.signed {
                            signed(a, node.bits).wrapping_mul(signed(b, node.bits)) as u64
                        } else {
                            a.wrapping_mul(b)
                        };
                        outputs[0] = bits(product, node.bits * 2);
                    } else {
                        let order = if node.signed {
                            signed(a, node.bits).cmp(&signed(b, node.bits))
                        } else {
                            a.cmp(&b)
                        };
                        outputs.copy_from_slice(&[
                            bits(u64::from(order.is_gt()), 1),
                            bits(u64::from(order.is_eq()), 1),
                            bits(u64::from(order.is_lt()), 1),
                        ]);
                    }
                } else {
                    outputs.fill(Signal::Unknown);
                }
            }
            Kind::Negate | Kind::BitCount | Kind::BitExtend => {
                outputs[0] = known(0).map_or(Signal::Unknown, |value| match node.kind {
                    Kind::Negate => bits(value.wrapping_neg(), node.bits),
                    Kind::BitCount => bits(u64::from(value.count_ones()), node.count_width()),
                    _ => bits(signed(value, node.bits) as u64, node.output_bits),
                });
            }
            Kind::BitSelect => {
                outputs[0] = known(0)
                    .zip(known(1))
                    .filter(|&(_, index)| index < u64::BITS.into())
                    .map_or(Signal::Unknown, |(value, index)| bits(value >> index, 1));
            }
            Kind::Shift => {
                outputs[0] = known(0)
                    .zip(known(1))
                    .map_or(Signal::Unknown, |(data, amount)| {
                        bits(shift_word(node, data, amount), node.bits)
                    });
            }
            Kind::Rom | Kind::RomDual | Kind::LookupTable => {
                if node.kind == Kind::LookupTable {
                    let address = (0..usize::from(node.address_bits))
                        .try_fold(0, |address, pin| {
                            known(pin).map(|input| address | (input << pin))
                        });
                    outputs[0] = address.map_or(Signal::Unknown, |address| rom_word(node, address));
                } else {
                    for (port, output) in outputs.iter_mut().enumerate() {
                        *output = rom_port(node, |pin| known(2 * port + pin));
                    }
                }
            }
            Kind::SdCard => {
                let [clock, mosi, select] = [known(0), known(1), known(2)];
                outputs[0] = self.sd_card_output(index, entry, clock, mosi, select);
            }
            Kind::Mos6502 => {
                let control = std::array::from_fn(known);
                let trace = self
                    .instructions
                    .as_mut()
                    .filter(|(cpu, _)| *cpu == index)
                    .map(|(_, trace)| trace);
                outputs.copy_from_slice(&self.cpus.entry(index).or_default().cycle(
                    control,
                    read(6),
                    trace,
                ));
            }
            Kind::Driver => {
                outputs[0] = match known(1) {
                    Some(select) if (select == 1) != node.active_low_driver() => match read(0) {
                        Signal::Bits(value, width) if node.invert_output => bits(!value, width),
                        Signal::PartialBus {
                            value,
                            driven,
                            width,
                        } if node.invert_output => Signal::from_driven_lanes(!value, driven, width),
                        signal => signal,
                    },
                    Some(_) => Signal::Z,
                    None => Signal::Unknown,
                };
            }
            Kind::Splitter => {
                let ports = node.splitter.as_ref().unwrap().ports.as_ref().unwrap();
                let inputs = ports.inputs.iter().enumerate();
                split(
                    inputs.map(|(pin, &range)| (range, read(pin))),
                    &ports.outputs,
                    outputs,
                );
            }
            Kind::Mux => outputs[0] = level(mux(node.bits, known), node.bits),
            Kind::Decoder => {
                if let Some(selected) = known(0) {
                    for (index, output) in outputs.iter_mut().enumerate() {
                        *output = bits(u64::from(index as u64 == selected), 1);
                    }
                } else {
                    outputs.fill(Signal::Unknown);
                }
            }
            Kind::Demux => {
                if let Some(selector) = known(0) {
                    outputs.fill(bits(node.initial, node.bits));
                    outputs[selector as usize] =
                        known(1).map_or(Signal::Unknown, |v| bits(v, node.bits));
                } else {
                    outputs.fill(Signal::Unknown);
                }
            }
            Kind::Add | Kind::Subtract => {
                let result = add_or_subtract(node.kind == Kind::Add, node.bits, known);
                outputs[0] = level(result.map(|(value, _)| value), node.bits);
                outputs[1] = level(result.map(|(_, overflow)| overflow), 1);
            }
            Kind::Input | Kind::DipSwitch | Kind::Clock => outputs[0] = self.view.sources[index],
            Kind::Terminal => outputs[0] = self.view.sources[index],
            Kind::DigitKeypad => {
                let Signal::Bits(keys, _) = self.view.sources[index] else {
                    outputs.fill(Signal::Unknown);
                    return;
                };
                match node.keypad_mode {
                    KeypadMode::Bus => outputs[0] = bits(keys, KEY_BITS),
                    KeypadMode::Tone => {
                        outputs[0] = bits(u64::from(self.memory[index] == bits(1, 1)), 1)
                    }
                }
            }
            Kind::Keyboard => {
                let Signal::Bits(keys, _) = self.view.sources[index] else {
                    outputs.fill(Signal::Unknown);
                    return;
                };
                match node.terminal.keyboard_mode {
                    KeyboardMode::Uart => outputs[0] = bits(keys, 1),
                    KeyboardMode::Ps2 => {
                        outputs.copy_from_slice(&[bits(keys, 1), bits(keys >> 1, 1)]);
                    }
                    KeyboardMode::Matrix => {
                        let mut rows = 0u8;
                        let mut columns = 0u8;
                        for (row, held) in keys.to_le_bytes().into_iter().enumerate() {
                            if held != 0 {
                                rows |= 1 << row;
                                columns |= held;
                            }
                        }
                        outputs.copy_from_slice(&[
                            bits(u64::from(!columns), 8),
                            bits(u64::from(!rows), 8),
                        ]);
                    }
                }
            }
            Kind::Constant => outputs[0] = bits(node.initial, node.bits),
            Kind::Ground => outputs[0] = bits(0, node.bits),
            Kind::Power => outputs[0] = bits(u64::MAX, node.bits),
            Kind::And | Kind::Nand | Kind::Or | Kind::Nor | Kind::Not | Kind::Xor | Kind::Xnor => {
                let inputs = values.iter().map(|&net| self.view.nets[net].known());
                let value = inverting_gate(node.kind, node.bits, node.async_invert, inputs);
                outputs[0] = level(value, node.bits);
            }
            _ => {}
        }
    }

    #[cold]
    fn sd_card_output(
        &mut self,
        index: usize,
        entry: &ExpandedNode,
        clock: Option<u64>,
        mosi: Option<u64>,
        select: Option<u64>,
    ) -> Signal {
        let node = &entry.node;
        let Some(open) = self.view.mounted_sd_images.get(&node.sd_card.image) else {
            return Signal::Z;
        };
        let card = self
            .sd_cards
            .entry(index)
            .or_insert_with(|| Card::new(Arc::clone(open)));
        let miso = card.update(
            &node.sd_card,
            select == Some(0),
            clock.map(|bit| bit != 0),
            mosi.map(|bit| bit != 0),
        );
        let key = entry.scoped_index();
        if self.view.sd_errors.get(&key) != card.error() {
            let errors = Arc::make_mut(&mut self.view.sd_errors);
            if let Some(error) = card.error() {
                errors.insert(key, Arc::clone(error));
            } else {
                errors.remove(&key);
            }
        }
        miso.map_or(Signal::Z, |high| bits(u64::from(high), 1))
    }
}

impl SignalView {
    pub fn sd_image_mounted(&self, image: &str) -> bool {
        self.mounted_sd_images.contains_key(image)
    }

    pub fn sd_card_error(&self, scope: usize, index: usize) -> Option<&str> {
        let index = if scope == ROOT_SCOPE {
            self.root_index(index)?
        } else {
            index
        };
        self.sd_errors.get(&(scope, index)).map(AsRef::as_ref)
    }

    pub fn terminal(&self, scope: usize, index: usize) -> Option<&TerminalView> {
        let index = if scope == ROOT_SCOPE {
            self.root_index(index)?
        } else {
            index
        };
        self.terminals.get(&(scope, index))
    }
    pub fn matrix_pixels(&self, scope: usize, index: usize) -> Option<&Arc<Vec<u32>>> {
        let index = if scope == ROOT_SCOPE {
            self.root_index(index)?
        } else {
            index
        };
        let frame = self.matrices.get(&(scope, index))?;
        (frame.visible && !frame.pixels.is_empty()).then_some(&frame.pixels)
    }

    pub fn remove_root_node(&mut self, index: usize, previous_count: usize) {
        self.root_nodes
            .get_or_insert_with(|| (0..previous_count).collect())
            .remove(index);
    }

    fn root_index(&self, index: usize) -> Option<usize> {
        match &self.root_nodes {
            Some(nodes) => nodes.get(index).copied(),
            None => Some(index),
        }
    }

    pub fn register_words(&self, scope: usize, node: usize) -> Option<&RegisterWords> {
        let node = if scope == ROOT_SCOPE {
            self.root_index(node)?
        } else {
            node
        };
        let slot = self.bank_slot((scope, node))?;
        Some(&*self.banks[slot])
    }

    pub fn source_value(&self, index: usize) -> Signal {
        self.root_index(index)
            .and_then(|index| self.sources.get(index))
            .copied()
            .unwrap_or(Signal::Z)
    }
    /// Reads the held key in expected O(1) time and O(1) space.
    pub fn tone_key_value(&self, scope: usize, node: usize) -> Signal {
        let value = self.tone_keys.get(&(scope, node)).map_or(0, |&key| 1 << key);
        Signal::Bits(value, KEY_BITS)
    }

    pub fn scope(&self, instance: &[usize]) -> Option<usize> {
        if let Some((&root, _)) = instance.split_first() {
            let previous = self.root_index(root)?;
            if previous != root {
                let mut path = instance.to_vec();
                path[0] = previous;
                return self.scopes.get(&path).copied();
            }
        }
        self.scopes.get(instance).copied()
    }

    pub fn at(&self, point: Point) -> Signal {
        self.scoped_at(ROOT_SCOPE, point)
    }

    pub fn scoped_at(&self, scope: usize, point: Point) -> Signal {
        self.read_net(scope, point)
            .map_or(Signal::Z, |net| net.signal())
    }

    pub fn width_at(&self, point: Point) -> Option<u8> {
        self.scoped_width(ROOT_SCOPE, point)
    }

    /// One representative point per net in a scope, in row order.
    /// For P scanned topology slots and V visible nets, expected time is
    /// O(P + V log(V + 1)) with O(V) scratch and returned space.
    pub fn scope_net_points(&self, scope: usize) -> Vec<Point> {
        let order = |point: Point| (point.1, point.0);
        let mut locations = HashMap::new();
        for (&(owner, point), &net) in &self.connections.topology.points {
            if owner == scope {
                locations
                    .entry(net)
                    .and_modify(|first| {
                        if order(point) < order(*first) {
                            *first = point;
                        }
                    })
                    .or_insert(point);
            }
        }
        let mut points: Vec<_> = locations.into_values().collect();
        points.sort_unstable_by_key(|&point| order(point));
        points
    }

    pub fn scoped_width(&self, scope: usize, point: Point) -> Option<u8> {
        self.read_net(scope, point)?.width()
    }

    pub fn scoped_net(&self, scope: usize, point: Point) -> Option<usize> {
        self.connections
            .topology
            .points
            .get(&(scope, point))
            .copied()
    }

    pub fn read_net(&self, scope: usize, point: Point) -> Option<NetReading<'_>> {
        Some(NetReading {
            view: self,
            index: self.scoped_net(scope, point)?,
        })
    }

    /// Finds each conflicting root net's first point in row order.
    pub fn visible_conflict_points(&self) -> Vec<Point> {
        self.scoped_conflict_points(ROOT_SCOPE)
    }

    /// Finds each conflicting net's first point inside the requested scope.
    /// For P scanned topology slots, V points in this scope, C conflicts,
    /// and T time to read a net signal, expected time is
    /// O(P + V * T + C log(C + 1)), using O(C) scratch and returned space.
    pub fn scoped_conflict_points(&self, scope: usize) -> Vec<Point> {
        let position = |point: Point| (point.1, point.0);
        let mut locations = HashMap::new();
        for (&(owner, point), &net) in &self.connections.topology.points {
            if owner == scope && self.net(net) == Signal::Conflict {
                locations
                    .entry(net)
                    .and_modify(|first| {
                        if position(point) < position(*first) {
                            *first = point;
                        }
                    })
                    .or_insert(point);
            }
        }
        let mut points: Vec<_> = locations.into_values().collect();
        points.sort_unstable_by_key(|point| position(*point));
        points
    }

    pub fn issue_at(&self, point: Point) -> Option<&'static str> {
        self.scoped_issue(ROOT_SCOPE, point)
    }

    pub fn scoped_issue(&self, scope: usize, point: Point) -> Option<&'static str> {
        self.read_net(scope, point)?.issue()
    }

    pub fn read_node(&self, index: usize, node: &Node) -> Signal {
        self.sample_target(self.node_target(index, node))
    }

    pub fn node_target(&self, index: usize, node: &Node) -> Option<SignalTarget> {
        let index = self.root_index(index)?;
        if node.kind.live_source() && node.bidirectional != Some(true) {
            Some(SignalTarget::Source(index))
        } else {
            self.connections
                .topology
                .pins
                .get(index)?
                .primary_net
                .map(SignalTarget::Net)
        }
    }

    pub fn sample_target(&self, target: Option<SignalTarget>) -> Signal {
        match target {
            Some(SignalTarget::Source(index)) => {
                self.sources.get(index).copied().unwrap_or(Signal::Z)
            }
            Some(SignalTarget::Net(index)) => self.net(index),
            None => Signal::Z,
        }
    }
    pub fn conflicts(&self) -> usize {
        (0..self.nets.len())
            .filter(|&net| self.net(net) == Signal::Conflict)
            .count()
    }
}

// The parts below are also evaluated by the schedulers directly, without
// the general evaluator. `known` returns the value of an input whose every
// lane carries one. A result is `None` when it is unknown, and fits in the
// width of its output otherwise.

/// The signal of a result of one of these parts.
#[inline(always)]
fn level(value: Option<u64>, width: u8) -> Signal {
    value.map_or(Signal::Unknown, |value| bits(value, width))
}

#[inline(always)]
fn mux(width: u8, known: impl Fn(usize) -> Option<u64>) -> Option<u64> {
    known(0)
        .and_then(|selector| known(1 + selector as usize))
        .map(|value| value & mask(width))
}

/// The sum or difference, and the carry or borrow.
#[inline(always)]
fn add_or_subtract(
    add: bool,
    width: u8,
    known: impl Fn(usize) -> Option<u64>,
) -> Option<(u64, u64)> {
    let (a, b, carry) = (known(0)?, known(1)?, known(2)?);
    let all = mask(width);
    let (result, overflow) = if add {
        let (sum, first_carry) = a.overflowing_add(b);
        let (sum, second_carry) = sum.overflowing_add(carry);
        (sum, first_carry | second_carry | (sum & !all != 0))
    } else {
        let (difference, first_borrow) = a.overflowing_sub(b);
        let (difference, second_borrow) = difference.overflowing_sub(carry);
        (difference, first_borrow | second_borrow)
    };
    Some((result & all, u64::from(overflow)))
}

/// A gate whose inputs in `inverted` pass through an inverter first.
#[inline(always)]
fn inverting_gate(
    kind: Kind,
    width: u8,
    inverted: u64,
    inputs: impl Iterator<Item = Option<u64>>,
) -> Option<u64> {
    let all = mask(width);
    gate(
        kind,
        width,
        inputs.enumerate().map(|(pin, value)| {
            if inverted & (1 << pin) != 0 {
                value.map(|value| !value & all)
            } else {
                value
            }
        }),
    )
}

/// A bus transceiver, which passes each lane on from the bus to its
/// terminals when `direction` is 1 and back when it is 0. The result is the
/// lanes that it drives on the bus and on the terminals, with the terminal
/// of lane `i` in lane `i`.
#[inline(always)]
fn bus_transceiver(
    direction: Option<u64>,
    width: u8,
    bus: Lanes,
    terminal: impl Fn(usize) -> Lanes,
) -> (Lanes, Lanes) {
    let all = mask(width);
    match direction {
        Some(1) => (Lanes::floating(all), bus.within(all)),
        Some(0) => (Lanes::gather(width, terminal), Lanes::floating(all)),
        _ => (Lanes::unknown(all), Lanes::unknown(all)),
    }
}

#[inline(always)]
fn rom_port(node: &Node, input: impl Fn(usize) -> Option<u64>) -> Signal {
    match input(1) {
        Some(0) => Signal::Z,
        Some(1) => input(0).map_or(Signal::Unknown, |address| rom_word(node, address)),
        _ => Signal::Unknown,
    }
}

fn rom_word(node: &Node, address: u64) -> Signal {
    let word = node
        .rom
        .as_ref()
        .map_or(0, |image| image.word(address as u32));
    bits(word, node.bits)
}

/// A RAM with the pins of `layout`. `known` and `read` return the value and
/// the signal of an input. The state is the registered output of a block RAM
/// and the last level of the clock.
#[inline(always)]
fn ram(
    node: &Node,
    layout: &ram::RamLayout,
    (known, read): (impl Fn(usize) -> Option<u64>, impl Fn(usize) -> Signal),
    (registered, last_clock): (&mut Signal, &mut bool),
    banks: &mut Arc<Vec<Arc<RegisterWords>>>,
    slot: usize,
    outputs: &mut [Signal],
) {
    let kind = node.kind;
    let pins = layout.inputs;
    let control = |pin: u8| {
        let inverted = kind == Kind::RamSelected && node.async_invert & (1 << pin) != 0;
        known(usize::from(pin)).map(|value| value ^ u64::from(inverted))
    };
    let address = known(usize::from(pins.address)).map(|value| {
        let inverted = kind == Kind::RamSelected && node.async_invert & (1 << pins.address) != 0;
        (value ^ if inverted { mask(node.address_bits) } else { 0 }) as usize
    });
    let selected = pins.select.map_or(Some(1), control);
    let edge = (pins.clock).is_none_or(|pin| rising_edge(last_clock, known(usize::from(pin))));
    if kind == Kind::RamBlock && edge {
        *registered = address.map_or(Signal::Unknown, |address| banks[slot].get(address));
    }
    if edge
        && selected == Some(1)
        && control(pins.write_enable) == Some(1)
        && let Some(address) = address
        && (!layout.shared_bus || outputs[0] == Signal::Z)
    {
        // A partially driven byte keeps its driven lanes. A shared bus
        // may also be momentarily released as its direction changes.
        let data = match read(usize::from(pins.data)) {
            Signal::Bits(value, _) | Signal::PartialBus { value, .. } => {
                Some(bits(value, node.bits))
            }
            _ if kind == Kind::RamSelected => None,
            _ => Some(Signal::Unknown),
        };
        let words = &banks[slot];
        if let Some(data) = data
            && (words.get(address) != data || words.last_write != Some(address))
        {
            let bank = &mut Arc::make_mut(banks)[slot];
            Arc::make_mut(bank).write(address, data);
        }
    }
    let words = &banks[slot];
    let read_enabled = pins.read_enable.map_or(Some(1), control);
    outputs[0] = if kind == Kind::RamBlock {
        *registered
    } else {
        match (selected, read_enabled, control(pins.write_enable)) {
            (Some(0), _, _) | (_, Some(0), _) => Signal::Z,
            (_, _, Some(1)) if kind == Kind::RamSelected => Signal::Z,
            (Some(1), Some(1), Some(0)) if kind == Kind::RamSelected => {
                address.map_or(Signal::Unknown, |address| words.get(address))
            }
            (Some(1), Some(1), _) if kind != Kind::RamSelected => {
                address.map_or(Signal::Unknown, |address| words.get(address))
            }
            _ => Signal::Unknown,
        }
    };
    if let Some(second_address) = pins.second_address {
        outputs[1] = known(usize::from(second_address))
            .map_or(Signal::Unknown, |address| words.get(address as usize));
    }
}

/// An EEPROM. `state` is the address that the current write latched and
/// whether a write is under way. The result is the data output.
#[inline(always)]
fn eeprom(
    node: &Node,
    known: impl Fn(usize) -> Option<u64>,
    (latched, was_writing): (&mut Signal, &mut bool),
    banks: &mut Arc<Vec<Arc<RegisterWords>>>,
    slot: usize,
) -> Signal {
    let pins = ram::layout(Kind::Eeprom).unwrap().inputs;
    let inverted = |pin: u8| node.async_invert & (1 << pin) != 0;
    let address = known(usize::from(pins.address)).map(|value| {
        value
            ^ if inverted(pins.address) {
                mask(node.address_bits)
            } else {
                0
            }
    });
    let control = |pin: u8| known(usize::from(pin)).map(|value| value ^ u64::from(inverted(pin)));
    let (cs, we, oe) = (
        control(pins.select.unwrap()),
        control(pins.write_enable),
        control(pins.read_enable.unwrap()),
    );
    let writing = cs == Some(1) && we == Some(1);
    let ending = std::mem::replace(was_writing, writing);
    if writing && !ending {
        *latched = address.map_or(Signal::Unknown, |value| bits(value, node.address_bits));
    }
    if ending
        && (cs == Some(0) || we == Some(0))
        && let Signal::Bits(latched, _) = *latched
        && let Some(data) = known(usize::from(pins.data))
    {
        let bank = &mut Arc::make_mut(banks)[slot];
        Arc::make_mut(bank).write(latched as usize, bits(data, node.bits));
    }
    match (cs, we, oe) {
        (Some(1), Some(0), Some(1)) => {
            address.map_or(Signal::Unknown, |value| banks[slot].get(value as usize))
        }
        (Some(0), _, _) | (_, Some(1), _) | (_, _, Some(0)) => Signal::Z,
        _ => Signal::Unknown,
    }
}

/// A D flip-flop with set on pin 0, data on 1, clock on 2 and clear on 3.
/// The result is Q.
#[inline(always)]
fn flip_flop_async(
    inverted: u64,
    width: u8,
    known: impl Fn(usize) -> Option<u64>,
    memory: &mut Signal,
    last_clock: &mut bool,
) -> Option<u64> {
    let input = |i: usize| {
        known(i).map(|value| {
            if inverted & (1 << i) == 0 {
                value
            } else {
                value ^ mask(if i == 1 { width } else { 1 })
            }
        })
    };
    if let Some(clock) = input(2) {
        if clock == 1 && !*last_clock {
            *memory = input(1).map_or(Signal::Unknown, |value| bits(value, width));
        }
        *last_clock = clock == 1;
    }
    let q = match (input(0), input(3)) {
        (Some(1), _) => Some(bits(u64::MAX, width)),
        (Some(0), Some(1)) => Some(bits(0, width)),
        (Some(0), Some(0)) => Some(*memory),
        _ => None,
    };
    if let Some(q) = q {
        *memory = q;
    }
    match q {
        Some(Signal::Bits(value, _)) => Some(value),
        _ => None,
    }
}

fn complement(signal: Signal) -> Signal {
    match signal {
        Signal::Bits(value, width) => bits(!value, width),
        _ => Signal::Unknown,
    }
}

fn rising_edge(last_high: &mut bool, clock: Option<u64>) -> bool {
    clock.is_some_and(|value| {
        let high = value == 1;
        let previous = std::mem::replace(last_high, high);
        high && !previous
    })
}

fn drive(net: &mut Signal, value: Signal) {
    if value == Signal::Z {
        return;
    }
    *net = match (*net, value) {
        (Signal::Z, value) => value,
        (Signal::Conflict, _) | (_, Signal::Conflict) => Signal::Conflict,
        (Signal::Unknown, _) | (_, Signal::Unknown) => Signal::Unknown,
        (old, current) if old == current => old,
        (old, current) => match old.driven_lanes().zip(current.driven_lanes()) {
            Some((a, b))
                if a.width == b.width && (a.value ^ b.value) & a.driven & b.driven == 0 =>
            {
                Signal::from_driven_lanes(a.value | b.value, a.driven | b.driven, a.width)
            }
            _ => Signal::Conflict,
        },
    };
}

#[derive(Clone, Copy)]
enum GateFold {
    And,
    Or,
    Xor,
}

impl GateFold {
    fn of(kind: Kind) -> Self {
        match kind {
            Kind::And | Kind::Nand => Self::And,
            Kind::Or | Kind::Nor => Self::Or,
            _ => Self::Xor,
        }
    }

    fn combine(self, left: u64, right: u64) -> u64 {
        match self {
            Self::And => left & right,
            Self::Or => left | right,
            Self::Xor => left ^ right,
        }
    }

    fn with_indeterminate_input(self, known: u64, mask: u64) -> Option<u64> {
        match self {
            Self::And if known & mask == 0 => Some(0),
            Self::Or if known == mask => Some(mask),
            _ => None,
        }
    }

    #[inline(always)]
    fn binary(self, left: Option<u64>, right: Option<u64>, mask: u64) -> Option<u64> {
        match (left, right) {
            (Some(left), Some(right)) => Some(self.combine(left, right)),
            (Some(known), None) | (None, Some(known)) => self.with_indeterminate_input(known, mask),
            (None, None) => None,
        }
    }
}

/// A gate over inputs that are `None` unless every lane carries a value.
fn gate(kind: Kind, width: u8, values: impl Iterator<Item = Option<u64>>) -> Option<u64> {
    let all = mask(width);
    let and = matches!(kind, Kind::And | Kind::Nand);
    let or = matches!(kind, Kind::Or | Kind::Nor);
    let mut result = if and { all } else { 0 };
    let mut uncertain = false;
    for value in values {
        if let Some(value) = value {
            if and {
                result &= value;
            } else if or {
                result |= value;
            } else {
                result ^= value;
            }
        } else {
            uncertain = true;
        }
    }
    if uncertain && !(and && result == 0 || or && result == all) {
        return None;
    }
    Some(if kind.inverted() { !result } else { result } & all)
}

pub struct TruthTable {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub rows: Vec<(Vec<Signal>, Vec<Signal>)>,
    display_chars: OnceLock<Vec<usize>>,
}

impl TruthTable {
    pub fn analyze(circuit: &Circuit) -> Result<Self, &'static str> {
        Self::validate(circuit)?;
        let inputs: Vec<_> = circuit
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| matches!(n.kind, Kind::Input | Kind::DipSwitch))
            .collect();
        let outputs: Vec<_> = circuit
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.kind.sink())
            .collect();
        Self::analyze_terminals(circuit, &inputs, &outputs)
    }

    /// Analyzes the public interface of a definition using the instance's parameter values.
    /// Selecting P ports takes O(P) time and space. For N local nodes, K overrides,
    /// and C bytes in the local circuit's owned data, applying overrides adds
    /// O(C + N log(K + 1)) time and O(C) space for the circuit copy.
    pub fn analyze_module(
        module: &Module,
        overrides: Option<&BTreeMap<u64, u64>>,
    ) -> Result<Self, &'static str> {
        Self::validate(&module.circuit)?;
        let mut circuit = Cow::Borrowed(&module.circuit);
        if let Some(overrides) = overrides.filter(|values| !values.is_empty()) {
            for node in &mut circuit.to_mut().nodes {
                if let Some(value) = node.parameter_id().and_then(|id| overrides.get(&id)) {
                    node.initial = *value;
                }
            }
        }
        let mut inputs = Vec::new();
        let mut outputs = Vec::new();
        for port in &module.ports {
            let node = circuit
                .nodes
                .get(port.node)
                .ok_or("A public port is missing.")?;
            let columns = if port.output { &mut outputs } else { &mut inputs };
            columns.push((port.node, node));
        }
        Self::analyze_terminals(&circuit, &inputs, &outputs)
    }

    fn validate(circuit: &Circuit) -> Result<(), &'static str> {
        if circuit.unsupported() > 0 {
            return Err("Remove unsupported parts to analyze this circuit.");
        }
        if circuit.has_sequential_parts() {
            return Err("Use the timing view to inspect this sequential circuit.");
        }
        Ok(())
    }

    /// For B input bits and C columns, evaluation takes O(2^B * (C + S)) time after
    /// simulator setup, where S bounds one settle. Rows occupy O(2^B * C) space.
    fn analyze_terminals(
        circuit: &Circuit,
        inputs: &[(usize, &Node)],
        outputs: &[(usize, &Node)],
    ) -> Result<Self, &'static str> {
        let bit_count: usize = inputs.iter().map(|(_, n)| usize::from(n.bits)).sum();
        if inputs.is_empty() || outputs.is_empty() {
            return Err("Add an input and an output to generate a table.");
        }
        if bit_count > 10 {
            return Err("The table supports up to 10 total input bits.");
        }
        let mut sim = Simulator::new(circuit);
        if sim.hierarchy_truncated {
            return Err("This circuit has too many nested parts to analyze.");
        }
        let mut rows = Vec::with_capacity(1 << bit_count);
        for combination in 0..1u64 << bit_count {
            let mut shift = bit_count;
            let input_values = inputs
                .iter()
                .map(|(i, node)| {
                    shift -= usize::from(node.bits);
                    let value = bits(combination >> shift, node.bits);
                    sim.set_source(*i, value);
                    value
                })
                .collect();
            sim.settle();
            rows.push((
                input_values,
                outputs.iter().map(|(i, n)| sim.read_node(*i, n)).collect(),
            ));
        }
        Ok(Self {
            inputs: inputs
                .iter()
                .map(|(_, n)| n.display_label().into())
                .collect(),
            outputs: outputs
                .iter()
                .map(|(_, n)| n.display_label().into())
                .collect(),
            rows,
            display_chars: OnceLock::new(),
        })
    }

    pub fn display_chars(&self) -> &[usize] {
        self.display_chars.get_or_init(|| {
            let mut widths = vec![1; self.inputs.len() + self.outputs.len()];
            for (inputs, outputs) in &self.rows {
                for (width, &signal) in widths.iter_mut().zip(inputs.iter().chain(outputs)) {
                    *width = (*width).max(truth_cell_chars(signal));
                }
            }
            widths
        })
    }
}

fn truth_cell_chars(signal: Signal) -> usize {
    match signal {
        Signal::Bits(value, 1) => value.checked_ilog10().map_or(1, |log| log as usize + 1),
        Signal::Bits(value, width) => {
            let bits = u32::from(width).max(u64::BITS - value.leading_zeros());
            2 + bits.div_ceil(4).max(1) as usize
        }
        Signal::PartialBus { width, .. } => 2 + usize::from(width),
        Signal::Z | Signal::Unknown | Signal::Conflict => 1,
    }
}

#[cfg(test)]
#[path = "sim/digital_ports_tests.rs"]
mod digital_ports_tests;
