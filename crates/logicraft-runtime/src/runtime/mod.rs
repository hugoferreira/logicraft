use crate::analog::{self, Part as AnalogPart};
use crate::audio::{AudioMonitor, AudioStatus, REFILL_INTERVAL, SpeakerOutput};
use crate::circuit::{Circuit, Kind, Node, NumberFormat, Point, Signal, topology::ROOT_SCOPE};
use crate::peripherals::Peripherals;
use crate::sim::{Instruction, Kernel, SignalTarget, SignalView, Simulator, TruthTable};
use logicraft_circuit::subcircuit::Module;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{
    Arc, Mutex,
    mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
};
use std::time::{Duration, Instant};

/// The fastest rate at which the worker publishes frames to the window.
pub const MAX_SAMPLE_RATE_HZ: u32 = 120;
pub const SAMPLE_RATES_HZ: [u32; 4] = [15, 30, 60, MAX_SAMPLE_RATE_HZ];
pub const SAMPLE_INTERVAL: Duration =
    Duration::from_nanos(1_000_000_000 / MAX_SAMPLE_RATE_HZ as u64);
pub const DEFAULT_DIGITAL_KERNEL: Kernel = Kernel::Dirty;
const CLOCK_RETRY_INTERVAL: Duration = Duration::from_millis(1);
// Group closely spaced edges into one worker wake. Commands, publishing and
// audio retain their separate deadlines and can interrupt this wait.
const MIN_EDGE_WAIT: Duration = Duration::from_millis(2);
const TELNET_POLL_INTERVAL: Duration = Duration::from_millis(10);
const ANALOG_BATCH_INTERVAL: Duration = Duration::from_millis(8);
const CLOCK_SLICE: Duration = Duration::from_millis(3);
const MAX_CLOCK_LAG: Duration = Duration::from_millis(100);
pub const HISTORY_LENGTH: usize = 96;
pub const MAX_HISTORY_LENGTH: usize = 2048;
/// Maximum additional digital scope channels beyond the automatic traces.
pub const MAX_ADDED_NET_TRACES: usize = 128;

#[derive(Clone)]
pub struct TraceChannel {
    pub label: String,
    pub bits: u8,
    pub format: NumberFormat,
    target: TraceTarget,
    binding: Option<(Vec<usize>, Point)>,
}

#[derive(Clone, PartialEq, Eq)]
enum TraceTarget {
    Root(usize),
    // Resolved net indices are valid until circuit replacement resets the channels.
    Net { scope: usize, net: usize },
}

impl TraceChannel {
    pub fn root(index: usize, node: &Node) -> Self {
        Self {
            label: node.display_label().to_owned(),
            bits: node.bits,
            format: node.number_format,
            target: TraceTarget::Root(index),
            binding: None,
        }
    }

    pub fn net(label: String, bits: u8, scope: usize, net: usize) -> Self {
        Self {
            label,
            bits,
            format: NumberFormat::Automatic,
            target: TraceTarget::Net { scope, net },
            binding: None,
        }
    }

    /// Whether this channel is a net added through the scope, rather than
    /// an input, output or clock recorded from the circuit.
    pub fn is_added_net(&self) -> bool {
        self.added_net().is_some()
    }

    /// The root component used by an automatic trace.
    pub fn root_component(&self) -> Option<usize> {
        match self.target {
            TraceTarget::Root(index) => Some(index),
            TraceTarget::Net { .. } => None,
        }
    }

    /// The instance scope and net index of a custom channel.
    pub fn added_net(&self) -> Option<(usize, usize)> {
        match self.target {
            TraceTarget::Root(_) => None,
            TraceTarget::Net { scope, net } => Some((scope, net)),
        }
    }

    pub fn value(&self, signal: Signal) -> String {
        signal.display_as(self.format)
    }
}

mod trigger;
use logicraft_trace::TraceHistory;
pub use logicraft_trace::TraceRows;
use trigger::Detector;
pub use trigger::{TriggerSpec, Triggered};

#[derive(Clone, Default)]
pub struct AnalogFrame {
    sample: analog::Sample,
    pub triggered: Option<Triggered<AnalogFrame>>,
}

impl From<analog::Sample> for AnalogFrame {
    fn from(sample: analog::Sample) -> Self {
        Self {
            sample,
            triggered: None,
        }
    }
}

impl std::ops::Deref for AnalogFrame {
    type Target = analog::Sample;

    fn deref(&self) -> &Self::Target {
        &self.sample
    }
}

#[derive(Clone, Default)]
pub struct SimulationFrame {
    pub analog: Option<Arc<AnalogFrame>>,
    pub signals: SignalView,
    pub trace: TraceRows,
    pub trace_channels: Arc<Vec<TraceChannel>>,
    pub trace_times: Vec<f64>,
    pub trace_capacity: usize,
    pub instructions: Option<VecDeque<Instruction>>,
    pub updates: u64,
    pub clock_limited: bool,
    pub audio_status: AudioStatus,
    /// The latest digital record retained by the worker's trigger.
    pub triggered: Option<Triggered<SimulationFrame>>,
    revision: u64,
    serial: u64,
}

impl SimulationFrame {
    pub fn without_node(
        &self,
        index: usize,
        previous_count: usize,
        timing_column: Option<usize>,
    ) -> Self {
        let mut preview = self.clone();
        preview.triggered = None;
        preview.signals.remove_root_node(index, previous_count);
        if let Some(column) = timing_column {
            if column < preview.trace_channels.len() {
                Arc::make_mut(&mut preview.trace_channels).remove(column);
            }
            preview.trace.remove_column(column);
        }
        preview
    }
}

pub enum Command {
    Replace {
        circuit: Circuit,
        preserve: bool,
    },
    Restart,
    UpdateRectangle(usize, Box<Node>),
    Run(bool),
    CaptureAudio(Option<Arc<AudioMonitor>>),
    SetKernel(Kernel),
    /// Frames published per second while the simulation changes.
    SampleRate(u32),
    MountSdImage {
        image: String,
        open: logicraft_digital::sdcard::ImageFactory,
    },
    PatchRam {
        scope: usize,
        node: usize,
        start: u32,
        image: crate::rom::RomImage,
    },
    Step,
    StepClock {
        instance: Arc<[usize]>,
        node: usize,
        /// If present, toggle only from this source level.
        when_high: Option<bool>,
    },
    ToggleAnalogSwitch(usize),
    AnalogSwitchPressed(usize, bool),
    AddAnalogTrace(analog::TraceChannel),
    RemoveAnalogTrace(usize),
    ClearAnalogTraces,
    ShowAnalogFlow(bool),
    Pulse(usize),
    InstanceClockPulse {
        instance: Vec<usize>,
        node: usize,
    },
    ToggleInput(usize),
    ToggleBit(usize, u8),
    InstanceToggleBit {
        instance: Vec<usize>,
        node: usize,
        bit: u8,
    },
    ButtonPressed(usize, bool),
    InstanceButtonPressed {
        instance: Vec<usize>,
        node: usize,
        pressed: bool,
    },
    KeypadTone(usize, Option<u8>),
    InstanceKeypadTone {
        instance: Vec<usize>,
        node: usize,
        key: Option<u8>,
    },
    SetInput(usize, Signal),
    InstanceInputs {
        instance: Vec<usize>,
        /// A missing value toggles a one-bit input.
        changes: Vec<(usize, Option<Signal>)>,
    },
    PeripheralBytes(usize, Vec<u8>),
    KeyboardInput {
        instance: Vec<usize>,
        component: usize,
        bytes: Vec<u8>,
        matrix: Option<u64>,
    },
    ShowTrace(bool),
    ObserveScope(Vec<usize>),
    TraceDepth(usize),
    SetTrigger(Option<TriggerSpec>),
    TraceCpu(Option<(Vec<usize>, usize)>),
    TraceNet {
        instance: Vec<usize>,
        point: Point,
        label: String,
    },
    /// Drops one added-net digital trace by channel, keeping the other
    /// channels and their recorded rows. Built-in channels are ignored.
    RemoveDigitalTrace(usize),
}

struct Request {
    command: Command,
    revision: u64,
    serial: u64,
}

type Latest = Arc<Mutex<Option<Arc<SimulationFrame>>>>;

pub struct Runtime {
    sender: Sender<Request>,
    latest: Latest,
    audio_monitor: Arc<AudioMonitor>,
    revision: u64,
    serial: u64,
    #[cfg(any(test, feature = "manual"))]
    manual: Option<Engine>,
}

impl Runtime {
    #[cfg(test)]
    pub fn new(circuit: Circuit) -> Self {
        Self::spawn(circuit, false, || {})
    }

    pub fn spawn(
        circuit: Circuit,
        audio_enabled: bool,
        on_frame: impl Fn() + Send + 'static,
    ) -> Self {
        let (sender, receiver) = mpsc::channel();
        let latest = Latest::default();
        let worker_latest = Arc::clone(&latest);
        let audio_monitor = Arc::new(AudioMonitor::default());
        let worker_audio = Arc::clone(&audio_monitor);
        std::thread::Builder::new()
            .name("circuit simulator".into())
            .spawn(move || {
                run_worker(
                    circuit,
                    receiver,
                    worker_latest,
                    audio_enabled,
                    worker_audio,
                    on_frame,
                )
            })
            .expect("start circuit simulator");
        Self {
            sender,
            latest,
            audio_monitor,
            revision: 0,
            serial: 1,
            #[cfg(any(test, feature = "manual"))]
            manual: None,
        }
    }

    pub fn send(&mut self, command: Command) {
        if matches!(command, Command::Replace { .. } | Command::Restart) {
            self.revision += 1;
        }
        self.serial += 1;
        let request = Request {
            command,
            revision: self.revision,
            serial: self.serial,
        };
        #[cfg(any(test, feature = "manual"))]
        if let Some(engine) = &mut self.manual {
            engine.handle(request, engine.now);
            publish(&self.latest, engine.frame());
            engine.trigger.release();
            return;
        }
        self.sender
            .send(request)
            .expect("circuit simulator stopped");
    }

    pub fn sample(&self) -> Option<Arc<SimulationFrame>> {
        let guard = self.latest.try_lock().ok()?;
        let frame = guard.as_ref()?;
        (frame.revision == self.revision).then(|| Arc::clone(frame))
    }

    pub fn audio_monitor(&self) -> &AudioMonitor {
        &self.audio_monitor
    }

    /// Controls speaker capture without opening a host device. A running
    /// playback stream keeps its own monitor and ignores this command.
    pub fn set_audio_capture(&mut self, enabled: bool) {
        self.send(Command::CaptureAudio(
            enabled.then(|| Arc::clone(&self.audio_monitor)),
        ));
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_current(&self, frame: &SimulationFrame) -> bool {
        frame.revision == self.revision && frame.serial == self.serial
    }

    #[cfg(any(test, feature = "manual"))]
    pub fn manual(circuit: Circuit) -> Self {
        let (sender, _) = mpsc::channel();
        let engine = Engine::new(circuit, false);
        let latest = Latest::default();
        publish(&latest, engine.frame());
        Self {
            sender,
            latest,
            audio_monitor: Arc::new(AudioMonitor::default()),
            revision: 0,
            serial: 1,
            manual: Some(engine),
        }
    }

    #[cfg(any(test, feature = "manual"))]
    pub fn advance(&mut self, now: f64) -> Option<f64> {
        let engine = self.manual.as_mut().unwrap();
        engine.now = now;
        let delay = engine.advance(now, None);
        engine.refill_audio(now, delay);
        publish(&self.latest, engine.frame());
        engine.trigger.release();
        delay
    }

    #[cfg(any(test, feature = "manual"))]
    pub fn set_time(&mut self, now: f64) {
        self.manual.as_mut().unwrap().now = now;
    }

    #[cfg(any(test, feature = "manual"))]
    pub fn next_edge(&self) -> f64 {
        self.manual.as_ref().unwrap().clocks.paced[0]
            .deadline
            .unwrap()
    }
}

type TruthResult = Result<TruthTable, &'static str>;

#[derive(Default)]
pub struct TruthTask {
    pending: Option<((u64, usize), Receiver<TruthResult>)>,
}

impl TruthTask {
    pub fn poll(&mut self, revision: u64, circuit: &Circuit) -> Option<TruthResult> {
        self.poll_job((revision, 0), || {
            let circuit = circuit.clone();
            move || TruthTable::analyze(&circuit)
        })
    }

