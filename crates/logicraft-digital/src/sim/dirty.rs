use super::{
    GateFold, Kernel, Lanes, NetBias, NetDrivers, OSCILLATION_LIMIT, Piece, Signal, Simulator,
    execute::ExecutePlan, plan::Plan,
};
use crate::circuit::{Kind, OSCILLATION_GRACE, mask, ram};

/// Duplicate-free work scheduled for the next simulator pass.
#[derive(Default)]
pub(super) struct Pending {
    order: Vec<usize>,
    queued: Vec<u8>,
    generation: u8,
}

impl Pending {
    pub(super) fn new(slots: usize) -> Self {
        Self {
            order: Vec::new(),
            queued: vec![0; slots],
            generation: 1,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub(super) fn as_slice(&self) -> &[usize] {
        &self.order
    }

    #[inline(always)]
    pub(super) fn insert(&mut self, index: usize) {
        if std::mem::replace(&mut self.queued[index], self.generation) != self.generation {
            self.order.push(index);
        }
    }

    pub(super) fn reset(&mut self, indices: impl IntoIterator<Item = usize>) {
        self.clear();
        for index in indices {
            self.insert(index);
        }
    }

    #[inline(always)]
    pub(super) fn drain(&mut self) -> std::vec::Drain<'_, usize> {
        self.advance();
        self.order.drain(..)
    }

    #[inline(always)]
    fn clear(&mut self) {
        self.advance();
        self.order.clear();
    }

    #[inline(always)]
    fn advance(&mut self) {
        // All entries belong to the old pass, even when its drain is dropped early.
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.queued.fill(0);
            self.generation = 1;
        }
    }
}

/// A net while the scheduler is built.
pub(super) struct Net {
    pub(super) readers: Vec<usize>,
    pub(super) drivers: Vec<(usize, usize)>,
    bias: NetBias,
}

impl Net {
    pub(super) fn direct(&self) -> bool {
        self.bias.direct()
    }
}

/// How the value of a net follows from the component outputs.
#[derive(Clone, Copy)]
enum Source {
    /// The sole driver's lanes are the value. No pull or width conflict applies.
    Output(u32),
    Shared(u32),
    /// A splitter output is the sole driver. The wiring writes the lanes.
    Wired,
}

/// Where the pins and outputs of a node are in the flat tables.
#[derive(Clone, Copy)]
struct Part {
    // Both the output destinations and the driven lanes use this offset.
    outputs: u32,
    inputs: u32,
    output_count: u16,
    input_count: u16,
    op: Op,
    width: u8,
    inverted: u64,
}

/// How the scheduler evaluates a node.
#[derive(Clone, Copy)]
enum Op {
    /// Through the general evaluator.
    General,
    Source,
    Mux,
    Gate(Kind),
    BinaryGate(GateFold, bool),
    Add,
    Subtract,
    FlipFlopAsync,
    Transceiver(u32),
    Eeprom,
    Rom,
    Ram(u32),
}

impl Op {
    fn of(
        node: &crate::circuit::Node,
        inputs: usize,
        outputs: usize,
        transceiver: u32,
        ram_layouts: &mut Vec<&'static ram::RamLayout>,
    ) -> Self {
        if outputs == 0 || node.library_options_unsupported() {
            return Self::General;
        }
        match node.kind {
            Kind::Input | Kind::DipSwitch | Kind::Clock => Self::Source,
            Kind::Mux => Self::Mux,
            Kind::Add => Self::Add,
            Kind::Subtract => Self::Subtract,
            Kind::DffAsync => Self::FlipFlopAsync,
            Kind::BusTransceiver => Self::Transceiver(transceiver),
            Kind::Eeprom => Self::Eeprom,
            Kind::Rom | Kind::RomDual => Self::Rom,
            kind if Kind::GATES.contains(&kind) => {
                if inputs == 2 && node.async_invert == 0 && kind != Kind::Not {
                    Self::BinaryGate(GateFold::of(kind), kind.inverted())
                } else {
                    Self::Gate(kind)
                }
            }
            kind if let Some(layout) = ram::layout(kind) => {
                let index = ram_layouts.len() as u32;
                ram_layouts.push(layout);
                Self::Ram(index)
            }
            _ => Self::General,
        }
    }
}

/// Whether a change on this input alone can alter the component's outputs
/// or state. The other inputs are read only when a reacting input changes.
fn reacts_to(kind: Kind, pin: usize) -> bool {
    match kind {
        // The bus and interrupt inputs are sampled on the falling clock edge.
        Kind::Mos6502 => pin < 2,
        // Data and enable are sampled on the rising clock edge.
        Kind::Dff | Kind::Register => pin == 1,
        // Set, clock and clear act at once. Data is sampled on the rising edge.
        Kind::DffAsync => pin != 1,
        // Data is sampled when chip select or write enable ends a write.
        Kind::Eeprom => pin != usize::from(ram::layout(kind).unwrap().inputs.data),
        _ => true,
    }
}

/// A publication's readers in the shape chosen at topology build time.
#[derive(Clone, Copy)]
enum Readers {
    None,
    Plain(u32),
    PlainRange { start: u32, end: u32 },
    Gated(u32),
    Clocked(u32),
    Mixed(u32),
}

/// Consecutive plain, gated, and clocked readers in the shared reader table.
#[derive(Clone, Copy)]
struct ReaderRange {
    start: u32,
    gates: u32,
    clocks: u32,
    end: u32,
}

#[derive(Clone, Copy)]
struct Fan {
    readers: Readers,
    tap: u32,
}

const NO_TAP: u32 = u32::MAX;

/// The splitter outputs that take lanes from one net, as positions in the
/// joins and the readers.
#[derive(Clone, Copy, Default)]
struct Tap {
    joins: (u32, u32),
    kept: (u32, u32),
}

/// Lanes of one net that fill lanes of a net with no other driver.
#[derive(Clone, Copy)]
struct Join {
    piece: Piece,
    net: u32,
    // The position of the net's route in the wired routes.
    wired: u32,
}

/// Source lanes used by a splitter route that still needs resolution.
#[derive(Clone, Copy)]
struct KeptJoin {
    mask: u64,
    route: u32,
}

/// The work that a changed net schedules.
struct Fanout {
    // Where the readers of each net are in `readers`.
    fans: Vec<Fan>,
    ranges: Vec<ReaderRange>,
    // A component, one of its control nets and the value of the control at
    // which the component reads this net.
    gates: Vec<(u32, u32, u64)>,
    // A flip-flop that a net clocks is in the readers as twice its node,
    // plus the level of the net at which its clock is low.
    readers: Vec<u32>,
    taps: Vec<Tap>,
    joins: Vec<Join>,
    kept_joins: Vec<KeptJoin>,
    // The alias routes that a component reads, and their nets.
    wired: Vec<(u32, u32)>,
    // Word zero summarizes the nonempty words above the delta's local word.
    // Its low bit signals a change beyond the summary's range.
    changed_wired: Vec<u64>,
    // The routes that share their net with another driver or a pull
    // resistor, in wiring order.
    kept: Vec<u32>,
    // One bit for each kept route with a changed piece.
    changed_kept: Vec<u64>,
    pending: Pending,
    plan: Option<Plan>,
    execute: Option<ExecutePlan>,
}

impl Fanout {
    /// Schedules the components that read a changed net.
    #[inline(always)]
    fn schedule(&mut self, sim: &mut Simulator, net: usize, readers: Readers) {
        let gate = |gate: u32, pending: &mut Pending, sim: &Simulator| {
            let (node, control, reading) = self.gates[gate as usize];
            if sim.view.nets[control as usize].known() == Some(reading) {
                pending.insert(node as usize);
            }
        };
        let clock =
            |clock: u32, level: Option<u64>, pending: &mut Pending, last_clock: &mut [bool]| {
                let node = (clock >> 1) as usize;
                if level == Some(u64::from(clock & 1)) {
                    // The falling edge changes no output.
                    last_clock[node] = false;
                } else {
                    pending.insert(node);
                }
            };
        match readers {
            Readers::None => {}
            Readers::Plain(node) => self.pending.insert(node as usize),
            Readers::PlainRange { start, end } => {
                for &node in &self.readers[start as usize..end as usize] {
                    self.pending.insert(node as usize);
                }
            }
            Readers::Gated(index) => gate(index, &mut self.pending, sim),
            Readers::Clocked(index) => {
                clock(
                    index,
                    sim.view.nets[net].known(),
                    &mut self.pending,
                    &mut sim.last_clock,
                );
            }
            Readers::Mixed(index) => {
                let range = self.ranges[index as usize];
                let (gated, clocked) = (range.gates as usize, range.clocks as usize);
                for &node in &self.readers[range.start as usize..gated] {
                    self.pending.insert(node as usize);
                }
                for &index in &self.readers[gated..clocked] {
                    gate(index, &mut self.pending, sim);
                }
                if clocked < range.end as usize {
                    let level = sim.view.nets[net].known();
                    for &index in &self.readers[clocked..range.end as usize] {
                        clock(index, level, &mut self.pending, &mut sim.last_clock);
                    }
                }
            }
        }
    }