    pub fn poll_module(
        &mut self,
        revision: u64,
        tab: usize,
        module: &Arc<Module>,
        overrides: Option<&BTreeMap<u64, u64>>,
    ) -> Option<TruthResult> {
        self.poll_job((revision, tab), || {
            let module = Arc::clone(module);
            let overrides = overrides.cloned();
            move || TruthTable::analyze_module(&module, overrides.as_ref())
        })
    }

    fn poll_job<F: FnOnce() -> TruthResult + Send + 'static>(
        &mut self,
        key: (u64, usize),
        prepare: impl FnOnce() -> F,
    ) -> Option<TruthResult> {
        if let Some((running_key, receiver)) = &self.pending {
            let finished = match receiver.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Err("Truth table calculation stopped."),
            };
            let matches = *running_key == key;
            self.pending = None;
            if matches {
                return Some(finished);
            }
        }
        let (sender, receiver) = mpsc::channel();
        let analyze = prepare();
        if std::thread::Builder::new()
            .name("truth table".into())
            .spawn(move || {
                let _ = sender.send(analyze());
            })
            .is_err()
        {
            return Some(Err("Could not start truth table calculation."));
        }
        self.pending = Some((key, receiver));
        None
    }
}

struct Clock {
    index: usize,
    seed: (u64, bool),
    durations: [f64; 2],
    deadline: Option<f64>,
}

impl Clock {
    fn duration(&self, level: Signal) -> f64 {
        self.durations[usize::from(level == Signal::Bits(1, 1))]
    }
}

#[derive(Default)]
struct Clocks {
    all: Vec<usize>,
    paced: Vec<Clock>,
    unpaced: Vec<usize>,
}

impl Clocks {
    fn new(sim: &Simulator) -> Self {
        let mut clocks = Self::default();
        for (index, node) in sim.clock_nodes() {
            clocks.all.push(index);
            if !node.realtime {
                continue;
            }
            if node.clock_unpaced() {
                clocks.unpaced.push(index);
            } else {
                clocks.paced.push(Clock {
                    index,
                    seed: (node.initial, node.high_z),
                    durations: node.clock_durations(),
                    deadline: None,
                });
            }
        }
        clocks
    }

    fn preserve_phase(&mut self, old: &Self, indices: impl Iterator<Item = Option<usize>>) {
        for (clock, index) in self.paced.iter_mut().zip(indices) {
            if let Some(old) = index
                .and_then(|index| old.index_of(index))
                .map(|slot| &old.paced[slot])
                && old.durations == clock.durations
                && old.seed == clock.seed
            {
                clock.deadline = old.deadline;
            }
        }
    }

    fn index_of(&self, node: usize) -> Option<usize> {
        self.paced
            .binary_search_by_key(&node, |clock| clock.index)
            .ok()
    }

    fn deadline_for(&self, node: usize) -> Option<f64> {
        self.paced[self.index_of(node)?].deadline
    }

    fn shift(&mut self, by: f64) {
        for deadline in self
            .paced
            .iter_mut()
            .filter_map(|clock| clock.deadline.as_mut())
        {
            *deadline += by;
        }
    }

    fn arm(&mut self, sim: &Simulator, now: f64) {
        for clock in &mut self.paced {
            if clock.deadline.is_none() {
                clock.deadline = Some(now + clock.duration(sim.source_value(clock.index)));
            }
        }
    }
}

struct Engine {
    analog_flow: bool,
    analog: Option<analog::Solver>,
    analog_wall_time: f64,
    circuit: Circuit,
    sim: Simulator,
    audio: Option<SpeakerOutput>,
    /// Solution index and gain per volt of each audible analog speaker.
    analog_speakers: Vec<(Option<usize>, f32)>,
    peripherals: Peripherals,
    network: bool,
    clocks: Clocks,
    timing: Arc<Vec<TraceChannel>>,
    visible_scope: Option<Vec<usize>>,
    observed_nets: Option<Arc<[usize]>>,
    trace_readers: Vec<Option<SignalTarget>>,
    timing_limit: usize,
    trace: TraceHistory,
    capture_trace: bool,
    trace_capacity: usize,
    trigger: Detector,
    triggered: Option<Triggered<SimulationFrame>>,
    analog_triggered: Option<Triggered<AnalogFrame>>,
    analog_trace_time: Option<f64>,
    updates: u64,
    running: bool,
    paused_at: Option<f64>,
    clock_limited: bool,
    sample_interval: Duration,
    revision: u64,
    serial: u64,
    #[cfg(any(test, feature = "manual"))]
    now: f64,
}

impl Engine {
    fn new(circuit: Circuit, network: bool) -> Self {
        let mut analog = circuit
            .analog
            .map(|settings| analog::Solver::new(&circuit, settings));
        if let Some(solver) = &mut analog {
            solver.advance();
        }
        let mut sim = if analog.is_some() {
            Simulator::with_kernel(&Circuit::default(), DEFAULT_DIGITAL_KERNEL)
        } else {
            Simulator::with_kernel(&circuit, DEFAULT_DIGITAL_KERNEL)
        };
        let peripherals = Peripherals::build(&mut sim, Peripherals::default(), network, false);
        let (timing, trace_readers) = timing_channels(&circuit, &sim);
        Self {
            analog_flow: false,
            analog,
            analog_wall_time: 0.0,
            clocks: Clocks::new(&sim),
            timing_limit: timing.len() + MAX_ADDED_NET_TRACES,
            timing: Arc::new(timing),
            visible_scope: None,
            observed_nets: None,
            trace_readers,
            circuit,
            sim,
            audio: None,
            analog_speakers: Vec::new(),
            peripherals,
            network,
            trace: TraceHistory::default(),
            capture_trace: false,
            trace_capacity: HISTORY_LENGTH,
            trigger: Detector::default(),
            triggered: None,
            analog_triggered: None,
            analog_trace_time: None,
            updates: 0,
            running: true,
            paused_at: None,
            clock_limited: false,
            sample_interval: SAMPLE_INTERVAL,
            revision: 0,
            serial: 1,
            #[cfg(any(test, feature = "manual"))]
            now: 0.0,
        }
    }

    fn handle(&mut self, request: Request, now: f64) {
        self.serial = request.serial;
        self.revision = request.revision;
        match request.command {
            Command::Replace { circuit, preserve } => self.replace(circuit, preserve, false, now),
            Command::Restart => self.replace(self.circuit.clone(), false, true, now),
            Command::SetKernel(kernel) => self.sim.set_kernel(kernel),
            Command::CaptureAudio(monitor) => match monitor {
                Some(monitor) if self.audio.is_none() => {
                    self.audio = Some(SpeakerOutput::capture_only(monitor));
                    self.configure_audio(now);
                }
                None if self
                    .audio
                    .as_ref()
                    .is_some_and(SpeakerOutput::is_capture_only) =>
                {
                    self.audio = None;
                    self.analog_speakers.clear();
                }
                _ => {}
            },
            Command::SampleRate(hz) => {
                self.sample_interval = Duration::from_secs(1) / hz.clamp(1, MAX_SAMPLE_RATE_HZ);
            }
            Command::TraceCpu(target) => self.sim.trace_cpu(target),
            Command::PatchRam {
                scope,
                node,
                start,
                image,
            } => {
                self.sim.patch_ram(scope, node, start, &image);
                self.settle(now);
            }
            Command::MountSdImage { image, open } => {
                self.sim.mount_sd_image(image, open);
                self.settle(now);
            }
            Command::Run(running) => {
                if self.running && !running {
                    self.paused_at = Some(now);
                } else if !self.running
                    && running
                    && let Some(pause) = self.paused_at.take()
                {
                    self.shift_schedules((now - pause).max(0.0));
                }
                if self.running != running {
                    self.analog_wall_time = now;
                    self.running = running;
                    self.restart_audio(now);
                }
                self.clock_limited = false;
            }
            Command::ToggleAnalogSwitch(index) => {
                let Some(node) = self.circuit.nodes.get(index) else {
                    return;
                };
                let Kind::Analog(part) = node.kind else {
                    return;
                };
                let positions = node.analog.toggle_positions(part);
                if positions == 0 {
                    return;
                }
                let position = if node.initial >= positions {
                    0
                } else {
                    (node.initial + 1) % positions
                };
                self.set_analog_switch(index, position);
            }
            Command::AnalogSwitchPressed(index, pressed) => {
                if let Some(node) = self.circuit.nodes.get(index)
                    && node.kind == Kind::Analog(AnalogPart::PushSwitch)
                {
                    self.set_analog_switch(index, u64::from(pressed));
                }
            }
            Command::AddAnalogTrace(channel) => {
                if let Some(solver) = &mut self.analog {
                    solver.add_trace(channel);
                }
                self.restart_trigger();
            }
            Command::RemoveAnalogTrace(slot) => {
                if let Some(solver) = &mut self.analog {
                    solver.remove_trace(slot);
                }
                self.restart_trigger();
            }
            Command::ShowAnalogFlow(show) => self.analog_flow = show,
            Command::ClearAnalogTraces => {
                if let Some(solver) = &mut self.analog {
                    solver.set_traces(Default::default());
                }
                self.restart_trigger();
            }
            Command::SetTrigger(spec) => {
                self.trigger.arm(spec);
                self.restart_trigger();
            }
            Command::Step if self.analog.is_some() => {
                self.running = false;
                if let Some(solver) = &mut self.analog
                    && solver.advance()
                {
                    self.updates += 1;
                }
            }
            Command::Step => {
                self.pause_for_step(now);
                for &index in &self.clocks.all {
                    self.sim.toggle_clock(index);
                }
                self.settle(now);
                self.restart_audio(now);
            }
            Command::StepClock {
                instance,
                node,
                when_high,
            } => {
                let Some(index) = self.sim.instance_clock_index(&instance, node) else {
                    return;
                };
                self.pause_for_step(now);
                if when_high.is_none_or(|high| {
                    self.sim.source_value(index) == Signal::Bits(u64::from(high), 1)
                }) {
                    self.sim.toggle_clock(index);
                    self.settle(now);
                    self.restart_audio(now);
                }
            }
            Command::Pulse(index) => {
                if !self.toggle_input(index) {
                    return;
                }
                self.finish_clock_pulse(now, index, self.sim.source_value(index));
            }
            Command::InstanceClockPulse { instance, node } => {
                if let Some((index, level)) = self.sim.pulse_instance_clock(&instance, node) {
                    self.finish_clock_pulse(now, index, level);
                }
            }
            Command::ToggleInput(index) => {
                if !self.toggle_input(index) {
                    return;
                }
                self.settle(now);
                self.restart_clock_audio(now, index);
            }
            Command::ToggleBit(node, bit) => self.toggle_control_bit(ROOT_SCOPE, node, bit, now),
            Command::InstanceToggleBit {
                instance,
                node,
                bit,
            } => {
                if let Some(scope) = self.sim.scope(&instance) {
                    self.toggle_control_bit(scope, node, bit, now);
                }
            }
            Command::SetInput(index, signal) => {
                self.sim.set_source(index, signal);
                self.settle(now);
                self.restart_clock_audio(now, index);
            }
            Command::InstanceInputs { instance, changes } => {
                if let Some(scope) = self.sim.scope(&instance) {
                    // For depth D and W changes, dispatch is O(D + W) expected time,
                    // excluding propagation. Resolving the path can use O(D) scratch.
                    for (node, value) in changes {
                        if self.sim.drive_local_input((scope, node), value) {
                            self.settle(now);
                        }
                    }
                }
            }
            Command::ButtonPressed(index, pressed) => {
                self.sim.press_button(index, pressed);
                self.settle(now);
            }
            Command::InstanceButtonPressed {
                instance,
                node,
                pressed,
            } => {
                if self.sim.press_instance_button(&instance, node, pressed) {
                    self.settle(now);
                }
            }
            Command::KeypadTone(index, key) => self.play_keypad_tone(index, key, now),
            Command::InstanceKeypadTone {
                instance,
                node,
                key,
            } => {
                if let Some(scope) = self.sim.scope(&instance)
                    && let Some(index) = self.sim.runtime_index((scope, node))
                {
                    self.play_keypad_tone(index, key, now);
                }
            }
            Command::ShowTrace(show) => {
                if show && !self.capture_trace {
                    self.capture_trace = true;
                    self.reset_trace(now);
                } else {
                    self.capture_trace = show;
                }
            }
            Command::ObserveScope(instance) => {
                if self.visible_scope.as_ref() != Some(&instance) {
                    self.observed_nets = self.sim.observed_nets(&instance);
                    self.visible_scope = Some(instance);
                }
            }
            Command::TraceDepth(depth) => {
                self.trace_capacity = depth.clamp(HISTORY_LENGTH, MAX_HISTORY_LENGTH);
                self.trace.trim(self.trace_capacity);
                self.restart_trigger();
            }
            Command::TraceNet {
                instance,
                point,
                label,
            } => {
                if self.add_digital_trace(instance, point, label) {
                    self.reset_trace(now);
                }
            }
            Command::RemoveDigitalTrace(column) => self.remove_digital_trace(column),
            Command::PeripheralBytes(index, bytes) => {
                self.peripherals.enqueue(&mut self.sim, index, &bytes);
            }
            Command::KeyboardInput {
                instance,
                component,
                bytes,
                matrix,
            } => {
                let scope = if instance.is_empty() {
                    Some(0)
                } else {
                    self.sim.scope(&instance)
                };
                if let Some(scope) = scope
                    && let Some(index) = self.peripherals.send_keys(
                        &mut self.sim,
                        (scope, component),
                        &bytes,
                        matrix,
                    )
                {
                    self.settle(now);
                    self.restart_clock_audio(now, index);
                }
            }
            Command::UpdateRectangle(index, node) => {
                // Keep the edit baseline current without disturbing the running circuit.
                self.circuit.nodes[index] = *node;
            }
        }
    }

    fn set_analog_switch(&mut self, index: usize, position: u64) {
        if let Some(solver) = &self.analog
            && self.circuit.nodes[index].initial != position
        {
            self.circuit.nodes[index].initial = position;
            let mut next = solver.after_switch(&self.circuit);
            next.advance();
            self.analog = Some(next);
            self.resolve_analog_speakers();
            self.updates += 1;
        }
    }

    fn replace(&mut self, circuit: Circuit, preserve: bool, restart: bool, now: f64) {
        let was_analog = self.analog.is_some();
        let traces = self.analog.as_ref().map(|solver| {
            solver.trace_channels().clone().map(|channel| {
                let mut channel = channel?;
                if let analog::TraceTarget::Current(index) = channel.target {
                    let old = self.circuit.nodes.get(index)?;
                    let matches_node = |node: &Node| node.kind == old.kind && node.pos == old.pos;
                    if self
                        .circuit
                        .nodes
                        .iter()
                        .filter(|node| matches_node(node))
                        .count()
                        != 1
                    {
                        return None;
                    }
                    let mut candidates = circuit
                        .nodes
                        .iter()
                        .enumerate()
                        .filter(|(_, node)| matches_node(node));
                    let (index, _) = candidates.next()?;
                    if candidates.next().is_some() {
                        return None;
                    }
                    channel.target = analog::TraceTarget::Current(index);
                }
                Some(channel)
            })
        });
        self.analog = circuit.analog.map(|settings| {
            let mut solver = analog::Solver::new(&circuit, settings);
            solver.advance();
            if let Some(traces) = traces {
                solver.set_traces(traces);
            }
            solver
        });
        self.analog_wall_time = now;
        let positions = preserve
            .then(|| crate::circuit::EditPositions::for_reuse(&self.circuit.nodes, &circuit.nodes));
        let sim = if self.analog.is_some() {
            Simulator::with_kernel(&Circuit::default(), self.sim.kernel())
        } else if let Some(positions) = positions.as_ref().filter(|_| !was_analog) {
            self.sim
                .after_edit_with_positions(&self.circuit, &circuit, positions)
        } else {
            Simulator::with_kernel(&circuit, self.sim.kernel())
        };
        let mut clocks = Clocks::new(&sim);
        if let Some(positions) = positions
            .as_ref()
            .filter(|_| !was_analog && self.analog.is_none())
        {
            let indices = self
                .sim
                .previous_clock_indices(&sim, &self.circuit, &circuit, positions);
            clocks.preserve_phase(&self.clocks, indices);
        } else if !preserve {
            self.paused_at = None;
        }
        self.clocks = clocks;
        self.sim = sim;
        self.observed_nets = self
            .visible_scope
            .as_deref()
            .and_then(|scope| self.sim.observed_nets(scope));
        let (timing, readers) = timing_channels(&circuit, &self.sim);
        self.timing_limit = timing.len() + MAX_ADDED_NET_TRACES;
        let bindings = restart.then(|| Arc::clone(&self.timing));
        self.timing = Arc::new(timing);
        self.trace_readers = readers;
        if let Some(channels) = bindings {
            for channel in channels.iter() {
                if let Some((instance, point)) = &channel.binding {
                    self.add_digital_trace(instance.clone(), *point, channel.label.clone());
                }
            }
            // The document is unchanged. If a binding no longer resolves,
            // channel positions may have shifted, so disarm its trigger.
            if self.timing.len() != channels.len() && self.analog.is_none() {
                self.trigger.arm(None);
            }
        }
        self.peripherals = Peripherals::build(
            &mut self.sim,
            std::mem::take(&mut self.peripherals),
            self.network,
            preserve,
        );
        self.circuit = circuit;
        self.configure_audio(now);
        self.updates = 0;
        self.clock_limited = false;
        self.reset_trace(now);
    }

    /// Queues a single-bit input change in amortized O(1) time with one extra queue slot.
    fn toggle_input(&mut self, index: usize) -> bool {
        let node = &self.circuit.nodes[index];
        if node.bits != 1 {
            return false;
        }
        let value = node.next_single_bit_value(self.sim.source_value(index));
        self.sim.set_source(index, value);
        true
    }

    /// Resolves the scoped control and queues the toggle in amortized O(1)
    /// time and O(1) scratch, excluding settling the circuit.
    fn toggle_control_bit(&mut self, scope: usize, node: usize, bit: u8, now: f64) {
        if self.sim.toggle_control_bit((scope, node), bit) {
            self.settle(now);
        }
    }

    fn settle(&mut self, now: f64) {
        self.sim.settle();
        self.peripherals.observe(&self.sim, now);
        if let Some(audio) = &mut self.audio {
            audio.update_level(&self.sim);
            if self.running && audio.can_resume_oscillator(&self.sim) {
                audio.restart(&self.sim, now, true, |index| {
                    self.clocks.deadline_for(index)
                });
            }
        }
        self.updates += 1;
        self.record(now);
    }

    /// Finds the nets of the analog circuit's speakers and returns the
    /// largest buffer they ask for.
    fn resolve_analog_speakers(&mut self) -> Option<u16> {
        self.analog_speakers.clear();
        let solver = self.analog.as_ref()?;
        let mut buffer_ms = None;
        for node in &self.circuit.nodes {
            if node.kind != Kind::Analog(AnalogPart::Speaker) || node.analog.extra(0) <= 0.0 {
                continue;
            }
            let Some(pin) = node.pins().first().map(|pin| node.transform(pin.offset)) else {
                continue;
            };
            let Some(index) = solver.voltage_index(pin) else {
                continue;
            };
            let gain = node.analog.extra(0) / 100.0 / node.analog.value();
            self.analog_speakers.push((index, gain as f32));
            buffer_ms = buffer_ms.max(Some(node.analog.extra(1) as u16));
        }
        buffer_ms
    }

    fn configure_audio(&mut self, now: f64) {
        if self.analog.is_some() {
            let buffer_ms = self.resolve_analog_speakers();
            if let Some(audio) = &mut self.audio {
                audio.configure_analog(buffer_ms, now, self.running);
            }
        } else if let Some(audio) = &mut self.audio {
            self.analog_speakers.clear();
            audio.configure(&self.sim, now, self.running, |index| {
                self.clocks.deadline_for(index)
            });
        }
    }

    fn restart_audio(&mut self, now: f64) {
        if self.analog.is_some() {
            self.configure_audio(now);
        } else if let Some(audio) = &mut self.audio {
            audio.restart(&self.sim, now, self.running, |index| {
                self.clocks.deadline_for(index)
            });
        }
    }

    fn play_keypad_tone(&mut self, index: usize, key: Option<u8>, now: f64) {
        self.peripherals.keypad_button(
            &mut self.sim,
            index,
            key,
            self.paused_at.unwrap_or(now),
            self.running,
        );
        self.settle(now);
    }

    fn pause_for_step(&mut self, now: f64) {
        if self.running {
            self.paused_at = Some(now);
        }
        self.running = false;
        self.clock_limited = false;
        for clock in &mut self.clocks.paced {
            clock.deadline = None;
        }
    }

    /// For C paced clocks, finds and sets the next deadline in O(log(C + 1))
    /// time and O(1) space before settling and updating audio.
    fn finish_clock_pulse(&mut self, now: f64, index: usize, level: Signal) {
        if let Some(slot) = self.clocks.index_of(index) {
            let clock = &mut self.clocks.paced[slot];
            clock.deadline = self.running.then(|| now + clock.duration(level));
        }
        self.settle(now);
        self.restart_clock_audio(now, index);
    }

    fn restart_clock_audio(&mut self, now: f64, index: usize) {
        if self.audio.as_ref().and_then(SpeakerOutput::clock_index) == Some(index) {
            self.restart_audio(now);
        }
    }

    // Resolving the binding uses the simulator's scope and net indexes.
    // Deduplication scans C channels in O(C) time and retains O(D) space
    // for a new binding at instance depth D.
    fn add_digital_trace(&mut self, instance: Vec<usize>, point: Point, label: String) -> bool {
        let scope = if instance.is_empty() { Some(0) } else { self.sim.scope(&instance) };
        let Some(scope) = scope else { return false };

        let Some(net) = self.sim.read_net(scope, point) else {
            return false;
        };
        if self.timing.len() >= self.timing_limit
            || self
                .timing
                .iter()
                .any(|channel| channel.added_net() == Some((scope, net.index)))
        {
            return false;
        }
        let mut channel = TraceChannel::net(label, net.width().unwrap_or(1), scope, net.index);
        channel.binding = Some((instance, point));
        Arc::make_mut(&mut self.timing).push(channel);
        self.trace_readers.push(Some(SignalTarget::Net(net.index)));
        true
    }

    fn reset_trace(&mut self, now: f64) {
        self.trace = TraceHistory::default();
        self.restart_trigger();
        self.record(now);
    }