    /// Publishes a changed net, schedules the components that read it and
    /// passes its lanes on through the splitters.
    #[inline(always)]
    fn publish(
        &mut self,
        sim: &mut Simulator,
        net: usize,
        value: Lanes,
        mask: u64,
        last: bool,
        wired_changes: &mut u64,
    ) {
        if last {
            sim.view.nets[net] = Lanes::unknown(mask);
            sim.view.oscillating = true;
            return;
        }
        let old = std::mem::replace(&mut sim.view.nets[net], value);
        if let Some(plan) = &mut self.plan {
            plan.net_changed(net);
        }
        if let Some(execute) = &mut self.execute {
            execute.net_changed(net);
        }
        let fan = self.fans[net];
        if !matches!(fan.readers, Readers::None) {
            self.schedule(sim, net, fan.readers);
        }
        if fan.tap == NO_TAP {
            return;
        }
        let tap = self.taps[fan.tap as usize];
        let changed = old.changed(value);
        for join in tap.joins.0 as usize..tap.joins.1 as usize {
            let Join { piece, net, wired } = self.joins[join];
            if changed & piece.mask != 0 {
                sim.view.nets[net as usize].place(piece, value);
                if wired < 64 {
                    *wired_changes |= 1 << wired;
                } else {
                    let word = (wired >> 6) as usize;
                    let previous = self.changed_wired[word];
                    self.changed_wired[word] = previous | (1 << (wired & 63));
                    if previous == 0 {
                        self.changed_wired[0] |= if word < 64 { 1 << word } else { 1 };
                    }
                }
            }
        }
        if tap.kept.0 != tap.kept.1 {
            self.mark_kept(tap.kept, changed);
        }
    }

    #[cold]
    fn mark_kept(&mut self, (start, end): (u32, u32), changed: u64) {
        for &KeptJoin { mask, route } in &self.kept_joins[start as usize..end as usize] {
            if changed & mask != 0 {
                self.changed_kept[(route >> 6) as usize] |= 1 << (route & 63);
            }
        }
    }

    #[cold]
    fn schedule_extended_wires(&mut self, sim: &mut Simulator) {
        let mut words = std::mem::take(&mut self.changed_wired[0]);
        if words & 1 != 0 {
            let mut word = 1;
            while let Some(wired) = take_bit(&mut self.changed_wired, &mut word) {
                let net = self.wired[wired].1 as usize;
                self.schedule(sim, net, self.fans[net].readers);
            }
            return;
        }
        while words != 0 {
            let word = words.trailing_zeros() as usize;
            words &= words - 1;
            let mut routes = std::mem::take(&mut self.changed_wired[word]);
            while routes != 0 {
                let wired = word * 64 + routes.trailing_zeros() as usize;
                routes &= routes - 1;
                let net = self.wired[wired].1 as usize;
                self.schedule(sim, net, self.fans[net].readers);
            }
        }
    }

    /// Writes the net of every alias route from the nets as they are.
    fn rewire(&mut self, sim: &mut Simulator) {
        for wired in 0..self.wired.len() {
            let (route, net) = self.wired[wired];
            let (route, net) = (&sim.view.wiring.routes[route as usize], net as usize);
            let lanes = sim.view.wiring.lanes(route, &sim.view.nets);
            if sim.view.nets[net] != lanes {
                sim.view.nets[net] = lanes;
                self.schedule(sim, net, self.fans[net].readers);
            }
        }
    }
}

/// Takes the lowest set bit at or after the word `from`, which it advances
/// past the empty words.
#[inline(always)]
pub(super) fn take_bit(bits: &mut [u64], from: &mut usize) -> Option<usize> {
    while let Some(word) = bits.get_mut(*from) {
        if *word != 0 {
            let bit = word.trailing_zeros() as usize;
            *word &= *word - 1;
            return Some(*from * 64 + bit);
        }
        *from += 1;
    }
    None
}

/// The output tables of the nodes and the drivers of each net.
struct Drivers {
    parts: Vec<Part>,
    // Only RAM parts carry a layout index.
    ram_layouts: Vec<&'static ram::RamLayout>,
    // The net of each output and the lanes of that net.
    output_nets: Vec<(u32, u64)>,
    input_nets: Vec<u32>,
    sources: Vec<Source>,
    shared: Vec<NetDrivers>,
    // The lanes of each net.
    masks: Vec<u64>,
}

impl Drivers {
    #[inline(always)]
    fn resolved(&self, sim: &Simulator, net: usize) -> Lanes {
        match self.sources[net] {
            Source::Output(slot) => sim.driven[slot as usize],
            Source::Shared(shared) => self.shared[shared as usize].resolve(&sim.driven),
            Source::Wired => sim.view.nets[net],
        }
    }

    #[inline(always)]
    fn store<'a>(
        &'a self,
        part: Part,
        driven: &'a mut [Lanes],
        commits: &'a mut Vec<(u32, u32)>,
        resolve: &'a mut Pending,
    ) -> Store<'a> {
        let count = usize::from(part.output_count);
        Store {
            drivers: self,
            nets: &self.output_nets[part.outputs as usize..][..count],
            driven: &mut driven[part.outputs as usize..][..count],
            commits,
            resolve,
        }
    }

    #[inline(always)]
    fn note_output(&self, net: u32, commits: &mut Vec<(u32, u32)>, resolve: &mut Pending) {
        match self.sources[net as usize] {
            Source::Output(slot) => commits.push((net, slot)),
            Source::Shared(_) => resolve.insert(net as usize),
            Source::Wired => {}
        }
    }

    /// Only general components need the full evaluator and its state.
    #[inline(never)]
    fn evaluate_general(
        &self,
        sim: &mut Simulator,
        node: usize,
        part: Part,
        commits: &mut Vec<(u32, u32)>,
        resolve: &mut Pending,
    ) {
        let super::Evaluation {
            mut evaluator,
            nodes,
            outputs,
            driven,
            ..
        } = sim.evaluation();
        let count = usize::from(part.output_count);
        let outputs = &mut outputs[part.outputs as usize..][..count];
        evaluator.evaluate(node, &nodes[node], outputs);
        let mut store = self.store(part, driven, commits, resolve);
        for (output, &value) in outputs.iter().enumerate() {
            store.signal(output, value);
        }
    }
}

/// Where an evaluation leaves the lanes that its outputs drive.
struct Store<'a> {
    drivers: &'a Drivers,
    // The net of each output and the lanes of that net.
    nets: &'a [(u32, u64)],
    driven: &'a mut [Lanes],
    commits: &'a mut Vec<(u32, u32)>,
    resolve: &'a mut Pending,
}

impl Store<'_> {
    #[inline(always)]
    fn signal(&mut self, output: usize, signal: Signal) {
        self.lanes(output, Lanes::of(signal, self.nets[output].1));
    }

    /// Stores the state of a one-lane output.
    #[inline(always)]
    fn lane(&mut self, output: usize, lane: Lanes) {
        if self.nets[output].1 == 1 {
            self.lanes(output, lane);
        } else {
            self.signal(output, lane.signal(1));
        }
    }

    /// Stages a scalar terminal selected by the changed lane mask.
    #[inline(always)]
    fn changed_lane(&mut self, output: usize, lane: Lanes) {
        let mask = self.nets[output].1;
        let lanes = if mask == 1 {
            lane
        } else {
            Lanes::of(lane.signal(1), mask)
        };
        debug_assert_ne!(self.driven[output], lanes);
        self.stage(output, lanes);
    }

    /// Stores a result that is unknown when it is `None`.
    #[inline(always)]
    fn result(&mut self, output: usize, value: Option<u64>) {
        let mask = self.nets[output].1;
        self.lanes(
            output,
            match value {
                Some(value) => Lanes::carrying(value & mask),
                None => Lanes::unknown(mask),
            },
        );
    }

    #[inline(always)]
    fn lanes(&mut self, output: usize, lanes: Lanes) {
        if self.driven[output] == lanes {
            return;
        }
        self.stage(output, lanes);
    }

    #[inline(always)]
    fn stage(&mut self, output: usize, lanes: Lanes) {
        self.driven[output] = lanes;
        let net = self.nets[output].0;
        self.drivers.note_output(net, self.commits, self.resolve);
    }
}