    /// Drops one added-net trace from the capture. The other channels keep
    /// their recorded rows and timestamps; only the removed column goes. A
    /// trigger armed on the removed channel is disarmed and its retained
    /// record dropped; a trigger on a later channel follows that channel,
    /// and a retained record keeps its remaining columns.
    /// With C channels and R rows across both captures, compaction takes
    /// O(C × (R + 1)) time and O(1) auxiliary space. Copy-on-write can add
    /// O(B) time and space for B bytes of owned data in shared channel lists
    /// and the retained frame, including its signals and instruction history.
    fn remove_digital_trace(&mut self, column: usize) {
        if !self
            .timing
            .get(column)
            .is_some_and(TraceChannel::is_added_net)
        {
            return;
        }
        Arc::make_mut(&mut self.timing).remove(column);
        self.trace_readers.remove(column);
        self.trace.remove_column(column);
        if let Some(spec) = self.trigger.spec() {
            if spec.channel == column {
                self.trigger.arm(None);
                self.triggered = None;
            } else if spec.channel > column {
                self.trigger.shift_channel_left();
            }
        }
        if let Some(triggered) = &mut self.triggered {
            let frame = Arc::make_mut(&mut triggered.frame);
            Arc::make_mut(&mut frame.trace_channels).remove(column);
            frame.trace.remove_column(column);
        }
    }

    /// Discards retained records and the trigger's view of earlier samples.
    fn restart_trigger(&mut self) {
        self.trigger.restart();
        self.triggered = None;
        self.analog_triggered = None;
        self.analog_trace_time = None;
    }

    fn record(&mut self, now: f64) {
        if !self.capture_trace || self.timing.is_empty() {
            return;
        }
        let values = self
            .trace_readers
            .iter()
            .map(|&target| self.sim.sample_target(target));
        self.trace.push(now, self.trace_capacity, values);
        let Some(spec) = self.trigger.spec() else {
            return;
        };
        let value = match self.trace_readers.get(spec.channel) {
            Some(&target) => match self.sim.sample_target(target) {
                Signal::Bits(value, 1) => Some(value as f64),
                _ => None,
            },
            None => None,
        };
        if self.trigger.sample(value) {
            // The retained frame must not carry the previous record.
            self.triggered = None;
            self.triggered = Some(Triggered {
                frame: Arc::new(self.frame()),
                arming: spec.arming,
            });
        }
    }

    fn shift_schedules(&mut self, by: f64) {
        self.clocks.shift(by);
        self.peripherals.shift(by);
    }

    fn advance(&mut self, now: f64, stop: Option<Instant>) -> Option<f64> {
        const EDGE_BUDGET: usize = 512;
        const CLOCK_POLL_EDGES: usize = 16;
        if !self.running {
            return None;
        }
        if let Some(solver) = &mut self.analog {
            if !solver.active() {
                return None;
            }
            let step = self.circuit.analog.unwrap().step();
            let interval = step.max(ANALOG_BATCH_INTERVAL.as_secs_f64());
            let elapsed = now - self.analog_wall_time;
            if elapsed >= interval {
                // A late wake changes the number of steps, not their simulated duration.
                let due = (elapsed / step).floor() as usize;
                let mut completed = 0;
                for _ in 0..due {
                    if !solver.advance() {
                        self.updates += completed as u64 + 1; // Publish even a first-step error.
                        return None;
                    }
                    completed += 1;
                    if let Some(audio) = &mut self.audio
                        && !self.analog_speakers.is_empty()
                    {
                        // Simulated time advances with the wall clock, so each
                        // step extends the sound by its own duration.
                        let level: f32 = self
                            .analog_speakers
                            .iter()
                            .map(|&(index, gain)| solver.voltage_at(index) as f32 * gain)
                            .sum();
                        let level = level / self.analog_speakers.len() as f32;
                        audio.render_level(
                            level.clamp(-1.0, 1.0),
                            self.analog_wall_time + completed as f64 * step,
                        );
                    }
                    if let Some(spec) = self.trigger.spec()
                        && let Some(row) = solver.latest_trace()
                        && self.analog_trace_time != Some(row.time)
                    {
                        self.analog_trace_time = Some(row.time);
                        let value = row.values.get(spec.channel).copied().flatten();
                        if self.trigger.sample(value) {
                            self.analog_triggered = Some(Triggered {
                                frame: Arc::new(AnalogFrame::from(solver.sample_with_flow(false))),
                                arming: spec.arming,
                            });
                        }
                    }
                    if stop.is_some_and(|deadline| Instant::now() >= deadline) {
                        break;
                    }
                }
                self.updates += completed as u64;
                // An expensive circuit falls behind wall time. Rebase the wall
                // clock so the next batch can run without an ever-growing backlog.
                if completed < due {
                    self.analog_wall_time = now;
                } else {
                    self.analog_wall_time += completed as f64 * step;
                }
            }
            return Some((self.analog_wall_time + interval - now).max(0.0));
        }
        self.peripherals.arm(now);
        self.clocks.arm(&self.sim, now);
        let unpaced = !self.clocks.unpaced.is_empty();
        let timed = self.peripherals.timed();
        // With one paced clock and no timed peripherals its deadline is
        // the only candidate.
        let single_paced = self.clocks.paced.len() == 1 && !timed;
        let started = (unpaced && stop.is_some()).then(Instant::now);
        // Paced transitions already have an exact scheduled time. Only
        // unpaced transitions need a wall-clock timestamp on every edge.
        let poll_each_edge = unpaced
            && (self.capture_trace
                || timed
                || self.audio.as_ref().is_some_and(SpeakerOutput::producing));
        let mut elapsed = 0.0;
        let mut expired = false;
        let mut paced_update = false;
        for batch in 0..=EDGE_BUDGET {
            if let Some(deadline) = stop
                && (poll_each_edge || batch % CLOCK_POLL_EDGES == 0)
            {
                let instant = Instant::now();
                if let Some(start) = started {
                    elapsed = instant.duration_since(start).as_secs_f64();
                }
                expired = instant >= deadline;
            }
            let current = now + elapsed;
            let next = if single_paced {
                self.clocks.paced[0].deadline
            } else {
                self.clocks
                    .paced
                    .iter()
                    .filter_map(|clock| clock.deadline)
                    .chain(self.peripherals.deadline())
                    .min_by(f64::total_cmp)
            };
            let due = next.filter(|&deadline| deadline <= current);
            if due.is_none() {
                if paced_update {
                    self.clock_limited = false;
                }
                if !unpaced {
                    return next.map(|deadline| deadline - now);
                }
            }
            let slice_done = batch > 0 && (batch == EDGE_BUDGET || expired);
            if slice_done {
                if let Some(next) =
                    due.filter(|&next| current - next >= MAX_CLOCK_LAG.as_secs_f64())
                {
                    // Rebase an excessive backlog without dropping or reordering edges.
                    let retry = CLOCK_RETRY_INTERVAL.as_secs_f64();
                    let shift = current - next + retry;
                    self.shift_schedules(shift);
                    self.clock_limited = true;
                    return Some(current - now + retry);
                }
                return Some(0.0);
            }
            let next = due.unwrap_or(current);
            if let Some(audio) = &mut self.audio {
                audio.render_to(next);
            }
            if due.is_some() {
                paced_update = true;
                if timed {
                    self.peripherals.tick(&mut self.sim, next);
                }
                for clock in &mut self.clocks.paced {
                    if single_paced
                        || clock
                            .deadline
                            .is_some_and(|deadline| (deadline - next).abs() < 1e-9)
                    {
                        let value = self.sim.toggle_clock(clock.index);
                        clock.deadline = Some(next + clock.duration(value));
                    }
                }
            } else {
                for &index in &self.clocks.unpaced {
                    self.sim.toggle_clock(index);
                }
            }
            self.settle(next);
            if due.is_none() && stop.is_none() {
                return Some(0.0);
            }
        }
        unreachable!()
    }

    fn refill_audio(&mut self, time: f64, next_edge: Option<f64>) -> bool {
        if let Some(audio) = &mut self.audio
            && self.running
            && audio.producing()
        {
            // An analog circuit renders its own time span after every step.
            if next_edge != Some(0.0) && !audio.is_analog() {
                audio.render_to(time);
            }
            audio.flush();
            true
        } else {
            false
        }
    }

    fn frame(&self) -> SimulationFrame {
        let (trace_times, trace) = if self.capture_trace {
            self.trace.snapshot()
        } else {
            Default::default()
        };
        SimulationFrame {
            analog: self.analog.as_ref().map(|solver| {
                let mut sample = AnalogFrame::from(solver.sample_with_flow(self.analog_flow));
                sample.triggered = self.analog_triggered.clone();
                Arc::new(sample)
            }),
            triggered: self.triggered.clone(),
            signals: self.observed_nets.as_ref().map_or_else(
                || self.sim.signal_view(),
                |indices| self.sim.observed_signal_view(indices),
            ),
            trace,
            trace_channels: Arc::clone(&self.timing),
            trace_capacity: self.trace_capacity,
            instructions: self.sim.instructions().cloned(),
            trace_times,
            updates: self.updates,
            clock_limited: self.clock_limited,
            audio_status: self
                .audio
                .as_ref()
                .map_or(AudioStatus::Idle, |audio| audio.status(self.running)),
            revision: self.revision,
            serial: self.serial,
        }
    }
}

fn publish(latest: &Latest, frame: SimulationFrame) {
    let frame = Arc::new(frame);
    // Keep allocation and reclamation outside the shared lock.
    let previous = latest.lock().unwrap().replace(frame);
    drop(previous);
}

fn run_worker(
    circuit: Circuit,
    receiver: Receiver<Request>,
    latest: Latest,
    audio_enabled: bool,
    monitor: Arc<AudioMonitor>,
    on_frame: impl Fn(),
) {
    let publish_frame = |engine: &mut Engine| {
        publish(&latest, engine.frame());
        engine.trigger.release();
        on_frame();
    };
    let mut engine = Engine::new(circuit, audio_enabled);
    if audio_enabled {
        engine.audio = Some(SpeakerOutput::with_monitor(monitor));
        engine.configure_audio(0.0);
    }
    let origin = Instant::now();
    let mut published_at = origin;
    let mut published_updates = 0;
    let mut published_limited = false;
    let mut next_telnet_poll = 0.0;
    let mut network_changed = false;
    publish_frame(&mut engine);
    loop {
        let now = Instant::now();
        let seconds = now.duration_since(origin).as_secs_f64();
        if engine.peripherals.network_active() && seconds >= next_telnet_poll {
            network_changed |= engine.peripherals.poll_network(&mut engine.sim);
            next_telnet_poll = seconds + TELNET_POLL_INTERVAL.as_secs_f64();
        }
        let next_edge = engine.advance(seconds, Some(now + CLOCK_SLICE));
        let audio_active = engine.refill_audio(seconds, next_edge);
        let mut changed = network_changed
            || engine.updates != published_updates
            || engine.clock_limited != published_limited;
        if changed && published_at.elapsed() >= engine.sample_interval {
            publish_frame(&mut engine);
            published_at = Instant::now();
            published_updates = engine.updates;
            published_limited = engine.clock_limited;
            network_changed = false;
            changed = false;
        }

        let mut delay = next_edge.map(|secs| {
            let spent = now.elapsed().as_secs_f64();
            if secs == 0.0 {
                Duration::ZERO
            } else {
                Duration::from_secs_f64((secs - spent).max(0.0)).max(MIN_EDGE_WAIT)
            }
        });
        if changed {
            let until_sample = engine
                .sample_interval
                .saturating_sub(published_at.elapsed());
            delay = Some(delay.map_or(until_sample, |delay| delay.min(until_sample)));
        }
        if audio_active {
            delay = Some(delay.map_or(REFILL_INTERVAL, |delay| delay.min(REFILL_INTERVAL)));
        }
        if engine.peripherals.network_active() {
            let poll = Duration::from_secs_f64((next_telnet_poll - seconds).max(0.0));
            delay = Some(delay.map_or(poll, |delay| delay.min(poll)));
        }
        let request = match delay {
            Some(delay) => match receiver.recv_timeout(delay) {
                Ok(request) => request,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            },
            None => match receiver.recv() {
                Ok(request) => request,
                Err(_) => break,
            },
        };
        let now = Instant::now();
        let seconds = now.duration_since(origin).as_secs_f64();
        let next = engine.advance(seconds, Some(now + CLOCK_SLICE));
        engine.refill_audio(seconds, next);
        engine.handle(request, origin.elapsed().as_secs_f64());
        publish_frame(&mut engine);
        published_at = Instant::now();
        published_updates = engine.updates;
        published_limited = engine.clock_limited;
        network_changed = false;
    }
}

fn timing_channels(
    circuit: &Circuit,
    sim: &Simulator,
) -> (Vec<TraceChannel>, Vec<Option<SignalTarget>>) {
    circuit
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.kind.has_automatic_trace())
        .map(|(index, node)| {
            (
                TraceChannel::root(index, node),
                sim.node_target(index, node),
            )
        })
        .unzip()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::examples::Example;
    use crate::format::CircuitDocument as _;

    #[test]
    fn replacing_a_circuit_recomputes_the_limit_for_manual_net_traces() {
        use crate::circuit::Wire;

        let point = |index: usize| Point(index as i32 * 80, 0);
        let mut circuit = Circuit {
            wires: (0..=MAX_ADDED_NET_TRACES)
                .map(|index| Wire(point(index), point(index) + Point(40, 0)))
                .collect(),
            ..Circuit::default()
        };
        let mut runtime = Runtime::manual(circuit.clone());
        let add_traces = |runtime: &mut Runtime| {
            for index in 0..=MAX_ADDED_NET_TRACES {
                runtime.send(Command::TraceNet {
                    instance: Vec::new(),
                    point: point(index),
                    label: index.to_string(),
                });
            }
        };
        add_traces(&mut runtime);
        assert_eq!(current(&runtime).trace_channels.len(), MAX_ADDED_NET_TRACES);

        circuit
            .nodes
            .push(Node::new(Kind::Input, Point(0, 80), "Automatic"));
        runtime.send(Command::Replace {
            circuit,
            preserve: false,
        });
        add_traces(&mut runtime);
        let frame = current(&runtime);
        assert_eq!(frame.trace_channels.len(), MAX_ADDED_NET_TRACES + 1);
        assert_eq!(frame.trace_channels[0].label, "Automatic");
    }

    #[test]
    fn digital_history_resizes_keep_samples_and_timestamps_aligned() {
        let circuit = Example::AutomaticCounter.circuit();
        let clock = circuit
            .nodes
            .iter()
            .position(|node| node.kind == Kind::Clock)
            .unwrap();
        let mut runtime = Runtime::manual(circuit);
        runtime.send(Command::ShowTrace(true));
        runtime.send(Command::TraceDepth(256));
        for step in 1..=300 {
            runtime.set_time(f64::from(step) * 0.001);
            runtime.send(Command::Pulse(clock));
        }
        let full = current(&runtime);
        assert_eq!(full.trace.len(), 256);
        assert_eq!(full.trace_times.len(), 256);
        runtime.send(Command::TraceDepth(HISTORY_LENGTH));
        let shortened = current(&runtime);
        assert_eq!(shortened.trace.len(), HISTORY_LENGTH);
        assert_eq!(shortened.trace_times.len(), HISTORY_LENGTH);
        let start = full.trace.len() - HISTORY_LENGTH;
        assert!(
            shortened
                .trace
                .iter()
                .eq(full.trace.range(start..full.trace.len()))
        );
        assert_eq!(shortened.trace_times, full.trace_times[start..]);
    }

    #[test]
    fn removing_an_added_net_keeps_other_channels_and_timestamps() {
        let mut circuit = Circuit::default();
        circuit.nodes.push(Node::new(Kind::Input, Point(0, 0), "A"));
        circuit.nodes.push(Node::new(Kind::Input, Point(0, 100), "B"));
        let pin_a = circuit.nodes[0].transform(circuit.nodes[0].pins()[0].offset);
        let pin_b = circuit.nodes[1].transform(circuit.nodes[1].pins()[0].offset);
        let mut runtime = Runtime::manual(circuit);
        runtime.send(Command::ShowTrace(true));
        runtime.send(Command::TraceNet {
            instance: Vec::new(),
            point: pin_a,
            label: "A net".into(),
        });
        runtime.send(Command::TraceNet {
            instance: Vec::new(),
            point: pin_b,
            label: "B net".into(),
        });
        let labels = |frame: &Arc<SimulationFrame>| {
            frame
                .trace_channels
                .iter()
                .map(|channel| channel.label.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(&current(&runtime)), ["A", "B", "A net", "B net"]);
        for (step, value) in [(1u64, 1u64), (2, 0), (3, 1)] {
            runtime.set_time(step as f64 * 0.001);
            runtime.send(Command::SetInput(0, Signal::Bits(value, 1)));
        }
        let before = current(&runtime);
        let times = before.trace_times.clone();
        let rows: Vec<Vec<Signal>> = before.trace.iter().map(|row| row.to_vec()).collect();
        assert_eq!(rows.len(), times.len());
        assert!(rows.len() >= 3);

        runtime.send(Command::RemoveDigitalTrace(2));
        let after = current(&runtime);
        assert_eq!(labels(&after), ["A", "B", "B net"]);
        assert_eq!(after.trace_times, times);
        assert_eq!(after.trace.len(), rows.len());
        assert!(
            after
                .trace
                .iter()
                .zip(&rows)
                .all(|(row, kept)| row == &[kept[0], kept[1], kept[3]][..])
        );

        // Built-in channels and unknown indices are left alone.
        runtime.send(Command::RemoveDigitalTrace(0));
        runtime.send(Command::RemoveDigitalTrace(99));
        let kept = current(&runtime);
        assert_eq!(labels(&kept), ["A", "B", "B net"]);
        assert_eq!(kept.trace_times, times);
        assert_eq!(kept.trace.len(), rows.len());
    }

    #[test]
    fn removing_a_traced_net_disarms_its_trigger_and_shifts_later_ones() {
        use crate::runtime::TriggerSpec;

        let mut circuit = Circuit::default();
        circuit.nodes.push(Node::new(Kind::Input, Point(0, 0), "A"));
        circuit.nodes.push(Node::new(Kind::Input, Point(0, 100), "B"));
        let pin_a = circuit.nodes[0].transform(circuit.nodes[0].pins()[0].offset);
        let pin_b = circuit.nodes[1].transform(circuit.nodes[1].pins()[0].offset);
        let mut runtime = Runtime::manual(circuit);
        runtime.send(Command::ShowTrace(true));
        runtime.send(Command::TraceNet {
            instance: Vec::new(),
            point: pin_a,
            label: "A net".into(),
        });
        runtime.send(Command::TraceNet {
            instance: Vec::new(),
            point: pin_b,
            label: "B net".into(),
        });
        let spec = |channel| TriggerSpec {
            channel,
            rising: Some(true),
            level: 0.5,
            band: 0.0,
            before: 1,
            after: 1,
            single: false,
            arming: 1,
        };
        let armed = |runtime: &Runtime| {
            runtime
                .manual
                .as_ref()
                .unwrap()
                .trigger
                .spec()
                .map(|spec| spec.channel)
        };

        // Arm on the B net, fire it, then remove the A net below it: the
        // trigger follows the B net to its new channel and the retained
        // record keeps its remaining columns.
        runtime.send(Command::SetTrigger(Some(spec(3))));
        runtime.send(Command::SetInput(1, Signal::Bits(0, 1)));
        runtime.send(Command::SetInput(1, Signal::Bits(0, 1)));
        runtime.send(Command::SetInput(1, Signal::Bits(1, 1)));
        let fired = current(&runtime);
        assert!(fired.triggered.is_some());
        runtime.send(Command::RemoveDigitalTrace(2));
        assert_eq!(armed(&runtime), Some(2));
        let kept = current(&runtime);
        let record = kept.triggered.as_ref().expect("trigger record kept");
        assert_eq!(
            record
                .frame
                .trace_channels
                .iter()
                .map(|channel| channel.label.as_str())
                .collect::<Vec<_>>(),
            ["A", "B", "B net"]
        );
        assert!(
            record
                .frame
                .trace
                .iter()
                .all(|row| row.len() == 3)
        );

        // Arm on the A net, fire it, then remove that channel: the trigger
        // is disarmed and its retained record goes with it. The re-added
        // A net lands at the end, on channel 3.
        runtime.send(Command::TraceNet {
            instance: Vec::new(),
            point: pin_a,
            label: "A net".into(),
        });
        assert_eq!(
            current(&runtime)
                .trace_channels
                .iter()
                .map(|channel| channel.label.as_str())
                .collect::<Vec<_>>(),
            ["A", "B", "B net", "A net"]
        );
        runtime.send(Command::SetTrigger(Some(spec(3))));
        runtime.send(Command::SetInput(0, Signal::Bits(0, 1)));
        runtime.send(Command::SetInput(0, Signal::Bits(0, 1)));
        runtime.send(Command::SetInput(0, Signal::Bits(1, 1)));
        assert!(current(&runtime).triggered.is_some());
        runtime.send(Command::RemoveDigitalTrace(3));
        assert_eq!(armed(&runtime), None);
        assert!(current(&runtime).triggered.is_none());
    }

    #[test]
    fn multi_throw_switch_cycles_through_its_configured_positions() {
        let mut circuit = Circuit::analog_circuit();
        let mut switch = Node::new(Kind::Analog(AnalogPart::Spdt), Point(0, 0), "");
        switch.analog.set_throw_count(4);
        circuit.nodes.push(switch);
        let mut runtime = Runtime::manual(circuit);
        for expected in [1, 2, 3, 0] {
            runtime.send(Command::ToggleAnalogSwitch(0));
            let frame = current(&runtime);
            assert_eq!(frame.analog.as_ref().unwrap().switches[0], Some(expected));
        }
    }

    #[test]
    fn analog_pacing_follows_the_time_step_across_late_wakes_and_pause() {
        let example = logicraft_formats::analog_examples::Example::GROUPS
            .iter()
            .flat_map(|(_, examples)| *examples)
            .find(|example| example.id == "amp-invert")
            .unwrap();
        let circuit = example.circuit().unwrap();
        let step = circuit.analog.unwrap().step();
        let mut runtime = Runtime::manual(circuit);
        let initial = current(&runtime).analog.as_ref().unwrap().time;
        for now in [0.003, 0.011, 0.028, 0.041] {
            assert!(runtime.advance(now).is_some());
        }
        let before_pause = current(&runtime);
        assert!((before_pause.updates as f64 - 0.041 / step).abs() <= 1.0);
        runtime.send(Command::Run(false));
        assert_eq!(runtime.advance(10.0), None);
        runtime.send(Command::Run(true));
        runtime.advance(10.012);
        let resumed = current(&runtime);
        assert!(((resumed.updates - before_pause.updates) as f64 - 0.012 / step).abs() <= 1.0);
        assert!(
            (resumed.analog.as_ref().unwrap().time - initial - resumed.updates as f64 * step).abs()
                < 1e-10
        );
    }

    #[test]
    fn analog_trigger_retains_the_record_around_a_rising_crossing() {
        let example = logicraft_formats::analog_examples::Example::GROUPS
            .iter()
            .flat_map(|(_, examples)| *examples)
            .find(|example| example.id == "amp-invert")
            .unwrap();
        let circuit = example.circuit().unwrap();
        let channel = example.traces(&circuit).swap_remove(0);
        let mut runtime = Runtime::manual(circuit);
        runtime.send(Command::AddAnalogTrace(channel));
        let mut now = 0.0;
        let mut run = |runtime: &mut Runtime, seconds: f64| {
            let end = now + seconds;
            while now < end {
                now += 0.008;
                runtime.advance(now);
            }
            current(runtime)
        };
        let frame = run(&mut runtime, 0.2);
        let values = frame
            .analog
            .as_ref()
            .unwrap()
            .trace
            .iter()
            .filter_map(|row| row.values[0]);
        let (low, high) = values.fold((f64::MAX, f64::MIN), |(low, high), value| {
            (low.min(value), high.max(value))
        });
        assert!(high - low > 1e-3, "the traced signal varies");
        assert!(frame.analog.as_ref().unwrap().triggered.is_none());

        let spec = TriggerSpec {
            channel: 0,
            rising: Some(true),
            level: (low + high) * 0.5,
            band: 0.0,
            before: 16,
            after: 48,
            single: true,
            arming: 7,
        };
        runtime.send(Command::SetTrigger(Some(spec)));
        let frame = run(&mut runtime, 0.2);
        let record = frame.analog.as_ref().unwrap().triggered.clone().unwrap();
        assert_eq!(record.arming, 7);
        let rows = &record.frame.trace;
        let edge = rows.len() - spec.after;
        assert!(edge >= spec.before);
        assert!(rows[edge - 1].values[0].unwrap() < spec.level);
        assert!(rows[edge].values[0].unwrap() >= spec.level);
        // Single keeps the first record.
        let later = run(&mut runtime, 0.2);
        let kept = later.analog.as_ref().unwrap().triggered.clone().unwrap();
        assert!(Arc::ptr_eq(&kept.frame, &record.frame));
    }

    #[test]
    fn analog_speakers_resolve_their_nets_gain_and_buffer() {
        let rail = Point(0, 0);
        let mut source = Node::new(Kind::Analog(AnalogPart::AcRail), rail, "");
        source.analog.set_frequency(440.0);
        let mut speaker = Node::new(Kind::Analog(AnalogPart::Speaker), rail, "");
        speaker.analog.set_value(AnalogPart::Speaker, 10.0);
        speaker.analog.set_extra(AnalogPart::Speaker, 0, 80.0);
        speaker.analog.set_extra(AnalogPart::Speaker, 1, 120.0);
        let mut muted = Node::new(Kind::Analog(AnalogPart::Speaker), rail, "");
        muted.analog.set_extra(AnalogPart::Speaker, 0, 0.0);
        let mut circuit = Circuit::analog_circuit();
        circuit.nodes.extend([source, speaker, muted]);
        let mut engine = Engine::new(circuit, false);
        assert_eq!(engine.resolve_analog_speakers(), Some(120));
        let [(index, gain)] = engine.analog_speakers[..] else {
            panic!("{} speakers", engine.analog_speakers.len());
        };
        assert!((gain - 0.08).abs() < 1e-6);
        // The speaker reads the rail it is attached to.
        engine.advance(0.02, None);
        let solver = engine.analog.as_ref().unwrap();
        let sample = solver.sample();
        assert_eq!(solver.voltage_at(index), sample.voltage(rail).unwrap());
        assert!(sample.voltage(rail).unwrap().abs() > 0.1);
        // A digital circuit has no analog speakers.
        let mut digital = Engine::new(Circuit::default(), false);
        assert_eq!(digital.resolve_analog_speakers(), None);
    }

    #[test]
    fn static_analog_scope_wakes_only_for_changes_and_steps() {
        let example = logicraft_formats::analog_examples::Example::GROUPS[0].1[0];
        let circuit = example.circuit().unwrap();
        let channel = example.traces(&circuit).pop().unwrap();
        let (wake, events) = mpsc::channel();
        let mut runtime = Runtime::spawn(circuit, false, move || {
            let _ = wake.send(());
        });
        let wait = || events.recv_timeout(Duration::from_secs(2)).unwrap();
        let quiet = || {
            assert_eq!(
                events.recv_timeout(SAMPLE_INTERVAL * 4),
                Err(RecvTimeoutError::Timeout)
            )
        };

        wait();
        quiet();
        runtime.send(Command::AddAnalogTrace(channel));
        wait();
        let ready = current(&runtime);
        let initial = ready.analog.as_ref().unwrap();
        assert_eq!(initial.trace.len(), 1);
        assert!(initial.trace[0].values[0].is_some());
        quiet();

        runtime.send(Command::Step);
        wait();
        let stepped = current(&runtime);
        assert_eq!(stepped.updates, ready.updates + 1);
        let stepped = stepped.analog.as_ref().unwrap();
        assert!(stepped.time > initial.time);
        assert_eq!(stepped.trace.len(), 2);
        quiet();
    }

    #[test]
    fn mismatched_bus_stays_visible_without_continuous_worker_updates() {
        use crate::circuit::Wire;
        let from = Point(0, 0);
        let to = Point(100, 0);
        let mut source = Node::new(Kind::Input, from, "Byte");
        source.bits = 8;
        let mut output = Node::new(Kind::Output, to, "Nibble");
        output.bits = 4;
        let mut circuit = Circuit::default();
        circuit.nodes.extend([source, output]);
        circuit.wires.push(Wire(from, to));
        let (wake, events) = mpsc::channel();
        let mut runtime = Runtime::spawn(circuit, false, move || {
            let _ = wake.send(());
        });
        let quiet = || {
            assert_eq!(
                events.recv_timeout(SAMPLE_INTERVAL * 4),
                Err(RecvTimeoutError::Timeout)
            )
        };
        events.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(current(&runtime).signals.at(to), Signal::Conflict);
        quiet();
        runtime.send(Command::SetInput(0, Signal::Bits(0x9a, 8)));
        events.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(current(&runtime).signals.at(to), Signal::Conflict);
        quiet();
    }

    #[test]
    fn capture_556_hz_from_the_live_audio_worker() {
        let Some(folder) = std::env::var_os("LOGICRAFT_556_CAPTURE") else {
            return;
        };
        let mut circuit = Example::PwmTone.circuit();
        circuit.nodes[0].frequency = 556;
        circuit.nodes[0].duty = 50;
        let runtime = Runtime::spawn(circuit, true, || {});
        let start = Instant::now();
        // Sample at the normal editor rate while the real host callback runs.
        while start.elapsed() < Duration::from_secs(5) {
            std::hint::black_box(runtime.sample());
            std::thread::sleep(SAMPLE_INTERVAL);
        }
        assert!(
            runtime
                .sample()
                .is_some_and(|frame| frame.audio_status == AudioStatus::Playing)
        );
        let (oscillator_frames, underruns, discarded_samples) = runtime
            .audio_monitor()
            .capture_diagnostics(std::path::Path::new(&folder));
        assert!(oscillator_frames >= 48_000);
        assert_eq!((underruns, discarded_samples), (0, 0));
    }

    #[test]
    fn keypad_tone_pwm_reaches_the_speaker_and_stops_after_a_short_tap() {
        use crate::circuit::Point;
        let mut runtime = Runtime::manual(Example::TelephoneKeypad.circuit());
        runtime.send(Command::KeypadTone(0, Some(10)));
        runtime.advance(0.0);
        assert_eq!(
            current(&runtime).signals.at(Point(240, 0)),
            Signal::Bits(1, 1)
        );
        runtime.advance(0.00003);
        assert_eq!(
            current(&runtime).signals.at(Point(240, 0)),
            Signal::Bits(0, 1)
        );
        runtime.send(Command::KeypadTone(0, None));
        for step in 1..50 {
            assert!(runtime.advance(f64::from(step) / 1_000.0).is_some());
        }
        assert_eq!(runtime.advance(0.051), None);
        let frame = current(&runtime);
        assert_eq!(frame.signals.at(Point(240, 0)), Signal::Bits(0, 1));
    }

    #[test]
    fn keyboard_uart_feeds_terminal_at_configured_baud_across_pause() {
        let mut circuit = Example::TerminalKeyboard.circuit();
        for node in &mut circuit.nodes {
            node.terminal.baud = 1_200;
        }
        let mut runtime = Runtime::manual(circuit);
        runtime.send(Command::PeripheralBytes(0, b"A\r\n\x1b[31mB".to_vec()));
        runtime.advance(0.0);
        assert_eq!(
            current(&runtime).signals.at(crate::circuit::Point(280, 0)),
            Signal::Bits(0, 1)
        );
        runtime.advance(0.002);
        runtime.send(Command::Run(false));
        runtime.advance(1.0);
        assert_eq!(
            current(&runtime)
                .signals
                .terminal(0, 1)
                .unwrap()
                .screen
                .cells[0]
                .byte,
            b' '
        );
        runtime.send(Command::Run(true));
        runtime.advance(1.1);
        let frame = current(&runtime);
        let screen = &frame.signals.terminal(0, 1).unwrap().screen;
        assert_eq!(screen.cells[0].byte, b'A');
        assert_eq!(screen.cells[screen.columns].byte, b'B');
        assert_eq!(screen.cells[screen.columns].fg, 1);
    }

    #[test]
    fn switching_kernels_preserves_a_running_uart_frame() {
        let mut runtime = Runtime::manual(Example::TerminalKeyboard.circuit());
        runtime.send(Command::PeripheralBytes(0, b"ABC".to_vec()));
        runtime.advance(0.0004);
        runtime.send(Command::SetKernel(Kernel::Dirty));
        runtime.advance(0.0015);
        runtime.send(Command::SetKernel(Kernel::FullScan));
        runtime.advance(0.004);
        let frame = current(&runtime);
        let screen = &frame.signals.terminal(0, 1).unwrap().screen;
        assert!(
            screen
                .cells
                .iter()
                .zip(b"ABC")
                .all(|(cell, &byte)| cell.byte == byte)
        );
    }

    #[test]
    fn ps2_clocked_frame_has_start_data_odd_parity_and_stop() {
        use crate::circuit::Point;
        use crate::terminal::KeyboardMode;
        let mut circuit = Example::TerminalKeyboard.circuit();
        circuit.nodes.truncate(1);
        circuit.wires.clear();
        circuit.nodes[0].terminal.keyboard_mode = KeyboardMode::Ps2;
        let mut runtime = Runtime::manual(circuit);
        runtime.send(Command::PeripheralBytes(0, vec![0x1c]));
        runtime.advance(0.0);
        let mut bits = Vec::new();
        for bit in 0..11 {
            runtime.advance((f64::from(bit * 3 + 1) + 0.1) / 36_000.0);
            let frame = current(&runtime);
            assert_eq!(frame.signals.at(Point(140, 20)), Signal::Bits(0, 1));
            bits.push(frame.signals.at(Point(140, 0)));
        }
        assert_eq!(
            bits,
            [0, 0, 0, 1, 1, 1, 0, 0, 0, 0, 1].map(|bit| Signal::Bits(bit, 1))
        );
    }

    #[test]
    fn keyboard_to_subcircuit_to_terminal_has_identical_timed_transitions() {
        use crate::subcircuit;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("serial-box.dig");
        let mut inner = Circuit {
            nodes: vec![
                Node::new(Kind::Input, Point(0, 0), "RX"),
                Node::new(Kind::Output, Point(100, 0), "TX"),
            ],
            ..Circuit::default()
        };
        inner.wire_path(&[Point(0, 0), Point(100, 0)]);
        inner.save(&path).unwrap();
        let module = crate::import::module(&path).unwrap();
        let box_node = subcircuit::component(module, Point(170, 0));
        let mut circuit = Example::TerminalKeyboard.circuit();
        let keyboard = circuit.nodes[0].transform(circuit.nodes[0].pins()[0].offset);
        let terminal = circuit.nodes[1].pos;
        let pins = box_node.pins();
        circuit.wires.clear();
        circuit.wire_path(&[keyboard, box_node.transform(pins[0].offset)]);
        circuit.wire_path(&[box_node.transform(pins[1].offset), terminal]);
        circuit.nodes.push(box_node);

        let replay = |kernel| {
            let mut runtime = Runtime::manual(circuit.clone());
            runtime.send(Command::SetKernel(kernel));
            runtime.send(Command::ShowTrace(true));
            runtime.send(Command::TraceNet {
                instance: vec![2],
                point: Point(100, 0),
                label: "serial box TX".into(),
            });
            runtime.send(Command::PeripheralBytes(0, b"A".to_vec()));
            runtime.advance(0.0);
            runtime.advance(0.01);
            let frame = current(&runtime);
            assert_eq!(
                frame.signals.terminal(0, 1).unwrap().screen.cells[0].byte,
                b'A'
            );
            let rows: Vec<_> = frame
                .trace_times
                .iter()
                .copied()
                .zip(frame.trace.iter().map(|row| *row.last().unwrap()))
                .collect();
            assert!(
                rows.windows(2)
                    .filter(|pair| pair[0].1 != pair[1].1)
                    .count()
                    >= 5
            );
            rows
        };
        let expected = replay(Kernel::FullScan);
        assert_eq!(replay(Kernel::Dirty), expected);
        assert_eq!(replay(Kernel::Planned), expected);
        assert_eq!(replay(Kernel::Execute), expected);
    }

    #[test]
    fn keyboard_to_stateful_subcircuit_to_terminal_has_identical_timed_transitions() {
        use crate::subcircuit;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("stateful-box.dig");
        // A T flip-flop (Q feeds back through a NOT to D) gates the serial
        // line: the AND is the only gate the executor may compile, the NOT
        // feeds flip-flop state and the flip-flop itself stay dirty.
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
                Node::new(Kind::Output, Point(420, 120), "TX"),
            ],
            ..Circuit::default()
        };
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
        inner.wire_path(&[Point(340, 120), Point(420, 120)]);
        inner.save(&path).unwrap();
        let module = crate::import::module(&path).unwrap();
        let box_node = subcircuit::component(module, Point(170, 0));
        let mut circuit = Example::TerminalKeyboard.circuit();
        let keyboard = circuit.nodes[0].transform(circuit.nodes[0].pins()[0].offset);
        let terminal = circuit.nodes[1].pos;
        let pins = box_node.pins();
        circuit.wires.clear();
        circuit.wire_path(&[keyboard, box_node.transform(pins[0].offset)]);
        circuit.wire_path(&[box_node.transform(pins[2].offset), terminal]);
        circuit.nodes.push(box_node);

        let replay = |kernel| {
            let mut runtime = Runtime::manual(circuit.clone());
            runtime.send(Command::SetKernel(kernel));
            runtime.send(Command::ShowTrace(true));
            runtime.send(Command::TraceNet {
                instance: vec![2],
                point: Point(420, 120),
                label: "stateful box TX".into(),
            });
            runtime.send(Command::PeripheralBytes(0, b"A".to_vec()));
            runtime.advance(0.0);
            runtime.advance(0.01);
            let frame = current(&runtime);
            let rows: Vec<_> = frame
                .trace_times
                .iter()
                .copied()
                .zip(frame.trace.iter().map(|row| *row.last().unwrap()))
                .collect();
            assert!(
                rows.windows(2)
                    .filter(|pair| pair[0].1 != pair[1].1)
                    .count()
                    >= 5
            );
            let bytes: Vec<_> = frame
                .signals
                .terminal(0, 1)
                .unwrap()
                .screen
                .cells
                .iter()
                .map(|cell| cell.byte)
                .collect();
            (rows, bytes)
        };
        let expected = replay(Kernel::FullScan);
        assert_eq!(replay(Kernel::Dirty), expected);
        assert_eq!(replay(Kernel::Planned), expected);
        assert_eq!(replay(Kernel::Execute), expected);
    }

    #[test]
    fn hidden_instance_keeps_its_clock_and_probe_and_can_be_reopened() {
        use crate::{
            circuit::Wire,
            subcircuit::{Module, ModuleSetting, component},
        };
        let mut clock = Node::new(Kind::Clock, Point(0, 0), "Local clock");
        clock.realtime = true;
        clock.frequency = 2;
        let mut at = clock.positioned_pins().next().unwrap().1;
        let clock_pin = at;
        let mut inner = Circuit::default();
        inner.nodes.push(clock);
        for x in [80, 160, 240, 320] {
            let gate = Node::new(Kind::Not, Point(x, 0), "");
            let [input, output] = gate.positioned_pins().map(|(_, at)| at).collect::<Vec<_>>()[..]
            else {
                panic!("expected inverter pins");
            };
            inner.wires.push(Wire(at, input));
            inner.nodes.push(gate);
            at = output;
        }
        let mut out = Node::new(Kind::Output, Point(400, 0), "Q");
        out.module_setting = Some(Arc::new(ModuleSetting::Port(1)));
        inner.wires.push(Wire(at, out.pos));
        inner.nodes.push(out);
        inner.symbol.explicit_ports = true;
        let module = Arc::new(Module::from_circuit("Pulse".into(), inner).unwrap());
        let block = component(module, Point(0, 0));
        let external = block.positioned_pins().next().unwrap().1;
        let circuit = Circuit {
            nodes: vec![block],
            ..Circuit::default()
        };
        let mut visible = Runtime::manual(circuit.clone());
        let mut hidden = Runtime::manual(circuit);
        hidden.send(Command::ObserveScope(Vec::new()));
        for runtime in [&mut visible, &mut hidden] {
            runtime.send(Command::ShowTrace(true));
            runtime.send(Command::TraceNet {
                instance: vec![0],
                point: clock_pin,
                label: "Clock".into(),
            });
        }
        for (time, value) in [(0.0, 0), (0.25, 1), (0.5, 0), (0.75, 1)] {
            visible.advance(time);
            hidden.advance(time);
            let complete = current(&visible);
            let frame = current(&hidden);
            assert_eq!(frame.signals.at(external), Signal::Bits(value, 1));
            let samples = |frame: &SimulationFrame| {
                frame
                    .trace
                    .iter()
                    .map(|row| *row.last().unwrap())
                    .collect::<Vec<_>>()
            };
            assert_eq!(samples(&frame), samples(&complete));
            assert_eq!(frame.trace_times, complete.trace_times);
        }
        let frame = current(&hidden);
        let scope = frame.signals.scope(&[0]).unwrap();
        assert_eq!(frame.signals.scoped_at(scope, clock_pin), Signal::Z);
        hidden.send(Command::ObserveScope(vec![0]));
        let frame = current(&hidden);
        assert_eq!(
            frame.signals.scoped_at(scope, clock_pin),
            Signal::Bits(1, 1)
        );
    }

    #[test]
    fn timing_captures_identical_points_in_distinct_instances_and_clears_on_edit() {
        use crate::{chips, subcircuit};
        let definition = chips::definition(chips::find("7404.dig").unwrap());
        let port_index = |number| {
            definition
                .ports
                .iter()
                .position(|port| port.number == number)
                .unwrap()
        };
        let pin = port_index(1);
        let inside = definition.circuit.nodes[definition.ports[port_index(2)].node].pos;
        let mut circuit = Circuit::default();
        for index in 0..2 {
            let device = subcircuit::component(definition.clone(), Point(index * 400 + 100, 100));
            let mut input = Node::new(Kind::Input, device.transform(device.pins()[pin].offset), "");
            input.initial = index as u64;
            circuit.nodes.extend([device, input]);
        }
        for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
            let mut runtime = Runtime::manual(circuit.clone());
            runtime.send(Command::SetKernel(kernel));
            assert!(current(&runtime).trace.is_empty());
            runtime.send(Command::ShowTrace(true));
            for index in [0, 2] {
                runtime.send(Command::TraceNet {
                    instance: vec![index],
                    point: inside,
                    label: format!("instance {index}"),
                });
            }
            let frame = current(&runtime);
            assert_eq!(
                &frame.trace.back().unwrap()[2..],
                &[Signal::Bits(1, 1), Signal::Bits(0, 1)]
            );
            runtime.set_time(0.001);
            runtime.send(Command::SetInput(1, Signal::Bits(1, 1)));
            let frame = current(&runtime);
            assert_eq!(
                &frame.trace.back().unwrap()[2..],
                &[Signal::Bits(0, 1), Signal::Bits(0, 1)]
            );
            assert_eq!(frame.trace_times.last(), Some(&0.001));
            let mut edited = circuit.clone();
            edited.nodes.remove(0);
            runtime.send(Command::Replace {
                circuit: edited,
                preserve: true,
            });
            let frame = current(&runtime);
            assert_eq!(frame.trace_channels.len(), 2);
            assert_eq!(frame.trace.back().unwrap().len(), 2);
        }
    }

    #[test]
    fn timing_uses_one_trace_for_aliases_of_a_net_in_the_same_scope() {
        let mut circuit = Circuit::default();
        let input = Node::new(Kind::Input, Point(0, 0), "Input");
        let output = Node::new(Kind::Output, Point(160, 0), "Output");
        let first = input.positioned_pins().next().unwrap().1;
        let second = output.positioned_pins().next().unwrap().1;
        circuit.nodes.extend([input, output]);
        circuit.wires.push(crate::circuit::Wire(first, second));
        let mut runtime = Runtime::manual(circuit);
        runtime.send(Command::ShowTrace(true));
        for (point, label) in [(first, "first end"), (second, "second end")] {
            runtime.send(Command::TraceNet {
                instance: vec![],
                point,
                label: label.into(),
            });
        }
        runtime.send(Command::SetInput(0, Signal::Bits(1, 1)));
        let frame = current(&runtime);
        assert_eq!(frame.trace_channels.len(), 3);
        assert_eq!(frame.trace_channels[2].label, "first end");
        assert_eq!(frame.trace.back().unwrap()[2], Signal::Bits(1, 1));
    }

    #[test]
    fn deletion_preview_keeps_surviving_signals_and_timing_columns_aligned() {
        let circuit = Example::HalfAdder.circuit();
        let mut runtime = Runtime::manual(circuit.clone());
        runtime.send(Command::ShowTrace(true));
        let frame = current(&runtime);
        let mut remaining = circuit.clone();
        remaining.nodes.remove(0);
        let preview = frame.without_node(0, circuit.nodes.len(), Some(0));
        assert_eq!(preview.updates, frame.updates);
        for (index, node) in remaining.nodes.iter().enumerate() {
            assert_eq!(
                preview.signals.read_node(index, node),
                frame.signals.read_node(index + 1, node),
            );
        }
        assert_eq!(&preview.trace[0], &frame.trace[0][1..]);
        let powered_wire = circuit.wires[0].0;
        assert_eq!(preview.signals.at(powered_wire), Signal::Bits(1, 1));

        remaining.nodes.remove(0);
        let preview = preview.without_node(0, remaining.nodes.len() + 1, Some(0));
        assert_eq!(&preview.trace[0], &frame.trace[0][2..]);
        assert_eq!(
            preview.signals.read_node(2, &remaining.nodes[2]),
            Signal::Bits(1, 1),
        );

        runtime.send(Command::Replace {
            circuit: remaining,
            preserve: true,
        });
        assert!(!runtime.is_current(&preview));
        assert_eq!(current(&runtime).signals.at(powered_wire), Signal::Z);
    }

    fn current(runtime: &Runtime) -> Arc<SimulationFrame> {
        let start = Instant::now();
        loop {
            if let Some(frame) = runtime.sample()
                && runtime.is_current(&frame)
            {
                return frame;
            }
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "worker did not respond"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn asymmetric_clock_preserves_full_cycle_and_reschedules_manual_edges() {
        let mut circuit = Example::PwmTone.circuit();
        circuit.nodes[0].frequency = 1;
        circuit.nodes[0].duty = 25;
        let mut runtime = Runtime::manual(circuit);
        assert_eq!(runtime.advance(0.0), Some(0.75));
        assert_eq!(runtime.advance(0.75), Some(0.25));
        assert_eq!(
            current(&runtime).signals.source_value(0),
            Signal::Bits(1, 1)
        );
        assert_eq!(runtime.advance(1.0), Some(0.75));
        assert_eq!(
            current(&runtime).signals.source_value(0),
            Signal::Bits(0, 1)
        );
        runtime.set_time(1.125);
        runtime.send(Command::Pulse(0));
        assert_eq!(runtime.advance(1.125), Some(0.25));
        assert_eq!(runtime.advance(1.375), Some(0.75));
        assert_eq!(current(&runtime).updates, 4);
    }

    #[test]
    fn wide_clocks_do_not_pulse_or_stop_valid_clocks() {
        let mut wide = Node::new(Kind::Clock, Point(0, 0), "Wide");
        wide.bits = 4;
        wide.realtime = true;
        let mut wide_unpaced = wide.clone();
        wide_unpaced.pos = Point(0, 60);
        wide_unpaced.frequency = i32::MAX as u32;
        let mut clock = Node::new(Kind::Clock, Point(0, 120), "Valid");
        clock.realtime = true;
        let output = wide.positioned_pins().next().unwrap().1;
        let mut circuit = Circuit::default();
        circuit.nodes.extend([wide, wide_unpaced, clock]);
        let mut runtime = Runtime::manual(circuit);

        runtime.send(Command::Run(false));
        runtime.send(Command::Step);
        let frame = current(&runtime);
        assert_eq!(frame.signals.at(output), Signal::Unknown);
        assert_eq!(frame.signals.source_value(2), Signal::Bits(1, 1));

        runtime.send(Command::Pulse(0));
        runtime.send(Command::ToggleInput(1));
        assert_eq!(current(&runtime).updates, frame.updates);
        assert_eq!(current(&runtime).signals.source_value(0), Signal::Bits(0, 4));
        assert_eq!(current(&runtime).signals.source_value(1), Signal::Bits(0, 4));

        runtime.send(Command::Run(true));
        assert_eq!(runtime.advance(0.0), Some(0.5));
        assert_eq!(runtime.advance(0.5), Some(0.5));
        let frame = current(&runtime);
        assert_eq!(frame.signals.at(output), Signal::Unknown);
        assert_eq!(frame.signals.source_value(2), Signal::Bits(0, 1));
    }

    #[test]
    fn inserting_an_unrelated_component_keeps_the_clock_deadline() {
        let mut circuit = Example::AutomaticCounter.circuit();
        let mut runtime = Runtime::manual(circuit.clone());
        runtime.advance(0.0);
        let deadline = runtime.next_edge();
        runtime.set_time(deadline * 0.5);
        circuit
            .nodes
            .insert(0, Node::new(Kind::Rectangle, Point(-300, 0), ""));
        runtime.send(Command::Replace {
            circuit,
            preserve: true,
        });
        assert_eq!(runtime.next_edge(), deadline);
    }

    #[test]
    fn maximum_speed_clock_yields_to_paced_edges_and_pauses() {
        let mut fastest = Node::new(Kind::Clock, Point(0, 0), "Fast");
        fastest.frequency = i32::MAX as u32;
        fastest.realtime = true;
        let mut paced = Node::new(Kind::Clock, Point(0, 100), "Paced");
        paced.realtime = true;
        let mut circuit = Circuit::default();
        circuit.nodes.extend([fastest, paced]);
        let mut runtime = Runtime::manual(circuit);
        assert_eq!(runtime.advance(0.0), Some(0.0));
        assert_eq!(
            current(&runtime).signals.source_value(0),
            Signal::Bits(1, 1)
        );
        assert_eq!(
            current(&runtime).signals.source_value(1),
            Signal::Bits(0, 1)
        );

        assert_eq!(runtime.advance(0.5), Some(0.0));
        let frame = current(&runtime);
        assert_eq!(frame.signals.source_value(0), Signal::Bits(0, 1));
        assert_eq!(frame.signals.source_value(1), Signal::Bits(1, 1));
        assert_eq!(frame.updates, 3);
        assert!(!frame.clock_limited);

        runtime.send(Command::Run(false));
        assert_eq!(runtime.advance(1.0), None);
        assert_eq!(current(&runtime).updates, 3);
    }

    #[test]
    fn stepping_an_instance_clock_reschedules_only_its_next_edge() {
        use logicraft_circuit::subcircuit::{Module, ModuleSetting, component};

        let mut clock = Node::new(Kind::Clock, Point(0, 0), "Internal");
        clock.frequency = 100;
        clock.realtime = true;
        let durations = clock.clock_durations();
        let mut definition = Circuit {
            nodes: vec![clock, Node::new(Kind::Output, Point(100, 0), "Q")],
            ..Circuit::default()
        };
        definition.symbol.explicit_ports = true;
        definition.nodes[1].module_setting = Some(Arc::new(
            ModuleSetting::Port(1),
        ));
        let module = Arc::new(Module::from_circuit("Clock block".into(), definition).unwrap());
        let root = Circuit {
            nodes: vec![
                component(module.clone(), Point(0, 0)),
                component(module, Point(0, 140)),
            ],
            ..Circuit::default()
        };
        let mut engine = Engine::new(root, false);
        assert_eq!(engine.advance(0.0, None), Some(durations[0]));
        let start = 0.001;
        engine.handle(
            Request {
                command: Command::InstanceClockPulse {
                    instance: vec![0],
                    node: 0,
                },
                revision: 0,
                serial: 1,
            },
            start,
        );
        let first = engine.sim.scope(&[0]).unwrap();
        let second = engine.sim.scope(&[1]).unwrap();
        assert_eq!(
            engine.sim.scoped_at(first, Point(0, 0)),
            Signal::Bits(1, 1)
        );
        assert_eq!(
            engine.sim.scoped_at(second, Point(0, 0)),
            Signal::Bits(0, 1)
        );
        assert_eq!(engine.clocks.paced[0].deadline, Some(start + durations[1]));
        assert_eq!(engine.clocks.paced[1].deadline, Some(durations[0]));
    }

    #[test]
    fn yielding_between_paced_edges_keeps_the_deadlines() {
        let mut clock = Node::new(Kind::Clock, Point(0, 0), "");
        clock.realtime = true;
        clock.frequency = 10_000;
        let mut circuit = Circuit::default();
        circuit.nodes.push(clock);
        for traced in [false, true] {
            let mut engine = Engine::new(circuit.clone(), false);
            engine.capture_trace = traced;
            engine.reset_trace(0.0);
            assert_eq!(engine.advance(0.0, None), Some(0.00005));
            let now = 0.001025;
            assert_eq!(engine.advance(now, Some(Instant::now())), Some(0.0));
            assert_eq!(engine.updates, 1);
            assert!(!engine.clock_limited);

            assert!(engine.advance(now, None).unwrap() > 0.0);
            assert!(!engine.clock_limited);
            assert_eq!(engine.updates, 20);
            let (times, rows) = engine.trace.snapshot();
            if traced {
                assert_eq!(times.len(), 21);
                for (edge, (time, row)) in times.into_iter().zip(rows.iter()).enumerate() {
                    assert!((time - edge as f64 * 0.00005).abs() < 1e-15);
                    assert_eq!(row, [Signal::Bits((edge & 1) as u64, 1)]);
                }
            } else {
                assert!(times.is_empty());
            }
        }
    }

    #[test]
    fn one_megahertz_clock_follows_wall_time() {
        let mut circuit = Example::Mos6502System.circuit();
        let clock = circuit
            .nodes
            .iter_mut()
            .find(|node| node.kind == Kind::Clock)
            .unwrap();
        clock.frequency = 1_000_000;
        let mut engine = Engine::new(circuit, false);
        assert_eq!(engine.advance(0.0, None), Some(5e-7));
        // One millisecond holds 2,000 edges. Each call settles one budget of them.
        let now = 0.001_000_1;
        let mut calls = 0;
        while engine.advance(now, None) == Some(0.0) {
            calls += 1;
        }
        assert_eq!(engine.updates, 2_000);
        assert_eq!(calls, 3);
        assert!(!engine.clock_limited);
    }

    #[test]
    fn sample_rate_is_limited_to_the_fastest_display_rate() {
        let mut runtime = Runtime::manual(Circuit::default());
        let interval = |runtime: &Runtime| runtime.manual.as_ref().unwrap().sample_interval;
        assert_eq!(interval(&runtime), SAMPLE_INTERVAL);
        runtime.send(Command::SampleRate(30));
        assert_eq!(interval(&runtime), Duration::from_secs(1) / 30);
        runtime.send(Command::SampleRate(1_000));
        assert_eq!(interval(&runtime), SAMPLE_INTERVAL);
        runtime.send(Command::SampleRate(0));
        assert_eq!(interval(&runtime), Duration::from_secs(1));
    }

    #[test]
    fn five_kilohertz_counter_keeps_running_without_ui_frames() {
        let mut circuit = Example::AutomaticCounter.circuit();
        let clock = circuit
            .nodes
            .iter_mut()
            .find(|node| node.kind == Kind::Clock)
            .unwrap();
        clock.frequency = 5_000;
        let output = circuit
            .nodes
            .iter()
            .position(|node| node.label == "Q")
            .unwrap();
        let output_node = circuit.nodes[output].clone();
        let mut runtime = Runtime::new(circuit);
        runtime.send(Command::ShowTrace(true));
        let start_frame = current(&runtime);
        let start = Instant::now();
        // No views or sampling calls are active during the first interval.
        std::thread::sleep(Duration::from_millis(250));
        let middle = current(&runtime);
        let unattended =
            (middle.updates - start_frame.updates) as f64 / start.elapsed().as_secs_f64();
        let start = Instant::now();
        let mut frames = 0;
        let mut previous = middle.clone();
        while start.elapsed() < Duration::from_millis(250) {
            std::thread::sleep(SAMPLE_INTERVAL);
            if let Some(frame) = runtime.sample()
                && !Arc::ptr_eq(&frame, &previous)
            {
                previous = frame;
                frames += 1;
            }
        }
        let sampled = (previous.updates - middle.updates) as f64 / start.elapsed().as_secs_f64();
        eprintln!(
            "5 kHz counter: {unattended:.0} updates/s without sampling; {sampled:.0} updates/s with {frames} snapshots in 250 ms"
        );
        assert!(unattended > 4000.0 && sampled > 4000.0);
        assert!(frames <= 31);
        assert_eq!(previous.trace.len(), HISTORY_LENGTH);
        let expected = previous.updates.div_ceil(2) % 16;
        assert_eq!(
            previous.signals.read_node(output, &output_node),
            Signal::Bits(expected, 4)
        );

        runtime.send(Command::Run(false));
        let paused = current(&runtime);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(current(&runtime).updates, paused.updates);
        runtime.send(Command::Step);
        assert_eq!(current(&runtime).updates, paused.updates + 1);
    }

    #[test]
    fn queued_input_and_edits_preserve_state_and_hide_old_topology() {
        let mut circuit = Example::HalfAdder.circuit();
        let mut runtime = Runtime::new(circuit.clone());
        assert_eq!(
            current(&runtime).signals.source_value(1),
            Signal::Bits(0, 1)
        );
        runtime.send(Command::ToggleInput(1));
        circuit.nodes[1].label = "Renamed B".to_owned();
        runtime.send(Command::Replace {
            circuit,
            preserve: true,
        });
        if let Some(frame) = runtime.sample() {
            assert_eq!(frame.signals.source_value(1), Signal::Bits(1, 1));
        }
        let updated = current(&runtime);
        assert_eq!(updated.signals.source_value(1), Signal::Bits(1, 1));
        assert_eq!(updated.signals.source_value(100), Signal::Z);
        assert_eq!(updated.updates, 0);
    }
}