pub(super) struct DirtyScheduler {
    drivers: Drivers,
    fanout: Fanout,
    active_nodes: Vec<usize>,
    resolve: Pending,
    // The last lanes driven on each transceiver's scalar terminals.
    terminal_outputs: Vec<Lanes>,
    // The nets and outputs of changed single-driver nets, published after
    // the evaluations.
    commits: Vec<(u32, u32)>,
    // The driven lanes and the nets of the alias routes are out of date.
    rewire: bool,
}

impl DirtyScheduler {
    pub(super) fn new(sim: &Simulator, kernel: Kernel) -> Self {
        let connections = &sim.view.connections;
        let mut nets: Vec<_> = (0..connections.topology.width_masks.len())
            .map(|_| Net {
                readers: Vec::new(),
                drivers: Vec::new(),
                bias: NetBias::NONE,
            })
            .collect();
        for &(net, bias) in &connections.biases {
            nets[net].bias = bias;
        }
        let mut active_nodes = Vec::new();
        // The nets that a scheduled component reads.
        let mut read = vec![false; nets.len()];
        let mut parts = Vec::with_capacity(sim.nodes.len());
        let mut terminal_outputs = Vec::new();
        let mut ram_layouts = Vec::new();
        let mut output_nets = Vec::new();
        let mut input_nets = Vec::new();
        for (index, pins) in connections.topology.pins.iter().enumerate() {
            let inputs = pins.inputs();
            let outputs = pins.outputs();
            if !outputs.is_empty()
                || matches!(
                    sim.nodes[index].node.kind,
                    Kind::MatrixDisplay | Kind::ParallelTerminal
                )
            {
                if !sim.view.wiring.free(index) {
                    active_nodes.push(index);
                }
                for &net in inputs {
                    nets[net].readers.push(index);
                    read[net] |= !sim.view.wiring.free(index);
                }
            }
            // Conflict and Unknown make the existing driver fold order-sensitive.
            for (output, &net) in outputs.iter().enumerate() {
                nets[net].drivers.push((index, output));
            }
            let node = &sim.nodes[index].node;
            let op = Op::of(
                node,
                inputs.len(),
                outputs.len(),
                terminal_outputs.len() as u32,
                &mut ram_layouts,
            );
            if matches!(op, Op::Transceiver(_)) {
                // Kernel switches start with the drivers already on the nets.
                let start = sim.output_starts[index] + 1;
                terminal_outputs.push(Lanes::gather(node.bits, |bit| sim.driven[start + bit]));
            }
            debug_assert_eq!(output_nets.len(), sim.output_starts[index]);
            parts.push(Part {
                outputs: sim.output_starts[index] as u32,
                inputs: input_nets.len() as u32,
                output_count: outputs.len() as u16,
                input_count: inputs.len() as u16,
                op,
                width: node.bits,
                inverted: node.async_invert,
            });
            output_nets.extend(
                outputs
                    .iter()
                    .map(|&net| (net as u32, connections.masks[net])),
            );
            input_nets.extend(inputs.iter().map(|&net| net as u32));
        }
        let plan =
            (kernel == Kernel::Planned).then(|| Plan::build(sim, &mut nets, &mut active_nodes));
        let execute = (kernel == Kernel::Execute)
            .then(|| ExecutePlan::build(sim, &mut nets, &mut active_nodes));
        // The plan needs every reader to keep delta timing. Scheduling needs
        // only the readers that a change of the net can affect.
        for (index, net) in nets.iter_mut().enumerate() {
            net.readers.retain(|&node| {
                let kind = sim.nodes[node].node.kind;
                let inputs = connections.topology.pins[node].inputs();
                (inputs.iter().enumerate())
                    .any(|(pin, &input)| input == index && reacts_to(kind, pin))
            });
        }
        let mut shared = Vec::new();
        let mut fans = Vec::with_capacity(nets.len());
        let mut ranges = Vec::new();
        let mut gates = Vec::new();
        // The control net of a component and the value at which the
        // component reads `net`. At any other value of the control, a change
        // of the net alters no output.
        let gate_of = |node: usize, net: usize| {
            let entry = &sim.nodes[node].node;
            let pins = &connections.topology.pins[node];
            if entry.library_options_unsupported() || pins.outputs().is_empty() {
                return None;
            }
            let inputs = pins.inputs();
            let on = |pin: usize| inputs[pin] == net;
            let (control, reading) = match entry.kind {
                // The side that the direction does not read is an output.
                Kind::BusTransceiver => {
                    let (bus, lanes) = (on(1), (2..inputs.len()).any(on));
                    (bus != lanes).then_some((0, u64::from(bus)))
                }
                Kind::Mux => {
                    let mut selected = (1..inputs.len()).filter(|&pin| on(pin));
                    let first = selected.next();
                    first
                        .filter(|_| selected.next().is_none())
                        .map(|pin| (0, pin as u64 - 1))
                }
                Kind::RamSelected => {
                    let pins = ram::layout(entry.kind).unwrap().inputs;
                    let select = pins.select.unwrap();
                    let write = pins.write_enable;
                    let read = pins.read_enable.unwrap();
                    // A net that doubles as a control must always queue the RAM.
                    if [select, write, read].into_iter().any(|pin| on(usize::from(pin))) {
                        return None;
                    }
                    let control = if on(usize::from(pins.address)) {
                        select
                    } else if on(usize::from(pins.data)) {
                        write
                    } else {
                        return None;
                    };
                    Some((usize::from(control), 1 ^ (entry.async_invert >> control & 1)))
                }
                _ => None,
            }?;
            (!on(control)).then_some((node as u32, inputs[control] as u32, reading))
        };
        // A flip-flop that `net` only clocks, with the level of the net at
        // which its clock is low.
        let clock_of = |node: usize, net: usize| {
            let entry = &sim.nodes[node].node;
            let pins = &connections.topology.pins[node];
            let op = parts[node].op;
            let inputs = pins.inputs();
            let clocked = matches!(op, Op::FlipFlopAsync)
                && inputs[2] == net
                && inputs[0] != net
                && inputs[3] != net;
            clocked.then_some((node as u32) << 1 | (entry.async_invert >> 2 & 1) as u32)
        };
        let mut readers = Vec::new();
        let slot = |&(node, output): &(usize, usize)| (sim.output_starts[node] + output) as u32;
        let sources = nets
            .iter()
            .enumerate()
            .map(|(index, net)| {
                let start = readers.len() as u32;
                let delayed = || {
                    net.readers
                        .iter()
                        .filter(|&&node| !sim.view.wiring.free(node))
                };
                let plain = delayed().filter(|&&node| {
                    gate_of(node, index).is_none() && clock_of(node, index).is_none()
                });
                readers.extend(plain.map(|&node| node as u32));
                let gated = readers.len() as u32;
                for gate in delayed().filter_map(|&node| gate_of(node, index)) {
                    readers.push(gates.len() as u32);
                    gates.push(gate);
                }
                let clocked = readers.len() as u32;
                readers.extend(delayed().filter_map(|&node| clock_of(node, index)));
                let end = readers.len() as u32;
                let schedule = if start == end {
                    Readers::None
                } else if end - start == 1 {
                    let reader = readers.pop().unwrap();
                    if end == gated {
                        Readers::Plain(reader)
                    } else if end == clocked {
                        Readers::Gated(reader)
                    } else {
                        Readers::Clocked(reader)
                    }
                } else if end == gated {
                    Readers::PlainRange { start, end }
                } else {
                    let index = ranges.len() as u32;
                    ranges.push(ReaderRange {
                        start,
                        gates: gated,
                        clocks: clocked,
                        end,
                    });
                    Readers::Mixed(index)
                };
                fans.push(Fan {
                    readers: schedule,
                    tap: NO_TAP,
                });
                if let [driver] = net.drivers.as_slice()
                    && net.direct()
                {
                    if sim.view.wiring.free(driver.0) {
                        Source::Wired
                    } else {
                        Source::Output(slot(driver))
                    }
                } else {
                    shared.push(NetDrivers::new(
                        net.drivers.iter().map(slot),
                        net.bias,
                        connections.masks[index],
                    ));
                    Source::Shared(shared.len() as u32 - 1)
                }
            })
            .collect();
        // The splitter outputs that take lanes from each net.
        let mut taken = vec![(Vec::new(), Vec::new()); nets.len()];
        let mut wired = Vec::new();
        let mut kept = Vec::new();
        for (index, route) in sim.view.wiring.routes.iter().enumerate() {
            let pieces = sim.view.wiring.pieces(route);
            if !route.alias {
                let route = kept.len() as u32;
                for piece in pieces {
                    let positions: &mut Vec<KeptJoin> = &mut taken[piece.root as usize].1;
                    if let Some(join) = positions.last_mut()
                        && join.route == route
                    {
                        join.mask |= piece.mask;
                    } else {
                        positions.push(KeptJoin {
                            mask: piece.mask,
                            route,
                        });
                    }
                }
                kept.push(index as u32);
            } else if read[route.net] {
                for &piece in pieces {
                    taken[piece.root as usize].0.push(Join {
                        piece,
                        net: route.net as u32,
                        wired: wired.len() as u32,
                    });
                }
                wired.push((index as u32, route.net as u32));
            }
            // Only the view reads any other net, from the nets of its pieces.
        }
        let (mut taps, mut joins, mut kept_joins) = (Vec::new(), Vec::new(), Vec::new());
        for (fan, (net_joins, net_kept)) in fans.iter_mut().zip(taken) {
            if net_joins.is_empty() && net_kept.is_empty() {
                continue;
            }
            fan.tap = taps.len() as u32;
            let starts = (joins.len() as u32, kept_joins.len() as u32);
            joins.extend(net_joins);
            kept_joins.extend(net_kept);
            taps.push(Tap {
                joins: (starts.0, joins.len() as u32),
                kept: (starts.1, kept_joins.len() as u32),
            });
        }
        let mut scheduler = Self {
            resolve: Pending::new(nets.len()),
            terminal_outputs,
            commits: Vec::new(),
            fanout: Fanout {
                pending: Pending::new(sim.nodes.len()),
                fans,
                ranges,
                gates,
                readers,
                taps,
                joins,
                kept_joins,
                changed_wired: if wired.len() > 64 {
                    vec![0; wired.len().div_ceil(64)]
                } else {
                    Vec::new()
                },
                wired,
                changed_kept: vec![0; kept.len().div_ceil(64)],
                kept,
                plan,
                execute,
            },
            drivers: Drivers {
                parts,
                ram_layouts,
                output_nets,
                input_nets,
                sources,
                shared,
                masks: connections.masks.clone(),
            },
            active_nodes,
            rewire: false,
        };
        scheduler.restart();
        scheduler
    }

    pub(super) fn kernel(&self) -> Kernel {
        if self.fanout.execute.is_some() {
            Kernel::Execute
        } else if self.fanout.plan.is_some() {
            Kernel::Planned
        } else {
            Kernel::Dirty
        }
    }

    fn restart(&mut self) {
        let fanout = &mut self.fanout;
        fanout.pending.reset(self.active_nodes.iter().copied());
        self.resolve.reset(0..self.drivers.sources.len());
        for kept in 0..fanout.kept.len() {
            fanout.changed_kept[kept >> 6] |= 1 << (kept & 63);
        }
        self.rewire = true;
    }

    pub(super) fn queue(&mut self, node: usize) {
        self.fanout.pending.insert(node);
    }

    pub(super) fn settle(&mut self, sim: &mut Simulator) {
        let limit = OSCILLATION_LIMIT + OSCILLATION_GRACE;
        let (drivers, fanout) = (&self.drivers, &mut self.fanout);
        for delta in 0..=limit {
            for &node in &fanout.pending.order {
                let part = drivers.parts[node];
                if matches!(part.op, Op::Source) {
                    let slot = part.outputs as usize;
                    let (net, mask) = drivers.output_nets[slot];
                    let lanes = Lanes::of(sim.view.sources[node], mask);
                    if sim.driven[slot] != lanes {
                        sim.driven[slot] = lanes;
                        drivers.note_output(net, &mut self.commits, &mut self.resolve);
                    }
                    continue;
                }
                let count = usize::from(part.output_count);
                let inputs =
                    &drivers.input_nets[part.inputs as usize..][..usize::from(part.input_count)];
                let nets = &sim.view.nets;
                let known = |pin: usize| nets[inputs[pin] as usize].known();
                let mut store =
                    drivers.store(part, &mut sim.driven, &mut self.commits, &mut self.resolve);
                let values = match part.op {
                    Op::General => {
                        drivers.evaluate_general(
                            sim,
                            node,
                            part,
                            &mut self.commits,
                            &mut self.resolve,
                        );
                        continue;
                    }
                    Op::Source => unreachable!(),
                    Op::Transceiver(index) => {
                        let terminal = |bit: usize| nets[inputs[2 + bit] as usize];
                        let bus = nets[inputs[1] as usize];
                        let (bus, terminals) =
                            super::bus_transceiver(known(0), part.width, bus, terminal);
                        // A fault on one lane is the state of the whole output.
                        store.signal(0, bus.signal(part.width));
                        let cached = &mut self.terminal_outputs[index as usize];
                        let mut changed = cached.changed(terminals);
                        *cached = terminals;
                        // A linear scan is cheaper when most terminals change.
                        if changed.count_ones() > u32::from(part.width) / 2 {
                            for bit in 0..count - 1 {
                                store.lane(1 + bit, terminals.lane(bit));
                            }
                            continue;
                        }
                        while changed != 0 {
                            let bit = changed.trailing_zeros() as usize;
                            store.changed_lane(1 + bit, terminals.lane(bit));
                            changed &= changed - 1;
                        }
                        continue;
                    }
                    Op::Eeprom => {
                        let state = (&mut sim.memory[node], &mut sim.last_clock[node]);
                        let slot = sim.bank_slots[node] as usize;
                        let banks = &mut sim.view.banks;
                        let value = super::eeprom(&sim.nodes[node].node, known, state, banks, slot);
                        store.signal(0, value);
                        continue;
                    }
                    Op::Rom => {
                        let node = &sim.nodes[node].node;
                        for port in 0..count {
                            store.signal(port, super::rom_port(node, |pin| known(2 * port + pin)));
                        }
                        continue;
                    }
                    Op::Ram(index) => {
                        let layout = drivers.ram_layouts[index as usize];
                        let state = (&mut sim.memory[node], &mut sim.last_clock[node]);
                        let slot = sim.bank_slots[node] as usize;
                        let widths = &sim.view.connections.widths;
                        let read = |pin: usize| {
                            let net = inputs[pin] as usize;
                            nets[net].signal(widths[net])
                        };
                        let banks = &mut sim.view.banks;
                        let node = &sim.nodes[node].node;
                        let outputs = &mut sim.outputs[part.outputs as usize..][..count];
                        super::ram(node, layout, (known, read), state, banks, slot, outputs);
                        for (output, &value) in outputs.iter().enumerate() {
                            store.signal(output, value);
                        }
                        continue;
                    }
                    Op::Mux => [super::mux(part.width, known), None],
                    Op::BinaryGate(fold, inverted) => {
                        let all = mask(part.width);
                        let value = fold
                            .binary(known(0), known(1), all)
                            .map(|value| if inverted { !value } else { value } & all);
                        [value, None]
                    }
                    Op::Gate(kind) => {
                        let inputs = inputs.iter().map(|&net| nets[net as usize].known());
                        [
                            super::inverting_gate(kind, part.width, part.inverted, inputs),
                            None,
                        ]
                    }
                    Op::Add | Op::Subtract => {
                        let add = matches!(part.op, Op::Add);
                        let result = super::add_or_subtract(add, part.width, known);
                        [
                            result.map(|(value, _)| value),
                            result.map(|(_, overflow)| overflow),
                        ]
                    }
                    Op::FlipFlopAsync => {
                        let (memory, last_clock) =
                            (&mut sim.memory[node], &mut sim.last_clock[node]);
                        let q = super::flip_flop_async(
                            part.inverted,
                            part.width,
                            known,
                            memory,
                            last_clock,
                        );
                        [q, q.map(|value| !value & mask(part.width))]
                    }
                };
                store.result(0, values[0]);
                if count == 2 {
                    store.result(1, values[1]);
                }
            }
            // All evaluations above sampled the previous delta. Net resolution
            // seeds the same worklist for the next delta.
            fanout.pending.clear();
            let last = delta == limit;
            let mut wired_changes = 0;
            let masks = &drivers.masks;
            // A changed sole driver changes its net.
            for &(net, slot) in &self.commits {
                let (net, value) = (net as usize, sim.driven[slot as usize]);
                fanout.publish(sim, net, value, masks[net], last, &mut wired_changes);
            }
            self.commits.clear();
            if !self.resolve.is_empty() {
                for &net in &self.resolve.order {
                    let value = drivers.resolved(sim, net);
                    if sim.view.nets[net] != value {
                        fanout.publish(sim, net, value, masks[net], last, &mut wired_changes);
                    }
                }
                self.resolve.clear();
            }
            if std::mem::take(&mut self.rewire) {
                fanout.rewire(sim);
            }
            // A kept route only takes lanes from nets that the routes before
            // it drive.
            let mut word = 0;
            while let Some(kept) = take_bit(&mut fanout.changed_kept, &mut word) {
                let route = &sim.view.wiring.routes[fanout.kept[kept] as usize];
                let net = route.net;
                sim.driven[route.slot] = sim.view.wiring.lanes(route, &sim.view.nets);
                let value = drivers.resolved(sim, net);
                if sim.view.nets[net] != value {
                    fanout.publish(sim, net, value, masks[net], last, &mut wired_changes);
                }
            }
            // No splitter takes lanes from the net of a wired route.
            while wired_changes != 0 {
                let wired = wired_changes.trailing_zeros() as usize;
                let net = fanout.wired[wired].1 as usize;
                fanout.schedule(sim, net, fanout.fans[net].readers);
                wired_changes &= wired_changes - 1;
            }
            if !fanout.changed_wired.is_empty() {
                fanout.schedule_extended_wires(sim);
            }
            if delta < limit && !sim.propagation.is_empty() {
                for &node in sim.propagation.keys() {
                    fanout.pending.insert(node);
                }
            }
            if fanout.pending.is_empty() {
                if sim.view.oscillating {
                    self.restart();
                }
                if let Some(plan) = &mut self.fanout.plan {
                    plan.run(sim);
                }
                if let Some(execute) = &mut self.fanout.execute {
                    execute.run(sim);
                }
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::{Circuit, Node, Point, Wire};
    use crate::examples::Example;
    use crate::sim::{Scheduler, bits};

    #[test]
    fn dropping_a_partial_drain_allows_skipped_work_to_be_queued_again() {
        let mut pending = Pending::new(4);
        pending.reset([3, 1, 3, 2]);
        assert_eq!(pending.drain().next(), Some(3));
        assert!(pending.is_empty());

        pending.reset([2, 3, 1, 2]);
        assert!(pending.drain().eq([2, 3, 1]));
    }

    #[test]
    fn queue_generations_can_wrap_with_entries_left_over_from_old_passes() {
        let mut pending = Pending::new(2);
        pending.insert(1);
        drop(pending.drain());
        for _ in 2..=u8::MAX {
            pending.insert(0);
            assert!(pending.drain().eq([0]));
        }
        pending.insert(1);
        assert!(pending.drain().eq([1]));
        assert!(pending.is_empty());
    }

    fn assert_same(full: &Simulator, dirty: &Simulator, context: &str) {
        let nets = |sim: &Simulator| -> Vec<_> {
            (0..sim.view.nets.len())
                .map(|net| sim.view.net(net))
                .collect()
        };
        assert_eq!(nets(full), nets(dirty), "{context}: nets");
        assert_eq!(full.driven, dirty.driven, "{context}: drivers");
        assert_eq!(full.view.oscillating, dirty.view.oscillating, "{context}");
        assert_eq!(full.memory, dirty.memory, "{context}: memory");
        assert_eq!(full.last_clock, dirty.last_clock, "{context}: clocks");
        assert_eq!(
            full.pending_delays, dirty.pending_delays,
            "{context}: delays"
        );
        assert_eq!(full.button_pulses, dirty.button_pulses, "{context}: pulses");
        assert_eq!(
            full.view.matrices.len(),
            dirty.view.matrices.len(),
            "{context}"
        );
        for (key, frame) in full.view.matrices.iter() {
            let other = &dirty.view.matrices[key];
            assert_eq!(frame.visible, other.visible, "{context}: matrix visibility");
            assert_eq!(frame.pixels, other.pixels, "{context}: matrix pixels");
        }
        assert_eq!(
            full.view.bank_keys, dirty.view.bank_keys,
            "{context}: banks"
        );
        for (bank, other) in full.view.banks.iter().zip(dirty.view.banks.iter()) {
            assert_eq!(bank.last_write, other.last_write, "{context}: bank write");
            for address in 0..bank.len() {
                assert_eq!(
                    bank.get(address),
                    other.get(address),
                    "{context}: bank data"
                );
            }
        }
    }

    #[test]
    fn execute_compiles_each_leaf_and_preserves_its_independent_nets() {
        use logicraft_circuit::subcircuit::{Module, component};
        use std::sync::Arc;

        let first = Node::new(Kind::Not, Point(0, 0), "");
        let second = Node::new(Kind::Not, Point(100, 0), "");
        let input = |node: &Node| {
            node.positioned_pins()
                .find(|(pin, _)| !pin.output)
                .unwrap()
                .1
        };
        let output = |node: &Node| {
            node.positioned_pins()
                .find(|(pin, _)| pin.output)
                .unwrap()
                .1
        };
        let inner = Circuit {
            wires: vec![Wire(output(&first), input(&second))],
            nodes: vec![
                Node::new(Kind::Input, input(&first), "A"),
                Node::new(Kind::Output, output(&second), "Z"),
                first,
                second,
            ],
            ..Circuit::default()
        };
        let module = Arc::new(Module::from_circuit("chain.logicraft".into(), inner).unwrap());
        let mut circuit = Circuit::default();
        let endpoints = [0, 200].map(|y| {
            let instance = component(Arc::clone(&module), Point(0, y));
            let result = output(&instance);
            circuit.nodes.extend([
                Node::new(Kind::Input, input(&instance), ""),
                Node::new(Kind::Output, result, ""),
                instance,
            ]);
            result
        });

        let mut full = Simulator::with_kernel(&circuit, Kernel::FullScan);
        let mut execute = Simulator::with_kernel(&circuit, Kernel::Execute);
        let Scheduler::Dirty(scheduler) = &execute.scheduler else {
            panic!("Execute should use the dirty scheduler");
        };
        assert_eq!(execute.scope_starts.len(), 2);
        for &start in &execute.scope_starts {
            for gate in [start + 2, start + 3] {
                assert!(
                    !scheduler.active_nodes.contains(&gate),
                    "gate {gate} did not compile"
                );
            }
        }
        for (source, high, expected) in [
            (0, 1, [1, 0]),
            (3, 1, [1, 1]),
            (0, 0, [0, 1]),
            (3, 0, [0, 0]),
        ] {
            for sim in [&mut full, &mut execute] {
                sim.set_source(source, bits(high, 1));
                sim.settle();
            }
            assert_eq!(
                endpoints.map(|point| execute.at(point)),
                expected.map(|value| bits(value, 1))
            );
            assert_same(&full, &execute, "isolated leaf instances");
        }

        // A real reader in the parent scope keeps the entire first chain
        // on the dirty scheduler. The second instance still compiles.
        let parent_gate = Node::new(Kind::Not, Point(200, 0), "");
        let result = output(&parent_gate);
        let wire = Wire(endpoints[0], input(&parent_gate));
        circuit.nodes.push(parent_gate);
        circuit.wires.push(wire);
        let mut full = Simulator::new(&circuit);
        let mut execute = Simulator::with_kernel(&circuit, Kernel::Execute);
        let Scheduler::Dirty(scheduler) = &execute.scheduler else {
            panic!("Execute should use the dirty scheduler");
        };
        for (instance, &start) in execute.scope_starts.iter().enumerate() {
            for gate in [start + 2, start + 3] {
                assert_eq!(scheduler.active_nodes.contains(&gate), instance == 0);
            }
        }
        for high in [1, 0, 1] {
            for sim in [&mut full, &mut execute] {
                sim.set_source(0, bits(high, 1));
                sim.settle();
            }
            assert_eq!(execute.at(result), bits(1 - high, 1));
            assert_same(&full, &execute, "leaf feeding a parent-scope gate");
        }
    }

    #[test]
    fn kernels_match_full_scan_for_builtin_circuits_and_rewiring() {
        for kernel in [Kernel::Dirty, Kernel::Planned] {
            for &(_, examples) in Example::GROUPS {
                for &example in examples {
                    let circuit = example.circuit();
                    let mut full = Simulator::new(&circuit);
                    let mut candidate = Simulator::with_kernel(&circuit, kernel);
                    assert_same(&full, &candidate, example.title());
                    for step in 0_u64..48 {
                        for (index, node) in circuit.nodes.iter().enumerate() {
                            if node.kind.button() {
                                let pressed = step % 3 == 0;
                                full.press_button(index, pressed);
                                candidate.press_button(index, pressed);
                            } else if node.kind.live_source() {
                                let value = match (node.kind, step % 13) {
                                    (Kind::Clock, _) => bits(step & 1, 1),
                                    (Kind::Input, 0) => Signal::Z,
                                    (Kind::Input, 1) => Signal::Unknown,
                                    (Kind::Input, 2) => Signal::Conflict,
                                    _ => bits(step.wrapping_mul(index as u64 + 3), node.bits),
                                };
                                full.set_source(index, value);
                                candidate.set_source(index, value);
                            } else if node.kind == Kind::DigitKeypad {
                                full.set_keypad_pwm(index, step & 1 != 0);
                                candidate.set_keypad_pwm(index, step & 1 != 0);
                            }
                        }
                        full.settle();
                        candidate.settle();
                        assert_same(&full, &candidate, example.title());
                    }
                    let mut edited = circuit.clone();
                    edited
                        .nodes
                        .push(Node::new(Kind::Note, Point(-1000, -1000), "edit"));
                    let full = full.after_edit(&circuit, &edited);
                    let candidate = candidate.after_edit(&circuit, &edited);
                    assert_eq!(candidate.kernel(), kernel);
                    assert_same(&full, &candidate, example.title());
                }
            }
        }
    }

    #[test]
    fn kernels_preserve_the_oscillation_limit_and_recovers() {
        let mut circuit = Circuit::default();
        let gate = Node::new(Kind::And, Point(100, 0), "");
        let inverter = Node::new(Kind::Not, Point(220, 0), "");
        let pin = |node: &Node, index: usize| node.transform(node.pins()[index].offset);
        let enable = pin(&gate, 1);
        circuit.nodes = vec![Node::new(Kind::Input, enable, "enable"), gate, inverter];
        let gate = &circuit.nodes[1];
        let inverter = &circuit.nodes[2];
        circuit.wires = vec![
            Wire(pin(gate, 2), pin(inverter, 0)),
            Wire(pin(inverter, 1), pin(gate, 0)),
        ];
        for kernel in [Kernel::Dirty, Kernel::Planned] {
            let mut full = Simulator::new(&circuit);
            let mut candidate = Simulator::with_kernel(&circuit, kernel);
            for (level, oscillating) in [(1, true), (0, false), (1, true), (0, false)] {
                for sim in [&mut full, &mut candidate] {
                    sim.set_source(0, bits(level, 1));
                    sim.settle();
                    assert_eq!(sim.view.oscillating, oscillating);
                }
                assert_same(&full, &candidate, "feedback");
            }
        }
    }

    #[test]
    fn compiled_gates_keep_a_derived_clock_pulse_and_accelerate_its_independent_branch() {
        use logicraft_circuit::circuit::topology::ROOT_SCOPE;
        use logicraft_circuit::subcircuit::{Module, component};
        use std::sync::Arc;
        let mut circuit = Circuit::default();
        let source = Point(0, 0);
        let power = Point(0, 100);
        circuit.nodes = vec![
            Node::new(Kind::Input, source, ""),
            Node::new(Kind::Power, power, ""),
            Node::new(Kind::Not, Point(100, 0), ""),
            Node::new(Kind::Not, Point(200, 0), ""),
            Node::new(Kind::Xor, Point(300, 0), ""),
            Node::new(Kind::Dff, Point(400, 0), ""),
            Node::new(Kind::Not, Point(100, 200), ""),
        ];
        let pin = |node: usize, index: usize| {
            let node = &circuit.nodes[node];
            node.transform(node.pins()[index].offset)
        };
        let q = pin(5, 2);
        let display = pin(6, 1);
        circuit.wires = vec![
            Wire(source, pin(2, 0)),
            Wire(pin(2, 1), pin(3, 0)),
            Wire(source, pin(4, 0)),
            Wire(pin(3, 1), pin(4, 1)),
            Wire(power, pin(5, 0)),
            Wire(pin(4, 2), pin(5, 1)),
            Wire(source, pin(6, 0)),
        ];
        // Planned can compile gates at the root. Execute only compiles leaf
        // subcircuits, so run the same clock and pure branch inside one.
        circuit.nodes[0].label = "A".into();
        let module = Arc::new(
            Module::from_circuit("derived-clock.logicraft".into(), circuit.clone()).unwrap(),
        );
        let instance = component(module, Point(100, 0));
        let pin = instance
            .positioned_pins()
            .find(|(pin, _)| !pin.output)
            .unwrap()
            .1;
        let nested = Circuit {
            nodes: vec![Node::new(Kind::Input, pin, ""), instance],
            ..Circuit::default()
        };
        for (kernel, circuit, scope) in [
            (Kernel::Planned, &circuit, ROOT_SCOPE),
            (Kernel::Execute, &nested, 1),
        ] {
            let mut full = Simulator::new(circuit);
            let mut candidate = Simulator::with_kernel(circuit, kernel);
            let Scheduler::Dirty(scheduler) = &candidate.scheduler else {
                unreachable!();
            };
            let start = if scope == ROOT_SCOPE {
                0
            } else {
                candidate.scope_starts[scope - 1]
            };
            for local in [2, 3, 4, 5] {
                assert!(
                    scheduler.active_nodes.contains(&(start + local)),
                    "{kernel:?} deferred a clock path"
                );
            }
            assert!(
                !scheduler.active_nodes.contains(&(start + 6)),
                "{kernel:?} did not compile the independent gate"
            );
            let q = candidate.scoped_net(scope, q).unwrap();
            let display = candidate.scoped_net(scope, display).unwrap();
            assert_eq!(candidate.view.nets[q].signal(1), bits(0, 1));

            for sim in [&mut full, &mut candidate] {
                sim.set_source(0, bits(1, 1));
                sim.settle();
            }
            assert_same(&full, &candidate, "derived clock and independent branch");
            assert_eq!(candidate.view.nets[q].signal(1), bits(1, 1));
            assert_eq!(candidate.view.nets[display].signal(1), bits(0, 1));
        }
    }

    #[test]
    fn a_register_is_scheduled_by_its_clock_and_samples_data_on_the_edge() {
        let mut circuit = Circuit::default();
        let mut register = Node::new(Kind::Register, Point(200, 0), "");
        register.bits = 4;
        let pin = |index: usize| register.transform(register.pins()[index].offset);
        let (data, clock, enable, q) = (pin(0), pin(1), pin(2), pin(3));
        let mut input = Node::new(Kind::Input, data, "");
        input.bits = 4;
        circuit.nodes = vec![
            input,
            Node::new(Kind::Input, clock, ""),
            Node::new(Kind::Power, enable, ""),
            register,
        ];
        for kernel in [Kernel::Dirty, Kernel::Planned] {
            let mut full = Simulator::new(&circuit);
            let mut candidate = Simulator::with_kernel(&circuit, kernel);
            let Scheduler::Dirty(scheduler) = &candidate.scheduler else {
                unreachable!();
            };
            let readers = |point| {
                let net = candidate.scoped_net(0, point).unwrap();
                scheduler.fanout.fans[net].readers
            };
            assert!(matches!(readers(data), Readers::None));
            assert!(matches!(readers(enable), Readers::None));
            assert!(matches!(readers(clock), Readers::Plain(3)));

            for (step, (value, level)) in [(5, 0), (5, 1), (9, 1), (9, 0), (12, 0), (12, 1)]
                .into_iter()
                .enumerate()
            {
                for sim in [&mut full, &mut candidate] {
                    sim.set_source(0, bits(value, 4));
                    sim.set_source(1, bits(level, 1));
                    sim.settle();
                }
                assert_same(&full, &candidate, &format!("{kernel:?} step {step}"));
            }
            assert_eq!(candidate.at(q), bits(12, 4));
        }
    }

    #[test]
    fn a_splitter_passes_a_clock_edge_on_without_a_delay() {
        use logicraft_circuit::bus::Splitter;
        let mut circuit = Circuit::default();
        let source = Point(0, 0);
        let mut splitter = Node::new(Kind::Splitter, Point(100, 0), "");
        splitter.splitter = Some(Box::new(Splitter::new("1".into(), "1".into(), 1)));
        let inverter = Node::new(Kind::Not, Point(100, 200), "");
        let flip_flop = Node::new(Kind::Dff, Point(300, 100), "");
        let pin = |node: &Node, pin: usize| node.transform(node.pins()[pin].offset);
        circuit.wires = vec![
            Wire(source, pin(&splitter, 0)),
            Wire(source, pin(&inverter, 0)),
            Wire(pin(&inverter, 1), pin(&flip_flop, 0)),
            Wire(pin(&splitter, 1), pin(&flip_flop, 1)),
        ];
        let q = pin(&flip_flop, 2);
        circuit.nodes = vec![
            Node::new(Kind::Input, source, ""),
            splitter,
            inverter,
            flip_flop,
        ];
        for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
            let mut sim = Simulator::with_kernel(&circuit, kernel);
            sim.set_source(0, bits(1, 1));
            sim.settle();
            // The edge arrives while the inverter still shows the old level.
            assert_eq!(sim.at(q), bits(1, 1), "{kernel:?}");
        }
    }

    #[test]
    fn chained_splitters_pass_each_lane_on_from_the_net_that_drives_it() {
        use logicraft_circuit::bus::Splitter;
        let pin = |node: &Node, pin: usize| node.transform(node.pins()[pin].offset);
        let splitter = |x: i32, inputs: &str, outputs: &str| {
            let mut node = Node::new(Kind::Splitter, Point(x, 0), "");
            node.splitter = Some(Box::new(Splitter::new(inputs.into(), outputs.into(), 1)));
            node
        };
        let split = splitter(100, "4", "1,1,1,1");
        let join = splitter(300, "1,1,1,1", "2,2");
        let mut source = Node::new(Kind::Input, pin(&split, 0), "");
        source.bits = 4;
        let pull = Node::new(Kind::PullUp, Point(200, 300), "");
        let lane_reader = Node::new(Kind::Not, Point(200, 400), "");
        let mut bus_reader = Node::new(Kind::Not, Point(500, 400), "");
        bus_reader.bits = 2;
        // The last input of the join floats. The pull-up shares lane 1.
        let wires = vec![
            Wire(pin(&split, 1), pin(&join, 0)),
            Wire(pin(&split, 2), pin(&join, 1)),
            Wire(pin(&split, 3), pin(&join, 2)),
            Wire(pin(&split, 2), pin(&pull, 0)),
            Wire(pin(&split, 1), pin(&lane_reader, 0)),
            Wire(pin(&join, 4), pin(&bus_reader, 0)),
        ];
        let (low, high) = (pin(&join, 4), pin(&join, 5));
        let (lane, inverted) = (pin(&lane_reader, 1), pin(&bus_reader, 1));
        let circuit = Circuit {
            nodes: vec![source, split, join, pull, lane_reader, bus_reader],
            wires,
            ..Circuit::default()
        };
        for kernel in [Kernel::Dirty, Kernel::Planned] {
            let mut full = Simulator::new(&circuit);
            let mut candidate = Simulator::with_kernel(&circuit, kernel);
            let values = [
                bits(6, 4),
                bits(5, 4),
                Signal::Z,
                bits(11, 4),
                Signal::Unknown,
            ];
            for (step, value) in values.into_iter().enumerate() {
                for sim in [&mut full, &mut candidate] {
                    sim.set_source(0, value);
                    sim.settle();
                }
                assert_same(&full, &candidate, &format!("{kernel:?} step {step}"));
                let expected = match value {
                    Signal::Bits(value, _) => {
                        [bits(value & 3, 2), bits(!value & 3, 2), bits(!value & 1, 1)]
                    }
                    // Lane 0 floats beside the pulled lane 1.
                    Signal::Z => [
                        Signal::PartialBus {
                            value: 2,
                            driven: 2,
                            width: 2,
                        },
                        Signal::Unknown,
                        Signal::Unknown,
                    ],
                    _ => [Signal::Unknown; 3],
                };
                assert_eq!(
                    [
                        candidate.at(low),
                        candidate.at(inverted),
                        candidate.at(lane)
                    ],
                    expected,
                    "{kernel:?} step {step}"
                );
                // Lane 2 follows the source beside the floating last input.
                let partial = match value {
                    Signal::Bits(value, _) => Signal::PartialBus {
                        value: value >> 2 & 1,
                        driven: 1,
                        width: 2,
                    },
                    other => other,
                };
                assert_eq!(candidate.at(high), partial, "{kernel:?} step {step}");
            }
        }
    }

    #[test]
    fn adjacent_splitter_lanes_compose_into_one_shifted_range() {
        use logicraft_circuit::bus::Splitter;

        let pin = |node: &Node, index: usize| node.transform(node.pins()[index].offset);
        let splitter = |x, inputs: &str, outputs: &str| {
            let mut node = Node::new(Kind::Splitter, Point(x, 0), "");
            node.splitter = Some(Box::new(Splitter::new(inputs.into(), outputs.into(), 1)));
            node
        };
        let split = splitter(100, "64", "16,16,16,16");
        let join = splitter(300, "16,16,16,16", "16-47");
        let window = splitter(500, "32", "8-23");
        let mut input = Node::new(Kind::Input, pin(&split, 0), "");
        input.bits = 64;
        let mut sink = Node::new(Kind::Not, Point(700, 0), "");
        sink.bits = 16;
        let output = pin(&window, 1);
        let wires = (0..4)
            .map(|lane| Wire(pin(&split, lane + 1), pin(&join, lane)))
            .chain([
                Wire(pin(&join, 4), pin(&window, 0)),
                Wire(output, pin(&sink, 0)),
            ])
            .collect();
        let circuit = Circuit {
            nodes: vec![input, split, join, window, sink],
            wires,
            ..Circuit::default()
        };
        let mut full = Simulator::new(&circuit);
        let mut dirty = Simulator::with_kernel(&circuit, Kernel::Dirty);
        let net = dirty.view.connections.topology.pins[3].outputs()[0];
        let wiring = &dirty.view.wiring;
        let [piece] = wiring.pieces(&wiring.routes[wiring.alias[net] as usize]) else {
            panic!("the destination should use one contiguous copy");
        };
        assert_eq!((piece.from, piece.to, piece.mask), (24, 0, 0xffff << 24));

        for (value, driven) in [
            (0x1234_5678_9abc_def0, u64::MAX),
            (0x1234_5678_9bbc_def0, u64::MAX),
            (0xfedc_ba98_7654_3210, 0xffff_fff0_ffff_ffff),
            (0, 0),
        ] {
            for sim in [&mut full, &mut dirty] {
                sim.set_source(0, Signal::from_driven_lanes(value, driven, 64));
                sim.settle();
            }
            assert_same(&full, &dirty, "clipped adjacent splitter lanes");
            assert_eq!(
                dirty.at(output),
                Signal::from_driven_lanes((value >> 24) & 0xffff, (driven >> 24) & 0xffff, 16),
            );
        }
    }

    #[test]
    fn a_pulled_splitter_output_tracks_disjoint_ranges_from_the_same_source() {
        use logicraft_circuit::bus::Splitter;

        let pin = |node: &Node, index: usize| node.transform(node.pins()[index].offset);
        let splitter = |x, inputs: &str, outputs: &str| {
            let mut node = Node::new(Kind::Splitter, Point(x, 0), "");
            node.splitter = Some(Box::new(Splitter::new(inputs.into(), outputs.into(), 1)));
            node
        };
        let split = splitter(100, "64", "0-3,60-63");
        let join = splitter(300, "4,4,4", "12");
        let output = pin(&join, 3);
        let mut source = Node::new(Kind::Input, pin(&split, 0), "");
        source.bits = 64;
        let mut middle = Node::new(Kind::Input, pin(&join, 1), "");
        middle.bits = 4;
        let mut driver = Node::new(Kind::Input, output, "");
        driver.bits = 12;
        let mut pull = Node::new(Kind::PullDown, output, "");
        pull.bits = 12;
        let mut sink = Node::new(Kind::Not, Point(600, 0), "");
        sink.bits = 12;
        let wires = vec![
            Wire(pin(&split, 1), pin(&join, 0)),
            Wire(pin(&split, 2), pin(&join, 2)),
            Wire(output, pin(&sink, 0)),
        ];
        let circuit = Circuit {
            nodes: vec![source, middle, driver, split, join, pull, sink],
            wires,
            ..Circuit::default()
        };
        let mut full = Simulator::new(&circuit);
        let mut dirty = Simulator::with_kernel(&circuit, Kernel::Dirty);
        let known = |source, output| (bits(source, 64), bits(0xa, 4), Signal::Z, bits(output, 12));
        let partial = Signal::from_driven_lanes(0xc << 60, 0xf << 60, 64);
        let cases = [
            known((3 << 60) | 5, 0x3a5),
            known((3 << 60) | (1 << 20) | 5, 0x3a5),
            known((7 << 60) | (1 << 20) | 5, 0x7a5),
            known((7 << 60) | (1 << 20) | 9, 0x7a9),
            (partial, Signal::Z, Signal::Z, bits(0xc00, 12)),
            (partial, Signal::Z, bits(1, 12), Signal::Conflict),
        ];
        for (step, (source, middle, driver, expected)) in cases.into_iter().enumerate() {
            for sim in [&mut full, &mut dirty] {
                sim.set_source(0, source);
                sim.set_source(1, middle);
                sim.set_source(2, driver);
                sim.settle();
            }
            assert_same(&full, &dirty, &format!("step {step}"));
            assert_eq!(dirty.at(output), expected, "step {step}");
        }
    }

    #[test]
    fn splitter_notifications_cross_the_bitmap_summary() {
        use logicraft_circuit::bus::Splitter;

        let pin = |node: &Node, index: usize| node.transform(node.pins()[index].offset);
        let mut circuit = Circuit::default();
        let sources: Vec<_> = (0..65)
            .map(|group| {
                let mut splitter = Node::new(Kind::Splitter, Point(group * 1000, 0), "");
                splitter.splitter = Some(Box::new(Splitter::new("64".into(), "1*64".into(), 1)));
                let mut input = Node::new(Kind::Input, pin(&splitter, 0), "");
                input.bits = 64;
                let index = circuit.nodes.len();
                circuit.nodes.push(input);
                for lane in 1..=64 {
                    let port = pin(&splitter, lane);
                    let gate = Node::new(Kind::Not, Point(port.0 + 200, port.1), "");
                    circuit.wires.push(Wire(port, pin(&gate, 0)));
                    circuit.nodes.push(gate);
                }
                circuit.nodes.push(splitter);
                index
            })
            .collect();
        let mut full = Simulator::new(&circuit);
        let mut dirty = Simulator::with_kernel(&circuit, Kernel::Dirty);
        let Scheduler::Dirty(scheduler) = &dirty.scheduler else {
            unreachable!()
        };
        assert_eq!(scheduler.fanout.wired.len(), 65 * 64);

        let sources = [sources[0], sources[1], sources[64]];
        let cases = [
            [bits(1 << 63, 64), bits(1, 64), bits(1, 64)],
            [bits(1 << 63, 64), bits(1 << 63, 64), bits(1, 64)],
            [
                Signal::Z,
                Signal::from_driven_lanes(1, 1 | (1 << 63), 64),
                Signal::Z,
            ],
            [bits(0, 64), Signal::Conflict, Signal::Z],
        ];
        for (step, signals) in cases.into_iter().enumerate() {
            for sim in [&mut full, &mut dirty] {
                for (source, signal) in sources.into_iter().zip(signals) {
                    sim.set_source(source, signal);
                }
                sim.settle();
            }
            assert_same(&full, &dirty, &format!("step {step}"));
        }
    }

    #[test]
    fn a_bus_transceiver_follows_the_side_its_direction_reads() {
        let mut transceiver = Node::new(Kind::BusTransceiver, Point(200, 0), "");
        transceiver.bits = 1;
        let pin = |pin: usize| transceiver.transform(transceiver.pins()[pin].offset);
        let (direction, bus, lane) = (pin(0), pin(1), pin(2));
        let nodes = vec![
            Node::new(Kind::Input, direction, ""),
            Node::new(Kind::Input, bus, ""),
            Node::new(Kind::Input, lane, ""),
            transceiver,
        ];
        let circuit = Circuit {
            nodes,
            ..Circuit::default()
        };
        let (high, low) = (bits(1, 1), bits(0, 1));
        for kernel in [Kernel::Dirty, Kernel::Planned] {
            let mut full = Simulator::new(&circuit);
            let mut candidate = Simulator::with_kernel(&circuit, kernel);
            let steps = [
                ([high, high, Signal::Z], (high, high)),
                ([high, low, Signal::Z], (low, low)),
                // The lane still holds the level the transceiver drove.
                ([low, Signal::Z, Signal::Z], (Signal::Z, Signal::Z)),
                ([low, Signal::Z, high], (high, high)),
                ([low, Signal::Z, low], (low, low)),
                ([high, Signal::Z, low], (Signal::Z, low)),
                ([high, high, Signal::Z], (high, high)),
                (
                    [Signal::Z, high, Signal::Z],
                    (Signal::Unknown, Signal::Unknown),
                ),
                ([low, Signal::Z, low], (low, low)),
            ];
            for (step, (sources, expected)) in steps.into_iter().enumerate() {
                for sim in [&mut full, &mut candidate] {
                    for (index, source) in sources.into_iter().enumerate() {
                        sim.set_source(index, source);
                    }
                    sim.settle();
                }
                assert_same(&full, &candidate, &format!("{kernel:?} step {step}"));
                assert_eq!((full.at(bus), full.at(lane)), expected, "step {step}");
            }
        }
    }

    #[test]
    fn a_multiplexer_and_a_flip_flop_are_queued_only_by_changes_that_reach_an_output() {
        let pin = |node: &Node, pin: usize| node.transform(node.pins()[pin].offset);
        for inverted_clock in [false, true] {
            let mux = Node::new(Kind::Mux, Point(200, 0), "");
            let mut flip_flop = Node::new(Kind::DffAsync, Point(200, 300), "");
            flip_flop.async_invert = u64::from(inverted_clock) << 2;
            // The selector and the two data inputs, then set, data, clock and clear.
            let mut nodes: Vec<_> = (0..3)
                .map(|index| Node::new(Kind::Input, pin(&mux, index), ""))
                .chain((0..4).map(|index| Node::new(Kind::Input, pin(&flip_flop, index), "")))
                .collect();
            let (second, clock) = (pin(&mux, 2), pin(&flip_flop, 2));
            nodes.extend([mux, flip_flop]);
            let circuit = Circuit {
                nodes,
                ..Circuit::default()
            };
            for kernel in [Kernel::Dirty, Kernel::Planned] {
                let mut full = Simulator::new(&circuit);
                let mut candidate = Simulator::with_kernel(&circuit, kernel);
                let Scheduler::Dirty(scheduler) = &candidate.scheduler else {
                    unreachable!();
                };
                let fan = |point| scheduler.fanout.fans[candidate.scoped_net(0, point).unwrap()];
                let (data, clocked) = (fan(second), fan(clock));
                assert!(matches!(data.readers, Readers::Gated(_)));
                assert!(matches!(clocked.readers, Readers::Clocked(_)));

                let mut random = 1_u64;
                for step in 0..400 {
                    for source in 0..7 {
                        random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
                        let value = match random >> 60 {
                            0 => Signal::Unknown,
                            1 => Signal::Z,
                            // Most steps change one or two inputs.
                            2..=9 => continue,
                            level => bits(level & 1, 1),
                        };
                        full.set_source(source, value);
                        candidate.set_source(source, value);
                    }
                    full.settle();
                    candidate.settle();
                    assert_same(&full, &candidate, &format!("{kernel:?} step {step}"));
                }
            }
        }
    }

    #[test]
    fn dirty_resolves_all_drivers_in_circuit_order() {
        let mut circuit = Circuit::default();
        let bus = Point(0, 0);
        circuit.nodes = (0..3).map(|_| Node::new(Kind::Input, bus, "")).collect();
        let mut sim = Simulator::with_kernel(&circuit, Kernel::Dirty);
        sim.set_source(2, Signal::Unknown);
        sim.settle();
        assert_eq!(sim.at(bus), Signal::Unknown);
        // The changed driver is in the middle of the fold.
        sim.set_source(1, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(bus), Signal::Conflict);
        sim.set_source(0, Signal::Unknown);
        sim.settle();
        assert_eq!(sim.at(bus), Signal::Unknown);
    }
}
