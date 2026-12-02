//! Rust implementation of CircuitJS1's modified nodal analysis and transient
//! companion models. See docs/analog.md for upstream references.

use crate::circuit::{Circuit, Kind, Node, Point, Wire};
#[cfg(test)]
use crate::format::CircuitDocument as _;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

pub const TRACE_SAMPLES: usize = 2048;
pub const TRACE_CHANNELS: usize = 4;
const THERMAL_VOLTAGE: f64 = 0.025865;
const SINGULAR_CIRCUIT: &str = "Singular circuit matrix. Check voltage source loops and shorts.";
const CAPACITOR_REVERSE_VOLTAGE: &str = "Polarized capacitor exceeded its maximum reverse voltage.";

mod assembly;
use assembly::{FLOATING_CONDUCTANCE, Stamping};
#[cfg(test)]
mod analog_example_tests;
mod compounds;
mod diode_reduction;
mod exact;
#[cfg(test)]
mod kernel_properties;
pub mod logic;
mod matrix;
use matrix::{Factorization, Lu, Matrix, SparseRows, Stamp, refine_residual, stamp_current};
pub use matrix::FactorStats;
#[cfg(test)]
mod model_tests;
mod models;
mod newton_devices;
mod newton_reduction;
pub mod op_amp;
mod raster;
pub use raster::RasterFrame;
pub mod semiconductor;
mod semiconductor_solver;
mod topology;
mod transistors;
mod waveform;
pub mod wire_flow;
use logicraft_circuit::analog::parts;
pub use logicraft_circuit::analog::{
    Choice, Integration, MAX_GATE_INPUTS, MAX_SWITCH_THROWS, PORTS, Parameters, Part, Settings,
    TraceChannel, TraceTarget, VoltageKey, VoltageNodes, wiring,
};

#[derive(Clone, Copy)]
enum ResolvedTrace {
    Voltage(Option<usize>),
    VoltageBetween(Option<usize>, Option<usize>),
    Current(usize),
}

impl ResolvedTrace {
    fn new(target: TraceTarget, points: &VoltageNodes) -> Option<Self> {
        Some(match target {
            TraceTarget::Voltage(point) => Self::Voltage(*points.get(&point)?),
            TraceTarget::VoltageBetween(a, b) => {
                Self::VoltageBetween(*points.get(&a)?, *points.get(&b)?)
            }
            TraceTarget::Current(index) => Self::Current(index),
        })
    }

    fn measure(self, values: &[f64], current: impl Fn(usize) -> Option<f64>) -> Option<f64> {
        let voltage = |index: Option<usize>| index.map_or(0.0, |index| values[index]);
        match self {
            Self::Voltage(index) => Some(voltage(index)),
            Self::VoltageBetween(a, b) => Some(voltage(a) - voltage(b)),
            Self::Current(index) => current(index),
        }
    }
}

pub type TraceChannels = [Option<TraceChannel>; TRACE_CHANNELS];

#[derive(Clone, Debug, PartialEq)]
pub struct TraceRow {
    pub time: f64,
    pub values: [Option<f64>; TRACE_CHANNELS],
}

#[derive(Clone)]
struct TraceHistory {
    channels: TraceChannels,
    resolved: Option<Box<[Option<ResolvedTrace>; TRACE_CHANNELS]>>,
    rows: VecDeque<TraceRow>,
    stride: u32,
    steps: u32,
}

impl TraceHistory {
    fn new(step: f64) -> Self {
        Self {
            channels: TraceChannels::default(),
            resolved: None,
            rows: VecDeque::new(),
            stride: (20e-6 / step).ceil().max(1.0) as u32,
            steps: 0,
        }
    }

    fn ready(&mut self, time_dependent: bool) -> bool {
        self.steps += 1;
        // A quiescent circuit may only take one step after a switch or manual step.
        if time_dependent && self.steps < self.stride {
            return false;
        }
        self.steps = 0;
        true
    }

    fn remove(&mut self, slot: usize) {
        let Some(channel) = self.channels.get_mut(slot) else {
            return;
        };
        *channel = None;
        if self.channels.iter().all(Option::is_none) {
            self.resolved = None;
            self.rows.clear();
        } else {
            if let Some(resolved) = &mut self.resolved {
                resolved[slot] = None;
            }
            for row in &mut self.rows {
                row.values[slot] = None;
            }
        }
    }

    fn replace(&mut self, channels: TraceChannels, points: &VoltageNodes) {
        self.channels = channels;
        self.resolve(points);
        self.rows.clear();
        self.steps = 0;
    }

    fn resolve(&mut self, points: &VoltageNodes) {
        if self.channels.iter().all(Option::is_none) {
            self.resolved = None;
        } else {
            let resolved = self
                .resolved
                .get_or_insert_with(|| Box::new([None; TRACE_CHANNELS]));
            **resolved = std::array::from_fn(|slot| {
                ResolvedTrace::new(self.channels[slot].as_ref()?.target, points)
            });
        }
    }

    fn record(&mut self, time: f64, values: [Option<f64>; TRACE_CHANNELS]) {
        if let Some(row) = self.rows.back_mut()
            && row.time == time
        {
            row.values = values;
            return;
        }
        if self.rows.len() == TRACE_SAMPLES {
            self.rows.pop_front();
        }
        self.rows.push_back(TraceRow { time, values });
    }
}

#[derive(Clone, Default)]
pub struct Sample {
    pub time: f64,
    pub active: bool,
    pub switches: Vec<Option<u64>>,
    voltage_nodes: Arc<VoltageNodes>,
    node_values: Vec<f64>,
    pub currents: Vec<Option<f64>>,
    pub error: Option<&'static str>,
    pub floating: usize,
    pub wire_flow: Vec<wire_flow::Segment>,
    pub pin_currents: Vec<[f64; PORTS]>,
    pub trace_channels: TraceChannels,
    pub trace: VecDeque<TraceRow>,
    rasters: Vec<(usize, RasterFrame)>,
}

impl Sample {
    pub fn raster(&self, component: usize) -> Option<&RasterFrame> {
        let index = self
            .rasters
            .binary_search_by_key(&component, |(index, _)| *index)
            .ok()?;
        Some(&self.rasters[index].1)
    }

    pub fn voltage_nodes(&self) -> &Arc<VoltageNodes> {
        &self.voltage_nodes
    }

    pub fn part_reading(&self, index: usize, node: &Node) -> Option<(&'static str, f64)> {
        let Kind::Analog(part) = node.kind else {
            return None;
        };
        let voltage = |pin| self.voltage(node.positioned_pins().nth(pin)?.1);
        let difference = || Some(voltage(0)? - voltage(1)?);
        let current = || self.currents.get(index).copied().flatten();
        Some(match part {
            Part::Probe | Part::AnalogOutput | Part::Speaker => ("V", voltage(0)?),
            Part::DifferentialProbe | Part::Battery => ("V", difference()?),
            Part::Ammeter | Part::Led => ("A", current()?),
            Part::Lamp => ("W", difference()? * current()?),
            Part::Ohmmeter => ("Ω", -difference()? / current()?),
            _ => return None,
        })
    }

    pub fn measurement(&self, target: TraceTarget) -> Option<f64> {
        target.measure(
            |point| self.voltage(point),
            |index| self.currents.get(index).copied().flatten(),
        )
    }

    /// Signed conventional current toward the lexicographically larger endpoint.
    /// Scans F measured flow segments in O(F) time and O(1) auxiliary space.
    pub fn wire_current(&self, wire: Wire, coordinate: f32) -> Option<f64> {
        let Point(dx, dy) = wire.1 - wire.0;
        let axis = |Point(x, y)| if dx.abs() >= dy.abs() { x } else { y };
        self.wire_flow
            .iter()
            .filter_map(|segment| {
                if !wire.contains(segment.start) || !wire.contains(segment.end) {
                    return None;
                }
                let a = axis(segment.start);
                let b = axis(segment.end);
                let (low, high) = (a.min(b), a.max(b));
                ((low as f32..=high as f32).contains(&coordinate)).then_some((low, segment.current))
            })
            .max_by_key(|&(low, _)| low)
            .map(|(_, current)| current)
    }

    pub fn voltage(&self, point: Point) -> Option<f64> {
        if self.error.is_some() {
            return None;
        }
        node_voltage(&self.voltage_nodes, &self.node_values, point)
    }
}

fn node_voltage(
    nodes: &HashMap<Point, Option<usize>>,
    values: &[f64],
    point: Point,
) -> Option<f64> {
    nodes
        .get(&point)
        .map(|index| index.map_or(0.0, |i| values[i]))
}

#[derive(Clone, Copy)]
struct Branch {
    kind: Part,
    terminals: [Option<usize>; 2],
    controls: [Option<usize>; 2],
    secondary: Option<([Option<usize>; 2], f64)>,
    internal: Option<([Option<usize>; 2], f64)>,
    source: Option<usize>,
    sense_source: Option<usize>,
    optical_transfer: bool,
    op_amp: Option<op_amp::OpAmpModel>,
    op_amp_rails: [Option<usize>; 2],
    op_amp_drive: Option<usize>,
    step_model: bool,
    conductance: f64,
    series_resistance: f64,
    history_scale: f64,
    position: Option<u64>,
    closed: bool,
    /// Pin that carries a gate's output current.
    output_pin: u8,
    /// Operation of a relay, as an index into `RELAY_MODES`.
    mode: u8,
    value: f64,
    frequency: f64,
    extra: [f64; parts::EXTRA_FIELDS],
    sweep: waveform::Sweep,
    last_voltage: f64,
    last_current: f64,
    state: [f64; 4],
}

impl Branch {
    fn from_primitive(
        primitive: compounds::Primitive,
        branch_index: usize,
        settings: Settings,
        next_index: &mut usize,
    ) -> Self {
        let compounds::Primitive {
            kind,
            analog,
            initial,
            pins,
            optical_transfer,
        } = primitive;
        let mut allocate = || {
            let index = *next_index;
            *next_index += 1;
            index
        };
        let mut extra = std::array::from_fn(|i| analog.extra(i));
        let mut gate_state = [0.0; 4];
        let mut output_pin = 0;
        let value = analog.value();
        let dt = settings.step();
        let integration = if settings.trapezoidal() { 2.0 } else { 1.0 };
        let series_resistance = analog.series_resistance();
        let mut terminals = [pins[0], pins[1]];
        let mut controls = [None; 2];
        let op_amp = (kind == Part::ConfigurableOpAmp).then(|| op_amp::OpAmpModel(analog.op_amp()));
        let op_amp_drive = op_amp
            .filter(|model| model.0.is_dynamic())
            .map(|_| allocate());
        let op_amp_rails = if op_amp.is_some() {
            [pins[3], pins[4]]
        } else {
            [None; 2]
        };
        let mut secondary = None;
        let mut internal = None;
        let position = kind.mechanical().then_some(initial);
        let closed = match kind {
            Part::Spdt => initial < u64::from(analog.throw_count()),
            // A spark gap inside a packaged part can start conducting.
            Part::PushSwitch | Part::Switch | Part::SparkGap => initial != 0,
            _ => false,
        };
        let companion = match kind {
            Part::Resistor => 1.0 / value,
            part if part.capacitive() => integration * value * 1e-6 / dt,
            Part::Inductor => dt / (integration * value),
            Part::Photoresistor => 1.0 / ((10001.0 - value) * 10.0).round().max(1.0),
            Part::Thermistor => {
                let [r25, r50, ..]: [f64; parts::EXTRA_FIELDS] = extra;
                let k25 = 298.15_f64.recip();
                let beta = (r25.ln() - r50.ln()) / (k25 - 323.15_f64.recip());
                (r25 * (beta * ((273.15 + value).recip() - k25)).exp())
                    .round()
                    .max(1.0)
                    .recip()
            }
            Part::DifferentialProbe if value > 0.0 => value.recip(),
            Part::Potentiometer => {
                let position = extra[0] / 100.0;
                terminals = [pins[0], pins[2]];
                secondary = Some(([pins[1], pins[2]], (value * (1.0 - position)).recip()));
                (value * position).recip()
            }
            Part::AnalogSwitch => {
                controls = [pins[2], None];
                0.0
            }
            Part::Vcvs | Part::Vccs | Part::Ccvs | Part::Cccs => {
                terminals = [pins[2], pins[3]];
                controls = [pins[0], pins[1]];
                0.0
            }
            part if part.has_transistor_layout() => {
                terminals = [pins[1], pins[2]];
                controls = [pins[0], None];
                0.0
            }
            Part::OpAmp | Part::ConfigurableOpAmp | Part::Comparator => {
                terminals = [pins[2], None];
                controls = [pins[1], pins[0]];
                0.0
            }
            Part::Schmitt | Part::InvertingSchmitt | Part::DelayBuffer | Part::TriStateBuffer => {
                terminals = [pins[1], None];
                controls = [pins[0], pins[2]];
                0.0
            }
            part if part.is_gate() => {
                // The solver's logic devices read the inputs.
                let profile =
                    logic::Family::from_field(extra[0]).profile(extra[1], extra[3] != 0.0);
                let start_high = extra[2] != 0.0;
                output_pin = analog.pins(kind).len() - 1;
                let output = pins[output_pin];
                terminals = [output, None];
                if profile.resistance > 0.0 {
                    let pin = Some(allocate());
                    internal = Some(([pin, output], profile.resistance.recip()));
                    terminals = [pin, None];
                }
                extra = [profile.high, profile.low, profile.delay, profile.slew, 0.0];
                let level = f64::from(start_high);
                let voltage = if start_high {
                    profile.high
                } else {
                    profile.low
                };
                gate_state = [level, level, 0.0, voltage];
                0.0
            }
            Part::CciiPlus | Part::CciiMinus => {
                terminals = [pins[0], None];
                controls = [pins[1], pins[2]];
                0.0
            }
            Part::AnalogSwitchSpdt => {
                controls = [pins[2], pins[3]];
                0.0
            }
            Part::Transformer | Part::Gyrator | Part::TransmissionLine => {
                controls = [pins[2], pins[3]];
                if kind == Part::TransmissionLine {
                    value.recip()
                } else {
                    0.0
                }
            }
            Part::TappedTransformer | Part::Relay => {
                controls = [pins[2], pins[3]];
                secondary = Some(([pins[3], pins[4]], 0.0));
                if kind == Part::Relay {
                    (value / dt + extra[0]).recip()
                } else {
                    0.0
                }
            }
            Part::Crystal => models::crystal_conductance(value, extra, dt, settings.trapezoidal()),
            part if part.mechanical() => {
                if kind == Part::Spdt && closed {
                    terminals[1] = pins[1 + initial as usize];
                }
                if closed && value > 0.0 {
                    value.recip()
                } else {
                    0.0
                }
            }
            part if part.junction() && part != Part::Varactor && series_resistance > 0.0 => {
                let pin = Some(allocate());
                internal = Some(([pin, terminals[1]], series_resistance.recip()));
                terminals[1] = pin;
                0.0
            }
            _ => 0.0,
        };
        let sense_source = (matches!(kind, Part::Ccvs | Part::Cccs) && controls[0] != controls[1])
            .then(&mut allocate);
        let source = (kind.is_voltage_source()
            || matches!(
                kind,
                Part::Vcvs
                    | Part::OpAmp
                    | Part::ConfigurableOpAmp
                    | Part::Ccvs
                    | Part::CciiPlus
                    | Part::CciiMinus
                    | Part::Schmitt
                    | Part::InvertingSchmitt
                    | Part::DelayBuffer
            )
            || kind.is_gate()
            || (closed && value == 0.0 || kind == Part::Ammeter) && terminals[0] != terminals[1])
            .then(&mut allocate);
        let dynamic_resistance = if kind.capacitive() || kind == Part::Inductor {
            series_resistance
        } else {
            0.0
        };
        let history_scale = 1.0 / (1.0 + companion * dynamic_resistance);
        Self {
            kind,
            terminals,
            controls,
            source,
            sense_source,
            optical_transfer,
            op_amp,
            op_amp_rails,
            op_amp_drive,
            step_model: kind.has_step_model(),
            conductance: companion * history_scale,
            secondary,
            internal,
            series_resistance: dynamic_resistance,
            history_scale,
            position,
            closed,
            output_pin: output_pin as u8,
            mode: if kind == Part::Relay {
                analog.relay_mode()
            } else {
                0
            },
            value,
            extra,
            frequency: analog.frequency(),
            sweep: waveform::Sweep::new(extra[0]),
            last_voltage: if kind.capacitive() { extra[0] } else { 0.0 },
            state: match kind {
                Part::Battery => [extra[3] / 100.0, 0.0, 0.0, 0.0],
                Part::Lamp => [300.0, 0.0, 0.0, 0.0],
                Part::Noise => [branch_index as f64 + 1.0, 0.0, 0.0, 0.0],
                part if part.is_gate() => gate_state,
                _ => [0.0; 4],
            },
            last_current: if kind == Part::Inductor {
                extra[0]
            } else {
                0.0
            },
        }
    }

    fn inherit_history(&mut self, old: &Self) {
        self.last_current = old.last_current;
        self.last_voltage = old.last_voltage;
        self.sweep = old.sweep;
        self.state = old.state;
        if self.op_amp_drive.is_some() && old.op_amp_drive.is_none() {
            self.state[0] = old.last_voltage;
        }
        if exact::held_switch(old.kind) {
            self.closed = old.closed;
            self.position = old.position;
        }
    }

    fn reverse_voltage_fault(&self) -> bool {
        self.kind == Part::PolarCapacitor && self.last_voltage < -self.extra[1]
    }

    fn voltage(&self, x: &[f64]) -> f64 {
        let [a, b] = self.terminals.map(|pin| pin.map_or(0.0, |i| x[i]));
        a - b
    }

    fn history(&self, trapezoidal: bool) -> f64 {
        match self.kind {
            Part::Capacitor | Part::PolarCapacitor => {
                -self.conductance * self.last_voltage
                    - if trapezoidal {
                        self.history_scale * self.last_current
                    } else {
                        0.0
                    }
            }
            Part::Inductor => {
                self.history_scale * self.last_current
                    + if trapezoidal {
                        self.conductance * self.last_voltage
                    } else {
                        0.0
                    }
            }
            Part::Current | Part::Ohmmeter => self.value * 1e-3,
            _ => 0.0,
        }
    }

    fn companion_current(&self, voltage: f64, trapezoidal: bool) -> f64 {
        if self.kind.capacitive() {
            let memory = if trapezoidal {
                -self.history_scale * self.last_current
            } else {
                0.0
            };
            self.conductance
                .mul_add(voltage - self.last_voltage, memory)
        } else {
            self.conductance.mul_add(voltage, self.history(trapezoidal))
        }
    }
    fn nonlinear(&self) -> bool {
        self.kind.junction_layout().is_some()
            || matches!(self.kind, Part::OpAmp | Part::AnalogSwitch)
            || self.op_amp.is_some_and(|model| {
                model.has_limits() || model.0.enabled(op_amp::Effect::SlewRate)
            })
            || self.changing_model()
    }

    fn op_amp_rail_voltages(&self, solution: &[f64]) -> [f64; 2] {
        self.op_amp_rails
            .map(|pin| pin.map_or(0.0, |index| solution[index]))
    }

    fn op_amp_constraint(
        &self,
        model: &op_amp::OpAmpModel,
        solution: &[f64],
    ) -> op_amp::Constraint {
        model.constraint(
            difference(self.controls, solution),
            self.voltage(solution),
            -solution[self.source.unwrap()],
            self.op_amp_rail_voltages(solution),
            self.op_amp_drive.map(|index| solution[index]),
        )
    }

    fn stamp_op_amp(&self, matrix: &mut impl Stamp, constraint: op_amp::Constraint) -> f64 {
        use op_amp::Constraint;
        match constraint {
            Constraint::Gain(gain) => {
                if gain.is_none() {
                    matrix.add(self.source, self.terminals[0], -1.0);
                }
                let [plus, minus] = self.controls;
                let gain = gain.unwrap_or(1.0);
                matrix.add(self.source, plus, -gain);
                matrix.add(self.source, minus, gain);
                0.0
            }
            Constraint::TrackDrive => {
                matrix.add(self.source, self.op_amp_drive, -1.0);
                0.0
            }
            Constraint::Swing { high, headroom } => {
                let rail = self.op_amp_rails[usize::from(!high)];
                matrix.add(self.source, rail, -1.0);
                if high { -headroom } else { headroom }
            }
            Constraint::Current(current) => {
                matrix.add(self.source, self.terminals[0], -1.0);
                matrix.add(self.source, self.source, -1.0);
                current
            }
        }
    }

    fn op_amp_drive_constraint(
        &self,
        model: &op_amp::OpAmpModel,
        solution: &[f64],
        step: f64,
        seed: bool,
    ) -> op_amp::DriveConstraint {
        model.drive_constraint(
            difference(self.controls, solution),
            solution[self.op_amp_drive.unwrap()],
            self.state[0],
            step,
            seed,
        )
    }

    fn stamp_op_amp_drive(&self, matrix: &mut impl Stamp, constraint: op_amp::DriveConstraint) {
        let row = self.op_amp_drive;
        let [plus, minus] = self.controls;
        matrix.add(row, row, constraint.drive);
        matrix.add(row, plus, constraint.differential);
        matrix.add(row, minus, -constraint.differential);
    }

    fn source_voltage(&self, time: f64) -> f64 {
        use std::f64::consts::TAU;
        if self.kind.is_gate() {
            return self.gate_voltage();
        }
        if !self.kind.is_voltage_source() {
            return 0.0;
        }
        if self.kind == Part::LogicInput {
            // A three-level input has a middle position between low and high.
            let top = if self.extra[1] != 0.0 { 2.0 } else { 1.0 };
            let fraction = (self.position.unwrap_or(0) as f64 / top).min(1.0);
            return self.extra[0] + fraction * (self.value - self.extra[0]);
        }
        if self.step_model
            && let Some(voltage) = self.extended_source(time)
        {
            return voltage;
        }
        if self.kind == Part::Sweep {
            return self.value * self.sweep.value();
        }
        if !self.kind.periodic() {
            return self.value;
        }
        let phase = (self.frequency * time + self.extra[1] / 360.0).rem_euclid(1.0);
        let waveform = if matches!(self.kind, Part::AcVoltage | Part::AcRail) {
            (TAU * phase).sin()
        } else {
            self.piecewise_waveform()
                .expect("periodic source without a waveform")
                .value(phase)
        };
        waveform * self.value + self.extra[0]
    }

    fn piecewise_waveform(&self) -> Option<waveform::Piecewise> {
        waveform::Piecewise::new(
            self.kind,
            self.extra[2] / 100.0,
            self.extra[3] * 1e-6 * self.frequency,
        )
    }

    fn diode(&self, voltage: f64) -> (f64, f64) {
        if self.kind == Part::TunnelDiode {
            return models::tunnel_diode(voltage);
        }
        let leakage = self.extra[0];
        let scale = self.extra[1] * THERMAL_VOLTAGE;
        let (mut current, mut slope) = exponential(voltage, leakage, scale);
        if self.kind == Part::Zener && voltage < 0.0 {
            let (reverse, _) = self.zener_reverse_law(voltage);
            current -= reverse;
            slope += reverse / THERMAL_VOLTAGE;
        }
        (current, slope)
    }

    fn zener_reverse_law(&self, voltage: f64) -> (f64, bool) {
        let exponent = (-voltage - self.zener_offset()) / THERMAL_VOLTAGE;
        (self.extra[0] * exponent.min(80.0).exp(), exponent >= 80.0)
    }

    fn zener_offset(&self) -> f64 {
        self.value - THERMAL_VOLTAGE * (0.005 / self.extra[0] - 1.0).ln()
    }

    fn limit_diode(&self, target: f64, previous: f64) -> f64 {
        if self.kind == Part::TunnelDiode {
            return target.clamp(previous - 1.0, previous + 1.0);
        }
        if self.kind == Part::Zener && target < 0.0 {
            let offset = self.zener_offset();
            -(limit_forward(
                -target - offset,
                -previous - offset,
                self.extra[0],
                THERMAL_VOLTAGE,
            ) + offset)
        } else {
            limit_forward(
                target,
                previous,
                self.extra[0],
                self.extra[1] * THERMAL_VOLTAGE,
            )
        }
    }

    fn opamp_tangent(&self, input: f64) -> (f64, f64) {
        let lower = self.extra[0].min(self.extra[1]);
        let upper = self.extra[0].max(self.extra[1]);
        let midpoint = (lower + upper) * 0.5;
        let projected = midpoint + self.value * input;
        if projected < lower || projected > upper {
            let limit = projected.clamp(lower, upper);
            let slope = 1e-4;
            (slope, limit - slope * (limit - midpoint) / self.value)
        } else {
            (self.value, midpoint)
        }
    }

    fn switch_conductance(&self, solution: &[f64]) -> f64 {
        self.switch_conductance_for(self.switch_selected(difference(self.controls, solution)))
    }

    fn switch_selected(&self, voltage: f64) -> bool {
        (voltage >= self.extra[1]) ^ (self.extra[2] != 0.0)
    }

    fn switch_conductance_for(&self, closed: bool) -> f64 {
        if closed {
            self.value.recip()
        } else if self.extra[3] != 0.0 {
            0.0
        } else {
            self.extra[0].recip()
        }
    }
}

fn exponential(voltage: f64, saturation: f64, scale: f64) -> (f64, f64) {
    let exponent = (voltage / scale).min(80.0);
    (
        saturation * exponent.exp_m1(),
        saturation * exponent.exp() / scale,
    )
}

fn limit_forward(target: f64, old: f64, saturation: f64, scale: f64) -> f64 {
    if target - old > 2.0 * scale
        && target > scale * (scale / (std::f64::consts::SQRT_2 * saturation)).ln()
    {
        let old = old.max(0.0);
        old + scale * ((target - old) / scale).ln_1p()
    } else {
        target
    }
}

fn difference(terminals: [Option<usize>; 2], vector: &[f64]) -> f64 {
    let [a, b] = terminals.map(|terminal| terminal.map_or(0.0, |index| vector[index]));
    a - b
}

fn current_agrees(actual: f64, predicted: f64) -> bool {
    actual.is_finite()
        && predicted.is_finite()
        && (actual - predicted).abs() <= 1e-11 + 1e-8 * actual.abs().max(predicted.abs())
}

enum NonlinearReduction {
    None,
    Diode(Box<diode_reduction::Reduction>),
    DeferredNewton,
    Newton(Box<newton_reduction::Reduction>),
}

impl NonlinearReduction {
    fn newton(matrix: &Matrix, branches: &[Option<Branch>], factorization: Factorization) -> Self {
        newton_reduction::Reduction::new(matrix, branches, factorization)
            .map_or(Self::None, |plan| Self::Newton(Box::new(plan)))
    }
}

pub struct Solver {
    flow_topology: wire_flow::Topology,
    flow_shunts: Vec<(usize, usize)>,
    settings: Settings,
    branches: Vec<Option<Branch>>,
    semiconductor_devices: Vec<semiconductor_solver::Device>,
    compounds: Vec<Option<compounds::Compound>>,
    logic: Vec<logic::Device>,
    lines: Vec<Option<models::Line>>,
    rasters: Vec<raster::Raster>,
    points: Arc<VoltageNodes>,
    base: Matrix,
    factor: Option<Lu>,
    exact: Option<exact::StoragePlan>,
    exact_op_amp: Option<Box<op_amp::ExactDrive>>,
    reduce_diode: bool,
    factorization: Factorization,
    nonlinear_reduction: NonlinearReduction,
    #[cfg(test)]
    reduced_newton_steps: u64,
    nonlinear: bool,
    time_dependent: bool,
    solution: Vec<f64>,
    rhs: Vec<f64>,
    candidate: Vec<f64>,
    correction: Vec<f64>,

    time: f64,
    error: Option<&'static str>,
    floating: usize,
    trace_history: TraceHistory,
}

impl Solver {
    pub fn new(circuit: &Circuit, settings: Settings) -> Self {
        Self::with_reduction_options(circuit, settings, false, Factorization::Current)
    }

    pub fn experimental_diode_reduction(circuit: &Circuit, settings: Settings) -> Self {
        Self::with_reduction_options(circuit, settings, true, Factorization::Current)
    }

    /// Reduced Newton with the faer sparse factorization for the eliminated
    /// linear block, instead of the current portable/sparse path. Only
    /// available with the `faer` feature; without it the constructor does
    /// not exist, so no shipped binary can select it.
    #[cfg(feature = "faer")]
    pub fn experimental_faer_reduction(circuit: &Circuit, settings: Settings) -> Self {
        Self::with_reduction_options(circuit, settings, false, Factorization::Faer)
    }

    fn with_reduction_options(
        circuit: &Circuit,
        settings: Settings,
        reduce_diode: bool,
        factorization: Factorization,
    ) -> Self {
        let mut solver = Self {
            flow_topology: wire_flow::Topology::default(),
            flow_shunts: Vec::new(),
            settings,
            branches: Vec::new(),
            semiconductor_devices: Vec::new(),
            compounds: Vec::new(),
            logic: Vec::new(),
            lines: Vec::new(),
            rasters: Vec::new(),
            points: Arc::default(),
            base: Matrix::zero(0),
            factor: None,
            exact: None,
            exact_op_amp: None,
            reduce_diode,
            factorization,
            nonlinear_reduction: NonlinearReduction::None,
            #[cfg(test)]
            reduced_newton_steps: 0,
            nonlinear: false,
            time_dependent: false,
            solution: Vec::new(),
            rhs: Vec::new(),
            candidate: Vec::new(),
            correction: Vec::new(),

            time: 0.0,
            error: None,
            floating: 0,
            trace_history: TraceHistory::new(settings.step()),
        };
        solver.error = solver.compile(circuit).err();
        solver.time_dependent = solver
            .semiconductor_devices
            .iter()
            .any(|device| device.active())
            || solver.branches.iter().flatten().any(|branch| {
                branch.kind.periodic()
                    || branch.kind.capacitive()
                    || matches!(branch.kind, Part::Sweep | Part::Inductor)
                    || branch.time_dependent_model()
                    || branch.op_amp_drive.is_some()
            });
        solver
    }

    fn compile(&mut self, circuit: &Circuit) -> Result<(), &'static str> {
        let topology::Topology {
            points,
            pins,
            flow,
            flow_vertices,
        } = topology::Topology::new(circuit)?;
        self.flow_topology = flow;
        self.points = Arc::new(points);
        let mut next_index = flow_vertices.len();
        let mut remaining_pixels = 2_000_000;
        for (index, (node, pins)) in circuit.nodes.iter().zip(&pins).enumerate() {
            if node.kind == Kind::Analog(Part::CrtDisplay) {
                self.rasters.push(raster::Raster::new(
                    index,
                    pins[..6].try_into().unwrap(),
                    node.analog,
                    self.settings.step(),
                    &mut remaining_pixels,
                )?);
            }
        }
        let logic_pins = pins.clone();
        let (components, compounds) = compounds::expand(circuit, pins, &mut next_index);
        self.logic = circuit
            .nodes
            .iter()
            .zip(&logic_pins)
            .enumerate()
            .filter_map(|(index, (node, pins))| {
                let Kind::Analog(kind) = node.kind else {
                    return None;
                };
                let mut outputs = [index; logic::MAX_OUTPUTS];
                match &compounds[index] {
                    Some(compound) if kind.is_flip_flop() => {
                        outputs[..2].copy_from_slice(&[compound.child(0), compound.child(1)]);
                    }
                    Some(compound) if kind == Part::Timer555 => {
                        outputs[..2].copy_from_slice(&[compound.child(2), compound.child(4)]);
                    }
                    Some(compound) if node.analog.logic_outputs(kind).is_some() => {
                        let count = node.analog.logic_outputs(kind).unwrap().len();
                        for (stage, output) in outputs[..count].iter_mut().enumerate() {
                            *output = compound.child(stage);
                        }
                    }
                    Some(compound) if kind == Part::Relay => {
                        // One relay primitive per pole. The first has the coil.
                        let poles = usize::from(node.analog.relay_poles());
                        for (pole, output) in outputs[..poles].iter_mut().enumerate() {
                            *output = compound.child(pole);
                        }
                    }
                    // The switch in the main path.
                    // The emitter junction and the lower bar.
                    Some(compound) if kind == Part::Ujt => {
                        outputs[..2].copy_from_slice(&[compound.child(0), compound.child(1)]);
                    }
                    // The output stage and the four steering switches.
                    Some(compound) if kind == Part::Vco => {
                        for (stage, output) in outputs[..5].iter_mut().enumerate() {
                            *output = compound.child(stage);
                        }
                    }
                    Some(compound) if kind == Part::Scr => {
                        let bidirectional = node.analog.structure(kind, 0) != 0;
                        outputs[0] = compound.child(if bidirectional { 2 } else { 0 });
                    }
                    None if kind.is_gate() => {}
                    _ => return None,
                }
                Some(logic::Device::new(kind, node.analog, pins, outputs))
            })
            .collect();
        self.compounds = compounds;
        let physical_count = next_index;
        let mut branches = Vec::with_capacity(components.len());
        for (index, component) in components.into_iter().enumerate() {
            let Some(component) = component else {
                branches.push(None);
                continue;
            };
            let compounds::Primitive { kind, pins, .. } = component;
            if let Some(family) = kind.semiconductor_family() {
                let model = circuit
                    .nodes
                    .get(index)
                    .and_then(Node::semiconductor_settings)
                    .unwrap_or_else(|| semiconductor::Settings::new(family));
                self.semiconductor_devices
                    .push(semiconductor_solver::Device::new(
                        index,
                        model,
                        [pins[0], pins[1], pins[2]],
                    ));
            }
            branches.push(Some(Branch::from_primitive(
                component,
                index,
                self.settings,
                &mut next_index,
            )));
        }
        let size = next_index;
        let assembly::Assembly {
            mut matrix,
            exact_branches,
            nonlinear,
            floating,
            flow_shunts,
        } = assembly::Assembly::new(
            &branches,
            size,
            physical_count,
            &flow_vertices,
            self.settings,
        )?;
        self.nonlinear = nonlinear;
        self.floating = floating;
        self.flow_shunts = flow_shunts;
        let mut line_samples_remaining = 1_000_000;
        self.lines = branches
            .iter()
            .map(|branch| {
                branch
                    .filter(|branch| branch.kind == Part::TransmissionLine)
                    .map(|branch| {
                        models::Line::new(
                            branch.extra[0],
                            branch.extra[1],
                            self.settings,
                            &mut line_samples_remaining,
                        )
                    })
                    .transpose()
            })
            .collect::<Result<_, _>>()?;
        if let Some(stride) = self
            .lines
            .iter()
            .flatten()
            .map(models::Line::scope_stride)
            .min()
        {
            self.trace_history.stride = self.trace_history.stride.min(stride);
        }
        self.branches = branches;
        self.solution.resize(size, 0.0);
        self.rhs.resize(size, 0.0);
        self.candidate.resize(size, 0.0);
        self.correction.resize(size, 0.0);
        if let Some(indices) = exact_branches {
            self.exact = exact::StoragePlan::new(&matrix, &self.branches, &indices, self.settings);
            for index in indices {
                let branch = self.branches[index].as_ref().unwrap();
                matrix.conductance(branch.terminals, branch.conductance);
                if exact::storage_count(branch) > 1 || branch.kind == Part::Battery {
                    branch.stamp_model(
                        &mut Stamping::matrix_only(&mut matrix),
                        self.settings,
                        false,
                    );
                }
            }
        }
        if self.settings.integration == Integration::ExactRcRl {
            self.exact_op_amp = op_amp::ExactDrive::new(&matrix, &self.branches).map(Box::new);
        }
        for branch in self.branches.iter().flatten() {
            if branch.op_amp_drive.is_some() && !branch.nonlinear() {
                let model = branch.op_amp.unwrap();
                branch
                    .stamp_op_amp_drive(&mut matrix, model.linear_drive(0.0, self.settings.step()));
            }
        }
        if !self.nonlinear {
            if !matches!(self.exact, Some(exact::StoragePlan::Linear(_))) {
                self.factor = Some(matrix.factor_cached().ok_or_else(|| {
                    if self.branches.iter().flatten().any(|branch| {
                        branch.op_amp.is_some_and(|model| model.gain().is_none())
                    }) {
                        "Ideal configurable op-amp constraints are incompatible or underdetermined. Check the feedback connections."
                    } else {
                        SINGULAR_CIRCUIT
                    }
                })?);
            }
        } else {
            self.nonlinear_reduction = self.select_nonlinear_reduction(&matrix);
        }
        self.base = matrix;
        Ok(())
    }

    fn select_nonlinear_reduction(&mut self, matrix: &Matrix) -> NonlinearReduction {
        let hybrid = self.settings.integration == Integration::ExactRcRl;
        if (self.reduce_diode || hybrid)
            && let Some(plan) = diode_reduction::Reduction::new(
                matrix,
                &self.branches,
                &self.semiconductor_devices,
                &mut self.correction,
            )
        {
            return NonlinearReduction::Diode(Box::new(plan));
        }
        if !hybrid {
            NonlinearReduction::None
        } else if self.exact.is_some() {
            NonlinearReduction::DeferredNewton
        } else {
            NonlinearReduction::newton(matrix, &self.branches, self.factorization)
        }
    }

    pub fn after_switch(&self, circuit: &Circuit) -> Self {
        let mut next = Self::with_reduction_options(
            circuit,
            self.settings,
            self.reduce_diode,
            self.factorization,
        );
        for (old, new) in self.branches.iter().zip(&mut next.branches) {
            if let (Some(old), Some(new)) = (old, new) {
                new.inherit_history(old);
            }
        }
        for (old, new) in self.lines.iter().zip(&mut next.lines) {
            if let (Some(old), Some(new)) = (old, new) {
                new.preserve(old);
            }
        }
        for (old, new) in self.rasters.iter().zip(&mut next.rasters) {
            new.preserve(old);
        }
        for (old, new) in self.logic.iter().zip(&mut next.logic) {
            if old.outputs == new.outputs && old.kind == new.kind {
                new.levels = old.levels;
                new.state = old.state;
                new.count = old.count;
            }
        }
        for device in &mut next.semiconductor_devices {
            if let Ok(index) = self
                .semiconductor_devices
                .binary_search_by_key(&device.index, |old| old.index)
            {
                device.preserve(&self.semiconductor_devices[index], &self.solution);
            }
        }
        next.time = self.time;
        next.trace_history.clone_from(&self.trace_history);
        next.trace_history.resolve(&next.points);
        next
    }

    /// Stored factor values and approximate storage for the reduced-Newton
    /// linear block, when this solver runs a Newton reduction. `None` for
    /// full Newton, diode reduction, and a deferred reduction that has not
    /// materialized yet (advance the solver once first).
    pub fn linear_factor_stats(&self) -> Option<FactorStats> {
        match &self.nonlinear_reduction {
            NonlinearReduction::Newton(plan) => plan.linear_factor_stats(),
            _ => None,
        }
    }

    pub fn active(&self) -> bool {
        self.error.is_none() && self.time_dependent
    }

    pub fn advance(&mut self) -> bool {
        use exact::StoragePlan;

        if self.error.is_some() {
            return false;
        }
        let time_step = self.settings.step();
        let held_models_prepared = matches!(
            self.exact,
            Some(StoragePlan::Switched(_) | StoragePlan::Variable(_))
        );
        let exact = match &mut self.exact {
            Some(StoragePlan::Linear(plan)) => {
                let ready = plan.ready(&self.branches, self.time);
                let step = if ready {
                    plan.advance(
                        &mut self.branches,
                        &self.lines,
                        &mut self.candidate,
                        self.time,
                        time_step,
                    )
                } else {
                    None
                };
                if step.is_none() {
                    if ready || self.factor.is_some() {
                        self.exact = None;
                    }
                    if !self.nonlinear && self.factor.is_none() {
                        self.factor = self.base.factor_cached();
                    }
                    if !self.nonlinear && self.factor.is_none() {
                        self.error = Some(SINGULAR_CIRCUIT);
                        return false;
                    }
                }
                step
            }
            Some(StoragePlan::Switched(plan)) => plan.advance(
                &mut self.branches,
                &self.lines,
                &mut self.candidate,
                self.time,
                self.settings,
            ),
            Some(StoragePlan::Variable(plan)) => plan.advance(
                &mut self.branches,
                &self.lines,
                &mut self.candidate,
                self.time,
                self.settings,
            ),
            None => self.exact_op_amp.as_ref().and_then(|plan| {
                plan.advance(&self.branches, &mut self.candidate, time_step)
                    .then_some(self.time + time_step)
            }),
        };
        if exact.is_none() && !self.solve_numeric_step(held_models_prepared) {
            return false;
        }
        let diode_sample = match &mut self.nonlinear_reduction {
            NonlinearReduction::Diode(plan) if exact.is_none() => plan.take_sample(),
            _ => None,
        };
        std::mem::swap(&mut self.solution, &mut self.candidate);
        for (branch, line) in self.branches.iter_mut().zip(&mut self.lines) {
            let Some(branch) = branch else { continue };
            if let Some(model) = &branch.op_amp {
                let rails = branch.op_amp_rail_voltages(&self.solution);
                if !model.valid_rails(rails) {
                    self.error = Some("Configurable op-amp supplies leave no valid output swing.");
                    return false;
                }
                let [plus, minus] = branch
                    .controls
                    .map(|pin| pin.map_or(0.0, |i| self.solution[i]));
                if let Some(error) = model.common_mode_fault(0.5 * plus + 0.5 * minus, rails) {
                    self.error = Some(error);
                    return false;
                }
                if let Some(drive) = branch.op_amp_drive {
                    branch.state[0] = self.solution[drive];
                }
            }
            let exact_battery = exact.is_some() && branch.kind == Part::Battery;
            if exact.is_some() && exact::storage_count(branch) != 0 && !exact_battery {
                if branch.kind == Part::Crystal {
                    branch.last_current = branch.state[2] + branch.state[3];
                    if !branch.last_current.is_finite() {
                        self.error = Some("Analog solution exceeded the numeric range.");
                        return false;
                    }
                }
                if branch.reverse_voltage_fault() {
                    self.error = Some(CAPACITOR_REVERSE_VOLTAGE);
                    return false;
                }
                continue;
            }
            let v = branch.voltage(&self.solution);
            branch.last_current = if let Some(line) = line {
                line.finish(branch, v, &self.solution)
            } else if branch.step_model
                && !exact_battery
                && let Some(current) = branch.finish_model(
                    v,
                    &self.solution,
                    self.settings,
                    self.time,
                    exact.map(|_| exact::sampled_control(branch)),
                )
            {
                current
            } else if let Some(source) = branch.source {
                if branch.op_amp.is_some() {
                    -self.solution[source]
                } else {
                    self.solution[source]
                }
            } else if branch.kind.junction() {
                branch.diode(v).0
            } else if branch.kind.transistor() {
                branch
                    .transistor_model(branch.transistor_voltages(&self.solution))
                    .main_current()
            } else if branch.kind == Part::AnalogSwitch {
                let conductance = if exact.is_some() {
                    branch.switch_conductance_for(exact::sampled_control(branch) != 0)
                } else {
                    branch.switch_conductance(&self.solution)
                };
                conductance * v
            } else if branch.kind == Part::Vccs {
                branch.value * difference(branch.controls, &self.solution)
            } else {
                branch.companion_current(v, self.settings.trapezoidal())
            };
            branch.last_voltage = (-branch.series_resistance).mul_add(branch.last_current, v);
            if !branch.last_current.is_finite() || !branch.last_voltage.is_finite() {
                self.error = Some("Analog solution exceeded the numeric range.");
                return false;
            }
            if branch.reverse_voltage_fault() {
                self.error = Some(CAPACITOR_REVERSE_VOLTAGE);
                return false;
            }
            if exact_battery {
                branch.advance_battery_charge(branch.last_current, time_step);
            }
            if branch.kind == Part::Sweep {
                branch.sweep.advance(branch.extra, self.settings.step());
            }
        }
        for device in &mut self.logic {
            device.step(&self.solution, &mut self.branches, time_step);
        }
        for device in &mut self.semiconductor_devices {
            let sample = diode_sample
                .filter(|(index, _)| *index == device.index)
                .map(|(_, sample)| sample);
            let Some(current) = device.accept(&self.solution, self.settings, sample) else {
                self.error = Some("Semiconductor solution exceeded the numeric range.");
                return false;
            };
            let branch = self.branches[device.index].as_mut().unwrap();
            branch.last_current = current;
            branch.last_voltage = branch.voltage(&self.solution);
        }
        self.time = exact.unwrap_or(self.time + time_step);
        for raster in &mut self.rasters {
            raster.observe(self.time, &self.solution);
        }
        if self.trace_history.ready(self.time_dependent) {
            self.record();
        }
        true
    }

    fn solve_numeric_step(&mut self, held_models_prepared: bool) -> bool {
        if matches!(self.nonlinear_reduction, NonlinearReduction::DeferredNewton) {
            self.nonlinear_reduction = NonlinearReduction::newton(
                &self.base,
                &self.branches,
                self.factorization,
            );
        }
        self.rhs.fill(0.0);
        for (branch, line) in self.branches.iter_mut().zip(&self.lines) {
            let Some(branch) = branch else { continue };
            if branch.step_model
                && !(held_models_prepared
                    && (exact::held_switch(branch.kind) || exact::held_resistance(branch.kind)))
            {
                branch.prepare_model(self.settings);
            }
            if let Some(source) = branch.source {
                self.rhs[source] = branch.source_voltage(self.time);
            }
            if let Some(drive) = branch.op_amp_drive
                && !branch.nonlinear()
            {
                let model = branch.op_amp.unwrap();
                self.rhs[drive] = model
                    .linear_drive(branch.state[0], self.settings.step())
                    .rhs;
            }
            stamp_current(
                &mut self.rhs,
                branch.terminals,
                branch.history(self.settings.trapezoidal()),
            );
            if branch.step_model {
                branch.stamp_model_history(&mut self.rhs, self.settings);
            }
            if let Some(line) = line {
                line.stamp(branch, &mut self.rhs);
            }
        }
        if let Some(factor) = &mut self.factor {
            if !factor.solve_checked(
                &self.base,
                &self.rhs,
                &mut self.candidate,
                &mut self.correction,
            ) {
                self.error =
                    Some("Analog solution could not satisfy the circuit equations accurately.");
                return false;
            }
        } else if !self.solve_reduced() && !self.solve_nonlinear(false) {
            self.error.get_or_insert(
                "Analog solution did not converge. Check the circuit or reduce the time step.",
            );
            return false;
        }
        true
    }

    fn solve_reduced(&mut self) -> bool {
        match &mut self.nonlinear_reduction {
            NonlinearReduction::Diode(plan) => plan.solve(
                &self.base,
                &self.branches,
                &self.semiconductor_devices,
                self.settings,
                &mut self.rhs,
                &mut self.candidate,
                &mut self.correction,
            ),
            NonlinearReduction::Newton(_) => self.solve_nonlinear(true),
            NonlinearReduction::None | NonlinearReduction::DeferredNewton => false,
        }
    }

    fn solve_nonlinear(&mut self, reduced: bool) -> bool {
        let mut reduction = match (&mut self.nonlinear_reduction, reduced) {
            (NonlinearReduction::Newton(plan), true) => Some(plan.as_mut()),
            _ => None,
        };
        if let Some(plan) = &mut reduction
            && !plan.prepare(&self.rhs)
        {
            return false;
        }
        self.candidate.copy_from_slice(&self.solution);
        let mut devices = newton_devices::Devices::new(
            &self.branches,
            &self.semiconductor_devices,
            self.settings,
            &self.solution,
        );
        let mut next = vec![0.0; self.rhs.len()];
        let mut rhs = vec![0.0; self.rhs.len()];
        let mut matrix = Matrix::zero(
            reduction
                .as_ref()
                .map_or_else(|| self.base.size(), |plan| plan.port_count()),
        );
        let mut try_limit = false;
        let mut limit_attempts = 0;
        for _ in 0..100 {
            rhs.copy_from_slice(&self.rhs);
            if let Some(plan) = &mut reduction {
                let mut stamp = plan.stamp(&mut matrix);
                devices.stamp(&self.candidate, &mut stamp, &mut rhs, false);
                if !stamp.is_complete() || !plan.solve(&matrix, &rhs, &mut next) {
                    return false;
                }
            } else {
                matrix.copy_from(&self.base);
                devices.stamp(&self.candidate, &mut matrix, &mut rhs, try_limit);
                let Some(mut factor) = matrix.factor() else {
                    if !try_limit
                        && limit_attempts < 2
                        && self.branches.iter().flatten().any(|branch| {
                            branch.op_amp.is_some_and(|model| {
                                model.gain().is_none()
                                    && (model.has_limits()
                                        || model.0.enabled(op_amp::Effect::SlewRate))
                            })
                        })
                    {
                        try_limit = true;
                        limit_attempts += 1;
                        continue;
                    }
                    return false;
                };
                if !factor.solve_checked(&matrix, &rhs, &mut next, &mut self.correction) {
                    return false;
                }
            }
            if try_limit {
                try_limit = false;
                // Recheck the seed against the device's normal constraints.
                std::mem::swap(&mut self.candidate, &mut next);
                continue;
            }
            let damping = devices.damping(&self.candidate, &next);
            if damping < 1.0 {
                for (value, &target) in self.candidate.iter_mut().zip(&next) {
                    *value = damping.mul_add(target - *value, *value);
                }
                continue;
            }
            let converged = |next: &[f64]| devices.converged(&self.candidate, next);
            if converged(&next) {
                // Only the accepted Newton step needs the full residual check.
                // A repair can change nonlinear port voltages, so recheck it.
                if let Some(plan) = &mut reduction {
                    let Some(repaired) = plan.certify(&rhs, &mut next, &mut self.correction) else {
                        return false;
                    };
                    if repaired && !converged(&next) {
                        std::mem::swap(&mut self.candidate, &mut next);
                        continue;
                    }
                }
                std::mem::swap(&mut self.candidate, &mut next);
                #[cfg(test)]
                if reduced {
                    self.reduced_newton_steps += 1;
                }
                return true;
            }
            std::mem::swap(&mut self.candidate, &mut next);
        }
        false
    }

    /// The solution index of the net at a point. The inner `None` is ground.
    pub fn voltage_index(&self, point: Point) -> Option<Option<usize>> {
        self.points.get(&point).copied()
    }

    /// The solved voltage at an index from [`Self::voltage_index`].
    pub fn voltage_at(&self, index: Option<usize>) -> f64 {
        index.map_or(0.0, |index| {
            self.solution.get(index).copied().unwrap_or(0.0)
        })
    }

    pub fn latest_trace(&self) -> Option<&TraceRow> {
        self.trace_history.rows.back()
    }

    pub fn trace_channels(&self) -> &TraceChannels {
        &self.trace_history.channels
    }

    pub fn add_trace(&mut self, channel: TraceChannel) {
        if !self.accepts_trace(channel.target, &self.trace_history.channels) {
            return;
        }
        if let Some(slot) = self
            .trace_history
            .channels
            .iter_mut()
            .find(|slot| slot.is_none())
        {
            *slot = Some(channel);
            self.trace_history.resolve(&self.points);
            self.record();
        }
    }

    pub fn remove_trace(&mut self, slot: usize) {
        self.trace_history.remove(slot);
    }

    pub fn set_traces(&mut self, channels: TraceChannels) {
        let mut accepted = TraceChannels::default();
        for (index, channel) in channels.into_iter().enumerate() {
            accepted[index] =
                channel.filter(|channel| self.accepts_trace(channel.target, &accepted));
        }
        self.trace_history.replace(accepted, &self.points);
        self.record();
    }

    fn accepts_trace(&self, target: TraceTarget, channels: &TraceChannels) -> bool {
        self.traceable(target)
            && !channels.iter().flatten().any(|existing| {
                existing
                    .target
                    .same_signal(target, Some(self.points.as_ref()))
            })
    }

    fn traceable(&self, target: TraceTarget) -> bool {
        match target {
            TraceTarget::Voltage(point) => self.points.contains_key(&point),
            TraceTarget::VoltageBetween(a, b) => {
                self.points.contains_key(&a) && self.points.contains_key(&b)
            }
            TraceTarget::Current(index) => self.compounds.get(index).is_some_and(|compound| {
                compound.is_some()
                    || self.branches.get(index).is_some_and(|branch| {
                        branch.is_some_and(|branch| branch.kind.current_direction().is_some())
                    })
            }),
        }
    }

    fn branch_current(&self, index: usize) -> Option<f64> {
        if let Some(compound) = self.compounds.get(index)?.as_ref() {
            return Some(self.pin_currents(index)[compound.current_pin]);
        }
        self.branches
            .get(index)
            .copied()
            .flatten()
            .filter(|branch| {
                branch.kind.current_direction().is_some()
                    && !(branch.closed && branch.source.is_none() && branch.conductance == 0.0)
            })
            .map(|branch| branch.last_current)
    }

    fn pin_currents(&self, index: usize) -> [f64; PORTS] {
        if let Some(compound) = self.compounds[index].as_ref() {
            return compound.pin_currents(&self.branches, &self.solution);
        }
        if let Ok(device) = self
            .semiconductor_devices
            .binary_search_by_key(&index, |device| device.index)
        {
            return self.semiconductor_devices[device].pin_currents();
        }
        self.branches[index].map_or([0.0; PORTS], |branch| branch.pin_currents(&self.solution))
    }

    fn record(&mut self) {
        if self.error.is_some() {
            return;
        }
        let Some(resolved) = &self.trace_history.resolved else {
            return;
        };
        let values = std::array::from_fn(|index| {
            resolved[index]?.measure(&self.solution, |index| self.branch_current(index))
        });
        self.trace_history.record(self.time, values);
    }

    pub fn sample(&self) -> Sample {
        self.sample_with_flow(false)
    }

    pub fn sample_with_flow(&self, flow: bool) -> Sample {
        let available = self.error.is_none();
        let (wire_flow, pin_currents) = if available && flow {
            self.flow_topology.measure(
                (0..self.compounds.len()).map(|index| self.pin_currents(index)),
                &self.solution,
                &self.flow_shunts,
                FLOATING_CONDUCTANCE,
            )
        } else {
            (Vec::new(), Vec::new())
        };
        let switches: Vec<Option<u64>> = self
            .branches
            .iter()
            .zip(&self.compounds)
            .map(|(branch, compound)| {
                branch.and_then(|branch| branch.position).or_else(|| {
                    let compound = compound.as_ref()?;
                    compound
                        .position
                        .or_else(|| self.branches[compound.position_child?]?.position)
                })
            })
            .collect();
        Sample {
            wire_flow,
            pin_currents,
            time: self.time,
            active: self.active(),
            switches,
            voltage_nodes: Arc::clone(&self.points),
            node_values: if available {
                self.solution.clone()
            } else {
                Vec::new()
            },
            currents: (0..self.compounds.len())
                .map(|index| {
                    if available {
                        self.branch_current(index)
                    } else {
                        None
                    }
                })
                .collect(),
            error: self.error,
            floating: self.floating,
            trace_channels: self.trace_history.channels.clone(),
            trace: self.trace_history.rows.clone(),
            rasters: self
                .rasters
                .iter()
                .filter_map(|raster| Some((raster.component, raster.frame.clone()?)))
                .collect(),
        }
    }
}

pub const SI_PREFIXES: [(f64, &str); 21] = [
    (1e30, "Q"),
    (1e27, "R"),
    (1e24, "Y"),
    (1e21, "Z"),
    (1e18, "E"),
    (1e15, "P"),
    (1e12, "T"),
    (1e9, "G"),
    (1e6, "M"),
    (1e3, "k"),
    (1.0, ""),
    (1e-3, "m"),
    (1e-6, "µ"),
    (1e-9, "n"),
    (1e-12, "p"),
    (1e-15, "f"),
    (1e-18, "a"),
    (1e-21, "z"),
    (1e-24, "y"),
    (1e-27, "r"),
    (1e-30, "q"),
];

pub fn format_quantity(value: f64, unit: &str) -> String {
    quantity_parts(value, unit)
        .map_or_else(|| "—".into(), |(number, unit)| format!("{number} {unit}"))
}

/// The number and the prefixed unit of a quantity, or `None` when the value
/// is not finite.
pub fn quantity_parts(value: f64, unit: &str) -> Option<(String, String)> {
    let magnitude = value.abs();
    if !value.is_finite() {
        return None;
    }
    if magnitude == 0.0 {
        return Some(("0.00".into(), unit.into()));
    }

    for (scale, prefix) in SI_PREFIXES {
        // Promote values that would otherwise round to 1000.00 of the smaller unit.
        let scaled = value / scale;
        let absolute = scaled.abs();
        if absolute >= 0.999_995 {
            if absolute < 999.995 {
                return Some((format!("{scaled:.2}"), format!("{prefix}{unit}")));
            }
            break;
        }
    }
    Some((format!("{value:.2e}"), unit.into()))
}

#[cfg(test)]
mod tests {
    use super::NonlinearReduction::{Diode, Newton};
    use super::*;
    use crate::circuit::{Node, Wire};
    use proptest::prelude::*;
    use rstest::rstest;

    const A: Point = Point(0, 0);
    const B: Point = Point(80, 0);
    const C: Point = Point(160, 0);

    fn node(part: Part, point: Point) -> Node {
        Node::new(Kind::Analog(part), point, "")
    }

    fn series(part: Part, load: Part) -> Circuit {
        let mut circuit = Circuit::analog_circuit();
        let mut source = node(part, A);
        source.rotation = 3;
        circuit.nodes = vec![
            source,
            node(Part::Resistor, A),
            node(load, B),
            node(Part::Ground, C),
            node(Part::Ground, Point(0, 80)),
        ];
        circuit
    }

    fn solve(circuit: &Circuit) -> Solver {
        Solver::new(circuit, circuit.analog.unwrap())
    }

    fn approx(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} vs {expected}"
        );
    }

    #[rstest]
    #[case::negative_zero(-0.0, "V", "0.00 V")]
    #[case::microamps(0.00035, "A", "350.00 µA")]
    #[case::negative_microvolts(-0.00035, "V", "-350.00 µV")]
    #[case::below_rounding_threshold(999.994, "Ω", "999.99 Ω")]
    #[case::rounds_into_kilo(999.995, "Ω", "1.00 kΩ")]
    #[case::rounds_into_micro(999.999e-9, "s", "1.00 µs")]
    #[case::kilohertz(199_000.0, "Hz", "199.00 kHz")]
    #[case::gigahertz(2e9, "Hz", "2.00 GHz")]
    #[case::rontoamps(2e-27, "A", "2.00 rA")]
    #[case::below_si_range(1e-33, "V", "1.00e-33 V")]
    #[case::unknown(f64::NAN, "A", "—")]
    fn quantities_use_two_decimals_and_normalized_si_prefixes(
        #[case] value: f64,
        #[case] unit: &str,
        #[case] expected: &str,
    ) {
        assert_eq!(format_quantity(value, unit), expected);
    }

    proptest! {
        #[test]
        fn exact_rc_matches_the_closed_form_and_conserves_current(
            source in -20.0..20.0_f64,
            initial in -20.0..20.0_f64,
            resistance in 100.0..5000.0_f64,
            capacitance_uf in 0.01..1.0_f64,
            steps in 1..=24,
        ) {
            let mut circuit = series(Part::DcVoltage, Part::Capacitor);
            circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
            circuit.nodes[0].analog.set_value(Part::DcVoltage, source);
            circuit.nodes[1].analog.set_value(Part::Resistor, resistance);
            circuit.nodes[2].analog.set_value(Part::Capacitor, capacitance_uf);
            circuit.nodes[2].analog.set_extra(Part::Capacitor, 0, initial);
            let mut solver = solve(&circuit);
            prop_assert!(solver.exact.is_some());
            for _ in 0..steps {
                prop_assert!(solver.advance(), "{:?}", solver.error);
                let sample = solver.sample_with_flow(true);
                let tau = resistance * capacitance_uf * 1e-6;
                let voltage = source + (initial - source) * (-sample.time / tau).exp();
                let current = (source - voltage) / resistance;
                prop_assert!((sample.voltage(B).unwrap() - voltage).abs() <= 1e-10);
                for (index, expected) in [-current, current, current].into_iter().enumerate() {
                    prop_assert!((sample.currents[index].unwrap() - expected).abs() <= 1e-12);
                }
            }
        }
    }

    #[test]
    fn capacitor_retains_small_current_at_large_initial_voltage() {
        let initial = 1000.0_f64;
        let voltage = initial.next_up();
        let capacitance = 1e9;
        let mut circuit = Circuit::analog_circuit();
        circuit.analog.as_mut().unwrap().integration = Integration::BackwardEuler;
        let mut source = node(Part::DcRail, A);
        source.analog.set_value(Part::DcRail, voltage);
        let mut capacitor = node(Part::Capacitor, A);
        capacitor.analog.set_value(Part::Capacitor, capacitance);
        capacitor.analog.set_extra(Part::Capacitor, 0, initial);
        circuit.nodes = vec![source, capacitor, node(Part::Ground, B)];
        let mut solver = solve(&circuit);
        assert!(solver.advance(), "{:?}", solver.sample().error);
        let expected = 1e-6 * capacitance / solver.settings.step() * (voltage - initial);
        approx(solver.sample().currents[1].unwrap(), expected, 1e-16);
        assert!(solver.advance(), "{:?}", solver.sample().error);
        approx(solver.sample().currents[1].unwrap(), 0.0, 1e-16);
    }

    #[test]
    fn solves_dc_divider_and_tracks_current_direction() {
        let mut circuit = series(Part::DcVoltage, Part::Resistor);
        let probe = Point(40, 20);
        circuit.nodes.push(node(Part::Probe, probe));
        circuit.wires = vec![Wire(Point(0, 20), B), Wire(Point(0, 20), probe)];
        let mut solver = solve(&circuit);
        assert!(solver.advance());
        let sample = solver.sample();
        approx(sample.voltage(B).unwrap(), 2.5, 1e-9);
        approx(sample.voltage(probe).unwrap(), 2.5, 1e-9);
        approx(sample.currents[0].unwrap(), -2.5e-3, 1e-12);
        approx(sample.currents[1].unwrap(), 2.5e-3, 1e-12);
        approx(sample.currents[2].unwrap(), 2.5e-3, 1e-12);
    }

    #[test]
    fn matches_rc_charge_and_rl_current_under_both_integrators() {
        for integration in [Integration::BackwardEuler, Integration::Trapezoidal] {
            for part in [Part::Capacitor, Part::Inductor] {
                let mut circuit = series(Part::DcVoltage, part);
                circuit.analog.as_mut().unwrap().integration = integration;
                if part == Part::Inductor {
                    circuit.nodes[2].analog.set_series_resistance(250.0);
                }
                let mut solver = solve(&circuit);
                for _ in 0..200 {
                    assert!(solver.advance());
                }
                let sample = solver.sample();
                if part == Part::Capacitor {
                    let expected = 5.0 * (1.0 - (-sample.time / 0.01).exp());
                    approx(sample.voltage(B).unwrap(), expected, 0.002);
                } else {
                    let expected = 5.0 / 1250.0 * (1.0 - (-sample.time * 1250.0).exp());
                    approx(sample.currents[2].unwrap(), expected, 1e-5);
                }
            }
        }
    }

    #[test]
    fn exact_rc_and_rl_preserve_storage_across_live_switches() {
        for part in [Part::Capacitor, Part::Inductor] {
            let capacitor = part == Part::Capacitor;
            let mut circuit = series(Part::DcVoltage, part);
            circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
            let initial = if capacitor { 1.25 } else { 0.001 };
            let value = if capacitor { 0.0008 } else { 0.00125 };
            circuit.nodes[2].analog.set_value(part, value);
            circuit.nodes[2].analog.set_extra(part, 0, initial);
            circuit.nodes[2].analog.set_series_resistance(250.0);
            let mut switch = node(Part::Switch, A);
            switch.analog.set_value(Part::Switch, 1000.0);
            circuit.nodes.push(switch);
            let mut solver = solve(&circuit);
            let dt = solver.settings.step();
            let mut start = initial;
            let mut resistance = 1000.0;
            let mut steps = 0;
            for step in 0..16 {
                if step == 1 {
                    circuit.nodes[5].initial = 1;
                    let time = solver.time;
                    solver = solver.after_switch(&circuit);
                    assert_eq!(solver.time, time);
                    resistance = 500.0;
                    steps = 0;
                }
                assert!(solver.exact.is_some());
                assert!(solver.advance(), "{:?}", solver.error);
                steps += 1;
                let total_r = resistance + 250.0;
                let (steady, tau) = if capacitor {
                    (5.0, total_r * value * 1e-6)
                } else {
                    (5.0 / total_r, value / total_r)
                };
                let departure = (start - steady) * (-(steps as f64) * dt / tau).exp();
                let state = steady + departure;
                let current = if capacitor {
                    -departure / total_r
                } else {
                    state
                };
                let voltage = 5.0 - resistance * current;
                let sample = solver.sample_with_flow(true);
                approx(sample.voltage(B).unwrap(), voltage, 2e-14);
                approx(sample.currents[2].unwrap(), current, 5e-17);
                approx(sample.pin_currents[2][0], current, 5e-17);
                approx(sample.currents[0].unwrap(), -current, 5e-17);
                if step == 0 {
                    start = state;
                }
            }
        }
    }

    #[test]
    fn exact_rc_rl_tracks_sub_ulp_steps_and_undamped_ramps() {
        let mut circuit = series(Part::DcVoltage, Part::Capacitor);
        circuit.analog = Some(Settings {
            step_ns: 100,
            integration: Integration::ExactRcRl,
        });
        circuit.nodes[0].analog.set_value(Part::DcVoltage, 10_000.0);
        circuit.nodes[1].analog.set_value(Part::Resistor, 1e6);
        circuit.nodes[2].analog.set_value(Part::Capacitor, 1e6);
        circuit.nodes[2]
            .analog
            .set_extra(Part::Capacitor, 0, 9999.0);
        let mut solver = solve(&circuit);
        assert!(solver.exact.is_some());
        for _ in 0..2048 {
            assert!(solver.advance());
        }
        let expected = 9999.0 - (-2048.0 * solver.settings.step() / 1e6).exp_m1();
        assert!(expected > 9999.0);
        approx(solver.sample().voltage(B).unwrap(), expected, 2e-12);

        let mut current = node(Part::Current, B);
        current.analog.set_value(Part::Current, -10.0);
        circuit.nodes[2].analog.set_value(Part::Capacitor, 10.0);
        circuit.nodes[2].analog.set_extra(Part::Capacitor, 0, 0.0);
        circuit.nodes.drain(..2);
        circuit.nodes.push(current);
        let mut solver = solve(&circuit);
        assert!(solver.exact.is_some());
        for _ in 0..200 {
            assert!(solver.advance());
        }
        approx(solver.sample().voltage(B).unwrap(), 0.02, 1e-15);
        approx(solver.sample().currents[0].unwrap(), 0.01, 1e-15);

        let mut inductor = node(Part::Inductor, A);
        inductor.analog.set_value(Part::Inductor, 0.001);
        inductor.analog.set_extra(Part::Inductor, 0, -1.0);
        inductor.analog.set_series_resistance(0.0);
        circuit.analog.as_mut().unwrap().step_ns = 5000;
        circuit.nodes = vec![node(Part::DcRail, A), inductor, node(Part::Ground, B)];
        let mut solver = solve(&circuit);
        assert!(solver.exact.is_some());
        for _ in 0..200 {
            assert!(solver.advance());
        }
        approx(solver.sample().currents[1].unwrap(), 4.0, 1e-14);
    }

    #[test]
    fn exact_rc_rl_uses_trapezoidal_for_unsupported_or_singular_ports() {
        let mut circuit = series(Part::DcRail, Part::Capacitor);
        circuit.nodes[1] = node(Part::Varactor, A);
        circuit.nodes.push(node(Part::Diode, B));
        let mut trapezoidal = solve(&circuit);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut fallback = solve(&circuit);
        assert!(fallback.exact.is_none() && !matches!(fallback.nonlinear_reduction, Diode(_)));
        for _ in 0..64 {
            assert!(trapezoidal.advance() && fallback.advance());
            assert_eq!(trapezoidal.solution, fallback.solution);
        }

        // An ideal square-wave edge can impose a discontinuous capacitor voltage.
        circuit.nodes = vec![
            node(Part::SquareRail, A),
            node(Part::Capacitor, A),
            node(Part::Ground, B),
        ];
        let mut fallback = solve(&circuit);
        assert!(fallback.exact.is_none());
        assert!(fallback.advance());
        assert_eq!(fallback.sample().voltage(A), Some(5.0));
    }

    #[test]
    fn exact_rc_rl_integrates_multiple_sine_sources_across_a_switch() {
        use std::f64::consts::TAU;

        let sources = [(4_000.0, 2.0, 30.0, 1.0), (11_000.0, 3.0, 120.0, -0.5)];
        for part in [Part::Capacitor, Part::Inductor] {
            let capacitor = part == Part::Capacitor;
            let mut circuit = series(Part::AcVoltage, part);
            circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
            let mid = Point(-80, 80);
            circuit.nodes[0].rotation = 0;
            circuit.nodes[0]
                .analog
                .set_geometry(Part::AcVoltage, &[A, mid]);
            let mut second = node(Part::AcVoltage, A);
            second.analog.set_geometry(Part::AcVoltage, &[mid, C]);
            circuit.nodes.push(second);
            for (index, (frequency, amplitude, phase, bias)) in [0, 5].into_iter().zip(sources) {
                let source = &mut circuit.nodes[index].analog;
                source.set_frequency(frequency);
                source.set_value(Part::AcVoltage, amplitude);
                source.set_extra(Part::AcVoltage, 0, bias);
                source.set_extra(Part::AcVoltage, 1, phase);
            }
            let initial = if capacitor { 0.5 } else { 0.0005 };
            let value = 0.01;
            circuit.nodes[2].analog.set_value(part, value);
            circuit.nodes[2].analog.set_extra(part, 0, initial);
            circuit.nodes[2].analog.set_series_resistance(0.0);
            let mut switch = node(Part::Switch, A);
            switch.analog.set_value(Part::Switch, 1000.0);
            circuit.nodes.push(switch);

            let mut solver = solve(&circuit);
            let mut resistance = 1000.0;
            let mut initial = initial;
            let mut start_time = 0.0;
            let mut previous = initial;
            for step in 0..200 {
                if step == 47 {
                    circuit.nodes[6].initial = 1;
                    start_time = solver.time;
                    initial = previous;
                    resistance = 500.0;
                    solver = solver.after_switch(&circuit);
                }
                assert!(solver.advance());
                assert!(solver.exact.is_some());
                let time = solver.time;
                let (tau, scale) = if capacitor {
                    (resistance * value * 1e-6, 1.0)
                } else {
                    (value / resistance, resistance.recip())
                };
                let particular = |time: f64| {
                    sources
                        .iter()
                        .map(|&(frequency, amplitude, phase, bias)| {
                            let omega = TAU * frequency;
                            let lag = (omega * tau).atan();
                            let magnitude = amplitude / 1.0_f64.hypot(omega * tau);
                            bias + magnitude * (omega * time + TAU * phase / 360.0 - lag).sin()
                        })
                        .sum::<f64>()
                        * scale
                };
                let expected = particular(time)
                    + (initial - particular(start_time)) * (-(time - start_time) / tau).exp();
                let source = sources
                    .iter()
                    .map(|&(f, a, p, b)| b + a * (TAU * (f * time + p / 360.0)).sin())
                    .sum::<f64>();
                let sample = solver.sample();
                let actual = if capacitor {
                    sample.voltage(B).unwrap()
                } else {
                    sample.currents[2].unwrap()
                };
                approx(actual, expected, 3e-13 * scale);
                approx(sample.voltage(A).unwrap(), source, 3e-13);
                let current = if capacitor {
                    (source - expected) / resistance
                } else {
                    expected
                };
                approx(sample.currents[2].unwrap(), current, 5e-16);
                previous = expected;
            }
        }
    }

    #[test]
    fn exact_rl_resolves_small_sinusoidal_increments_with_no_resistance() {
        let mut circuit = Circuit::analog_circuit();
        circuit.analog = Some(Settings {
            step_ns: 100,
            integration: Integration::ExactRcRl,
        });
        let mut source = node(Part::AcRail, A);
        let frequency = 0.1;
        source.analog.set_frequency(frequency);
        let mut inductor = node(Part::Inductor, A);
        inductor.analog.set_series_resistance(0.0);
        circuit.nodes = vec![source, inductor, node(Part::Ground, B)];
        let mut solver = solve(&circuit);
        let omega = std::f64::consts::TAU * frequency;
        for _ in 0..32 {
            assert!(solver.advance());
            assert!(solver.exact.is_some());
            let expected = 10.0 / omega * (omega * solver.time * 0.5).sin().powi(2);
            approx(
                solver.sample().currents[1].unwrap(),
                expected,
                16.0 * f64::EPSILON * expected,
            );
        }
    }

    #[test]
    fn exact_rc_accepts_linear_voltage_controlled_sources() {
        let output = Point(240, 0);
        let ground = Point(320, 0);
        for kind in [Part::Vcvs, Part::Vccs] {
            let mut circuit = Circuit::analog_circuit();
            circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
            let mut device = node(kind, A);
            let mut resistor = node(Part::Resistor, C);
            resistor.analog.set_value(Part::Resistor, 100.0);
            let mut capacitor = node(Part::Capacitor, output);
            capacitor.analog.set_value(Part::Capacitor, 0.01);
            if kind == Part::Vcvs {
                device.analog.set_geometry(kind, &[A, B, C, ground]);
                device.analog.set_value(kind, 2.0);
            } else {
                device.analog.set_geometry(kind, &[A, B, output, ground]);
                device.analog.set_value(kind, -0.02);
                resistor
                    .analog
                    .set_geometry(Part::Resistor, &[Point(80, 0), Point(160, 0)]);
            }
            circuit.nodes = vec![
                node(Part::DcRail, A),
                device,
                resistor,
                capacitor,
                node(Part::Ground, B),
                node(Part::Ground, ground),
            ];
            let mut solver = solve(&circuit);
            for _ in 0..10 {
                assert!(solver.advance());
                assert!(solver.exact.is_some());
                let decay = (-solver.time / 1e-6).exp();
                approx(
                    solver.sample().voltage(output).unwrap(),
                    10.0 * (1.0 - decay),
                    2e-14,
                );
                approx(solver.sample().currents[3].unwrap(), 0.1 * decay, 2e-16);
            }
        }
    }

    #[test]
    fn exact_rl_integrates_periodic_ramps_and_pulses_over_many_edges() {
        let frequency = 1e6;
        let phase = 0.2;
        for kind in [
            Part::SquareVoltage,
            Part::SquareRail,
            Part::PulseVoltage,
            Part::Clock,
            Part::TriangleVoltage,
            Part::SawVoltage,
        ] {
            for step_ns in [1750, 10_000_000] {
                let mut circuit = Circuit::analog_circuit();
                circuit.analog = Some(Settings {
                    step_ns,
                    integration: Integration::ExactRcRl,
                });
                let mut source = node(kind, A);
                if kind.terminals() == 2 {
                    source.analog.set_geometry(kind, &[A, B]);
                }
                source.analog.set_value(kind, 5.0);
                source.analog.set_frequency(frequency);
                source.analog.set_extra(kind, 0, 0.0);
                source.analog.set_extra(kind, 1, phase * 360.0);
                source.analog.set_extra(kind, 2, 30.0);
                source.analog.set_extra(kind, 3, 0.1);
                let mut inductor = node(Part::Inductor, A);
                inductor.analog.set_series_resistance(0.0);
                circuit.nodes = vec![source, inductor, node(Part::Ground, B)];
                let primitive = |cycles: f64| {
                    let p = cycles.fract();
                    match kind {
                        Part::SawVoltage => p * (p - 1.0),
                        Part::TriangleVoltage => p.min(1.0 - p) * (2.0 * p - 1.0),
                        _ => {
                            let high = if p <= 0.05 {
                                0.5 * p + 5.0 * p * p
                            } else if p <= 0.25 {
                                p - 0.0125
                            } else if p <= 0.35 {
                                let x = p - 0.25;
                                0.2375 + x - 5.0 * x * x
                            } else {
                                0.2875 + 5.0 * (p - 0.95).max(0.0).powi(2)
                            };
                            let integral = 0.3 * cycles.floor() + high;
                            if kind == Part::PulseVoltage {
                                integral
                            } else {
                                2.0 * integral - cycles
                            }
                        }
                    }
                };
                let mut solver = solve(&circuit);
                for _ in 0..12 {
                    assert!(solver.advance());
                    assert!(solver.exact.is_some(), "{kind:?}");
                    let expected = (primitive(phase + frequency * solver.time) - primitive(phase))
                        * 5.0
                        / frequency;
                    approx(solver.sample().currents[1].unwrap(), expected, 2e-15);
                }
            }
        }
    }

    #[test]
    fn exact_rc_matches_a_damped_sawtooth_ramp_before_and_after_wrap() {
        let mut circuit = series(Part::SawVoltage, Part::Capacitor);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        circuit.nodes[0].analog.set_frequency(80_000.0);
        circuit.nodes[2].analog.set_value(Part::Capacitor, 0.001);
        let tau = 1e-6;
        let period = 12.5e-6;
        let ramp = |initial: f64, elapsed: f64| {
            let slope = 10.0 / period;
            -5.0 + slope * (elapsed - tau) + (initial + 5.0 + slope * tau) * (-elapsed / tau).exp()
        };
        let mut solver = solve(&circuit);
        for step in 0..24 {
            if step == 6 {
                solver = solver.after_switch(&circuit);
            }
            assert!(solver.advance());
            assert!(solver.exact.is_some());
            let wraps = (solver.time / period).floor();
            let initial = ramp(0.0, period) * (-(-wraps * period / tau).exp_m1())
                / (-(-period / tau).exp_m1());
            let expected = ramp(initial, solver.time - wraps * period);
            approx(solver.sample().voltage(B).unwrap(), expected, 2e-13);
        }
    }

    #[test]
    fn exact_linear_network_preserves_lc_voltage_current_and_energy() {
        let mut circuit = Circuit::analog_circuit();
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut capacitor = node(Part::Capacitor, A);
        capacitor.analog.set_value(Part::Capacitor, 1.0);
        capacitor.analog.set_extra(Part::Capacitor, 0, 1.0);
        let mut inductor = node(Part::Inductor, A);
        inductor.analog.set_value(Part::Inductor, 1e-6);
        inductor.analog.set_series_resistance(0.0);
        circuit.nodes = vec![capacitor, inductor, node(Part::Ground, B)];
        let mut solver = solve(&circuit);
        for step in 0..1024 {
            if step == 37 {
                solver = solver.after_switch(&circuit);
            }
            assert!(solver.advance());
            assert!(solver.exact.is_some());
            let sample = solver.sample();
            let voltage = sample.voltage(A).unwrap();
            let current = sample.currents[1].unwrap();
            let (sine, cosine) = ((step + 1) as f64 * 5.0).sin_cos();
            approx(voltage, cosine, 2e-12);
            approx(current, sine, 2e-12);
            approx(voltage * voltage + current * current, 1.0, 2e-12);
            approx(sample.currents[0].unwrap(), -current, 2e-14);
        }
    }

    #[test]
    fn exact_linear_network_matches_critically_damped_and_sine_driven_rlc() {
        for sinusoidal in [false, true] {
            let mut circuit = Circuit::analog_circuit();
            circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
            let kind = if sinusoidal {
                Part::AcRail
            } else {
                Part::DcRail
            };
            let mut source = node(kind, A);
            let frequency = 1e6 / std::f64::consts::TAU;
            let phase = 0.37;
            source.analog.set_frequency(frequency);
            source
                .analog
                .set_extra(kind, 1, phase * 360.0 / std::f64::consts::TAU);
            let mut resistor = node(Part::Resistor, A);
            resistor
                .analog
                .set_value(Part::Resistor, if sinusoidal { 1.0 } else { 1.5 });
            let mut inductor = node(Part::Inductor, B);
            inductor.analog.set_value(Part::Inductor, 1e-6);
            inductor
                .analog
                .set_series_resistance(if sinusoidal { 0.0 } else { 0.25 });
            let mut capacitor = node(Part::Capacitor, C);
            capacitor.analog.set_value(Part::Capacitor, 1.0);
            capacitor
                .analog
                .set_series_resistance(if sinusoidal { 0.0 } else { 0.25 });
            if sinusoidal {
                inductor
                    .analog
                    .set_extra(Part::Inductor, 0, 5.0 * phase.sin());
                capacitor
                    .analog
                    .set_extra(Part::Capacitor, 0, -5.0 * phase.cos());
            }
            circuit.nodes = vec![
                source,
                resistor,
                inductor,
                capacitor,
                node(Part::Ground, Point(240, 0)),
            ];
            let mut solver = solve(&circuit);
            for step in 0..128 {
                if step == 11 {
                    solver = solver.after_switch(&circuit);
                }
                assert!(solver.advance());
                assert!(solver.exact.is_some());
                let elapsed = solver.time * 1e6;
                let (voltage, current) = if sinusoidal {
                    let (sine, cosine) = (elapsed + phase).sin_cos();
                    (-5.0 * cosine, 5.0 * sine)
                } else {
                    let decay = (-elapsed).exp();
                    (5.0 * (1.0 - (1.0 + elapsed) * decay), 5.0 * elapsed * decay)
                };
                let sample = solver.sample();
                let reported_voltage = voltage + if sinusoidal { 0.0 } else { 0.25 * current };
                approx(sample.voltage(C).unwrap(), reported_voltage, 5e-12);
                approx(sample.currents[2].unwrap(), current, 5e-12);
                approx(sample.currents[3].unwrap(), current, 5e-12);
            }
        }
    }

    #[test]
    fn hybrid_parallel_capacitors_share_voltage_and_split_current() {
        let mut circuit = series(Part::DcVoltage, Part::Capacitor);
        circuit.nodes.truncate(2);
        let count = 20;
        for index in 0..count {
            let sign = if index % 2 == 0 { 1.0 } else { -1.0 };
            let mut capacitor = node(Part::Capacitor, A);
            let pins = if sign > 0.0 { [B, C] } else { [C, B] };
            capacitor.analog.set_geometry(Part::Capacitor, &pins);
            capacitor.analog.set_value(Part::Capacitor, 0.0002);
            capacitor.analog.set_extra(Part::Capacitor, 0, sign * 0.3);
            circuit.nodes.push(capacitor);
        }
        circuit
            .nodes
            .extend([node(Part::Ground, C), node(Part::Ground, Point(0, 80))]);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut solver = solve(&circuit);
        assert!(solver.exact.is_some());
        for _ in 0..24 {
            assert!(solver.advance());
            let sample = solver.sample();
            let voltage = 5.0 - 4.7 * (-sample.time / 4e-6).exp();
            approx(sample.voltage(B).unwrap(), voltage, 5e-14);
            let share = (5.0 - voltage) / (1000.0 * f64::from(count));
            for index in 0..count as usize {
                let sign = if index % 2 == 0 { 1.0 } else { -1.0 };
                approx(sample.currents[index + 2].unwrap(), sign * share, 1e-16);
            }
        }
        assert!(solver.factor.is_none());
    }

    #[test]
    fn hybrid_parallel_capacitors_take_a_numerical_step_for_incompatible_charge() {
        let mut circuit = series(Part::DcVoltage, Part::Capacitor);
        let mut charged = node(Part::Capacitor, B);
        charged.analog.set_extra(Part::Capacitor, 0, 2.0);
        circuit.nodes.push(charged);
        let mut numerical = solve(&circuit);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut hybrid = solve(&circuit);
        assert!(hybrid.exact.is_some());
        assert!(hybrid.advance() && numerical.advance());
        let first = hybrid.sample().voltage(B).unwrap();
        approx(first, numerical.sample().voltage(B).unwrap(), 1e-14);
        assert!(hybrid.factor.is_some());
        assert!(hybrid.advance());
        let expected = 5.0 + (first - 5.0) * (-hybrid.settings.step() / 0.02).exp();
        approx(hybrid.sample().voltage(B).unwrap(), expected, 1e-14);
    }

    #[test]
    fn hybrid_capacitors_directly_across_an_ideal_source_report_analytic_current() {
        let mut circuit = Circuit::analog_circuit();
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut source = node(Part::AcRail, A);
        source.analog.set_frequency(40_000.0);
        let mut reversed = node(Part::Capacitor, A);
        reversed.analog.set_geometry(Part::Capacitor, &[B, A]);
        circuit.nodes = vec![
            source,
            node(Part::Capacitor, A),
            reversed,
            node(Part::Ground, B),
        ];
        let mut solver = solve(&circuit);
        for step in 0..18 {
            if step == 9 {
                solver = solver.after_switch(&circuit);
            }
            assert!(solver.advance());
            assert!(solver.exact.is_some() && solver.factor.is_none());
            let sample = solver.sample();
            let omega = std::f64::consts::TAU * 40_000.0;
            let (sine, cosine) = (omega * sample.time).sin_cos();
            let current = 5e-5 * omega * cosine;
            approx(sample.voltage(A).unwrap(), 5.0 * sine, 5e-14);
            approx(sample.currents[1].unwrap(), current, 1e-13);
            approx(sample.currents[2].unwrap(), -current, 1e-13);
            approx(sample.currents[0].unwrap(), -2.0 * current, 2e-13);
        }
    }

    #[test]
    fn hybrid_direct_dc_capacitor_preserves_the_numerical_startup_impulse() {
        let mut circuit = Circuit::analog_circuit();
        circuit.nodes = vec![
            node(Part::DcRail, A),
            node(Part::Capacitor, A),
            node(Part::Ground, B),
        ];
        let mut numerical = solve(&circuit);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut hybrid = solve(&circuit);
        assert!(hybrid.exact.is_some());
        assert!(hybrid.advance() && numerical.advance());
        assert_eq!(hybrid.sample().currents, numerical.sample().currents);
        assert!(hybrid.sample().currents[1].unwrap() > 0.0);
        assert!(hybrid.advance());
        assert_eq!(hybrid.sample().currents[1], Some(0.0));
        assert_eq!(hybrid.sample().currents[0], Some(0.0));
        assert_eq!(hybrid.sample().voltage(A), Some(5.0));
    }

    #[test]
    fn exact_linear_network_integrates_off_grid_pulse_edges_in_coupled_rlc() {
        let mut circuit = Circuit::analog_circuit();
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let frequency = 86_000.0;
        let period = 1.0 / frequency;
        let rise = 0.8e-6;
        let duty = 0.3;
        let mut pulse = node(Part::PulseVoltage, A);
        pulse
            .analog
            .set_geometry(Part::PulseVoltage, &[A, Point(240, 0)]);
        pulse.analog.set_frequency(frequency);
        pulse.analog.set_extra(Part::PulseVoltage, 2, duty * 100.0);
        pulse.analog.set_extra(Part::PulseVoltage, 3, rise * 1e6);
        let mut resistor = node(Part::Resistor, A);
        resistor.analog.set_value(Part::Resistor, 2.0);
        let mut inductor = node(Part::Inductor, B);
        inductor.analog.set_value(Part::Inductor, 1e-6);
        inductor.analog.set_series_resistance(0.0);
        let mut capacitor = node(Part::Capacitor, C);
        capacitor.analog.set_value(Part::Capacitor, 1.0);
        circuit.nodes = vec![
            pulse,
            resistor,
            inductor,
            capacitor,
            node(Part::Ground, Point(240, 0)),
        ];
        let mut solver = solve(&circuit);

        for step in 0..64 {
            if step == 17 {
                solver = solver.after_switch(&circuit);
            }
            assert!(solver.advance());
            assert!(solver.exact.is_some());
            let sample = solver.sample();
            let response = |edge: f64| {
                let time = (sample.time - edge).max(0.0);
                let z = time * 1e6;
                let decay = (-z).exp();
                [
                    1.0 - (1.0 + z) * decay,
                    z * decay,
                    time - 2e-6 + (time + 2e-6) * decay,
                ]
            };
            // Superposition of the initial half-height step and the slope
            // changes of a trapezoidal pulse. The ramp response is the
            // integral of the critically damped step response.
            let [voltage_step, current_step, ramp] = response(0.0);
            let slope = 5.0 / rise;
            let mut voltage = 2.5 * voltage_step + slope * ramp;
            let mut current = 2.5 * current_step + slope * 1e-6 * voltage_step;
            for index in 0..=(sample.time / period).floor() as usize {
                let origin = index as f64 * period;
                for (offset, sign) in [
                    (0.5 * rise, -1.0),
                    (duty * period - 0.5 * rise, -1.0),
                    (duty * period + 0.5 * rise, 1.0),
                    (period - 0.5 * rise, 1.0),
                ] {
                    let [step, _, ramp] = response(origin + offset);
                    voltage += sign * slope * ramp;
                    current += sign * slope * 1e-6 * step;
                }
            }
            approx(sample.voltage(C).unwrap(), voltage, 1e-10);
            approx(sample.currents[2].unwrap(), current, 1e-11);
        }
    }

    #[test]
    fn exact_coupled_rlc_superposes_sine_and_triangle_sources() {
        let mut circuit = Circuit::analog_circuit();
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let ground = Point(240, 0);
        let between = Point(0, 80);
        let mut sine = node(Part::AcVoltage, A);
        sine.analog.set_geometry(Part::AcVoltage, &[A, between]);
        sine.analog.set_frequency(31_000.0);
        let mut triangle = node(Part::TriangleVoltage, A);
        triangle
            .analog
            .set_geometry(Part::TriangleVoltage, &[between, ground]);
        triangle.analog.set_frequency(86_000.0);
        let mut resistor = node(Part::Resistor, A);
        resistor.analog.set_value(Part::Resistor, 2.0);
        let mut inductor = node(Part::Inductor, B);
        inductor.analog.set_value(Part::Inductor, 1e-6);
        inductor.analog.set_series_resistance(0.0);
        let mut capacitor = node(Part::Capacitor, C);
        capacitor.analog.set_value(Part::Capacitor, 1.0);
        circuit.nodes = vec![
            sine,
            triangle,
            resistor,
            inductor,
            capacitor,
            node(Part::Ground, ground),
        ];
        let mut combined = solve(&circuit);
        let mut single = [Part::AcVoltage, Part::TriangleVoltage].map(|part| {
            let mut circuit = circuit.clone();
            let disabled = circuit
                .nodes
                .iter_mut()
                .find(|node| node.kind == Kind::Analog(part))
                .unwrap();
            disabled.analog.set_value(part, 0.0);
            solve(&circuit)
        });
        for _ in 0..64 {
            assert!(combined.advance() && combined.exact.is_some());
            let spectra = single.each_mut().map(|solver| {
                assert!(solver.advance() && solver.exact.is_some());
                solver.sample()
            });
            let sample = combined.sample();
            for point in [A, B, C, between] {
                let sum = spectra
                    .iter()
                    .map(|component| component.voltage(point).unwrap())
                    .sum();
                approx(sample.voltage(point).unwrap(), sum, 4e-14);
            }
            let sum = spectra
                .iter()
                .map(|component| component.currents[3].unwrap())
                .sum();
            approx(sample.currents[3].unwrap(), sum, 4e-14);
        }
    }

    #[test]
    fn exact_linear_network_preserves_a_three_capacitor_ladders_common_mode() {
        let mut circuit = Circuit::analog_circuit();
        circuit.analog = Some(Settings {
            step_ns: 100,
            integration: Integration::ExactRcRl,
        });
        for point in [A, B] {
            let mut resistor = node(Part::Resistor, point);
            resistor.analog.set_value(Part::Resistor, 1.0);
            circuit.nodes.push(resistor);
        }
        for (point, initial) in [(A, 2.25), (B, 0.5), (C, 0.25)] {
            let mut capacitor = node(Part::Capacitor, point);
            capacitor.rotation = 3;
            capacitor.analog.set_value(Part::Capacitor, 1.0);
            capacitor.analog.set_extra(Part::Capacitor, 0, initial);
            circuit.nodes.push(capacitor);
            circuit.nodes.push(node(Part::Ground, point + Point(0, 80)));
        }
        let mut solver = solve(&circuit);
        for _ in 0..128 {
            assert!(solver.advance());
            assert!(solver.exact.is_some());
            let slow = (-solver.time * 1e6).exp();
            let fast = (-solver.time * 3e6).exp();
            let sample = solver.sample();
            approx(sample.voltage(A).unwrap(), 1.0 + slow + 0.25 * fast, 1e-14);
            approx(sample.voltage(B).unwrap(), 1.0 - 0.50 * fast, 1e-14);
            approx(sample.voltage(C).unwrap(), 1.0 - slow + 0.25 * fast, 1e-14);
        }
    }

    #[test]
    fn exact_linear_modes_check_polarized_capacitor_reverse_voltage() {
        for coupled in [false, true] {
            let mut circuit = Circuit::analog_circuit();
            circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
            let mut capacitor = node(Part::PolarCapacitor, A);
            capacitor.analog.set_value(Part::PolarCapacitor, 1.0);
            capacitor.analog.set_extra(Part::PolarCapacitor, 0, -2.0);
            capacitor.analog.set_extra(Part::PolarCapacitor, 1, 0.1);
            circuit.nodes = vec![capacitor, node(Part::Ground, B)];
            if coupled {
                let mut inductor = node(Part::Inductor, A);
                inductor.analog.set_value(Part::Inductor, 1e-6);
                inductor.analog.set_series_resistance(0.0);
                circuit.nodes.push(inductor);
            }
            let mut solver = solve(&circuit);
            assert!(solver.exact.is_some());
            assert!(!solver.advance());
            assert_eq!(solver.sample().error, Some(CAPACITOR_REVERSE_VOLTAGE));
        }
    }

    #[test]
    fn solves_current_source_and_nonlinear_diode() {
        let mut circuit = series(Part::DcVoltage, Part::Diode);
        let mut solver = solve(&circuit);
        assert!(solver.advance(), "{:?}", solver.sample().error);
        let sample = solver.sample();
        let voltage = sample.voltage(B).unwrap();
        assert!((0.50..0.55).contains(&voltage), "{voltage}");
        approx(sample.currents[2].unwrap(), (5.0 - voltage) / 1000.0, 1e-9);

        circuit.nodes[0] = node(Part::Current, B);
        circuit.nodes.remove(1);
        circuit.nodes[1] = node(Part::Resistor, B);
        let mut solver = solve(&circuit);
        assert!(solver.advance());
        approx(solver.sample().voltage(B).unwrap(), -10.0, 1e-9);
    }

    #[test]
    fn reduced_newton_preserves_nonlinear_waveforms_and_switch_history() {
        let mut circuit = Circuit::analog_circuit();
        let point = |stage| Point(stage * 80, 0);
        let mut drive = node(Part::AcRail, A);
        drive.analog.set_frequency(800.0);
        circuit.nodes.push(drive);
        for stage in 0..16 {
            let mut resistor = node(Part::Resistor, point(stage));
            resistor.analog.set_value(Part::Resistor, 100.0);
            let mut capacitor = node(Part::Capacitor, point(stage + 1));
            capacitor.rotation = 3;
            capacitor.analog.set_value(Part::Capacitor, 0.01);
            circuit.nodes.extend([
                resistor,
                capacitor,
                node(Part::Ground, point(stage + 1) + Point(0, 80)),
            ]);
        }
        let gate = Point(80, -80);
        let control = Point(0, -80);
        let ground = Point(160, 80);
        let mut oscillator = node(Part::SquareRail, control);
        oscillator.analog.set_frequency(4_000.0);
        oscillator.analog.set_value(Part::SquareRail, 2.5);
        oscillator.analog.set_extra(Part::SquareRail, 0, 2.5);
        let mut buffer = node(Part::DelayBuffer, A);
        buffer
            .analog
            .set_geometry(Part::DelayBuffer, &[control, gate]);
        buffer.analog.set_value(Part::DelayBuffer, 20.0);
        let mut mosfet = node(Part::Nmos, A);
        mosfet.analog.set_geometry(Part::Nmos, &[gate, C, ground]);
        let mut zener = node(Part::Zener, B);
        zener.rotation = 3;
        zener.analog.set_value(Part::Zener, 2.0);
        let mut switch = node(Part::Switch, A);
        switch.analog.set_value(Part::Switch, 100.0);
        circuit
            .nodes
            .extend([oscillator, buffer, mosfet, zener, switch]);
        let mut full = solve(&circuit);
        let hybrid_settings = Settings {
            integration: Integration::ExactRcRl,
            ..circuit.analog.unwrap()
        };
        let mut reduced = Solver::new(&circuit, hybrid_settings);
        assert!(matches!(reduced.nonlinear_reduction, Newton(_)));
        let mut gates = (false, false);
        let mut accepted = 0;
        for step in 0..192 {
            if step == 63 {
                circuit.nodes.last_mut().unwrap().initial = 1;
                accepted += reduced.reduced_newton_steps;
                full = full.after_switch(&circuit);
                reduced = reduced.after_switch(&circuit);
            }
            assert!(
                full.advance() && reduced.advance(),
                "{step}: {:?} {:?}",
                full.error,
                reduced.error
            );
            let reference = full.sample();
            let sample = reduced.sample();
            assert_eq!(sample.time, reference.time);
            for point in [A, B, C, gate, point(15)] {
                approx(
                    sample.voltage(point).unwrap(),
                    reference.voltage(point).unwrap(),
                    1e-8,
                );
            }
            for (current, expected) in sample.currents.iter().zip(reference.currents) {
                if let (Some(current), Some(expected)) = (current, expected) {
                    approx(*current, expected, 1e-9);
                } else {
                    assert_eq!(*current, expected);
                }
            }
            let high = sample.voltage(gate).unwrap() > 2.5;
            gates.0 |= high;
            gates.1 |= !high;
        }
        assert!(gates.0 && gates.1);
        assert!(accepted + reduced.reduced_newton_steps > 180);
    }

    #[test]
    fn reduced_newton_keeps_amplifier_feedback_through_saturation() {
        let mut circuit = Circuit::analog_circuit();
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut source = node(Part::SquareRail, A);
        source.analog.set_value(Part::SquareRail, 7.5);
        source.analog.set_frequency(20_000.0);
        source.analog.set_extra(Part::SquareRail, 0, 12.5);
        let mut amplifier = node(Part::OpAmp, A);
        amplifier.analog.set_geometry(Part::OpAmp, &[C, A, C]);
        circuit.nodes.extend([source, amplifier]);
        for stage in 0..12 {
            let at = C + Point(stage * 80, 0);
            let load = at + Point(80, 0);
            let mut capacitor = node(Part::Capacitor, load);
            capacitor.rotation = 3;
            circuit.nodes.extend([
                node(Part::Resistor, at),
                capacitor,
                node(Part::Ground, load + Point(0, 80)),
            ]);
        }
        let mut solver = solve(&circuit);
        assert!(matches!(solver.nonlinear_reduction, Newton(_)));
        let saturated = (15.0 + 1e-4 * (20.0 - 15.0 / 100000.0)) / (1.0 + 1e-4);
        for index in 0..80 {
            let input = solver.branches[0]
                .as_ref()
                .unwrap()
                .source_voltage(solver.time);
            assert!(solver.advance(), "{index}: {:?}", solver.error);
            let expected = if input > 15.0 {
                saturated
            } else {
                5.0 * 100000.0 / 100001.0
            };
            approx(solver.sample().voltage(C).unwrap(), expected, 1e-10);
        }
        assert_eq!(solver.reduced_newton_steps, 80);
        let Newton(plan) = &solver.nonlinear_reduction else {
            panic!("expected reduced Newton plan");
        };
        assert!(plan.port_factor_reuses >= 60);
    }

    #[test]
    fn reduced_newton_repairs_a_perturbed_solution_with_the_cached_factor() {
        let solver = solve(&series(Part::DcRail, Part::Diode));
        let port = solver
            .branches
            .iter()
            .flatten()
            .find(|branch| branch.kind == Part::Diode)
            .unwrap()
            .terminals
            .into_iter()
            .flatten()
            .next()
            .unwrap();
        let mut matrix = Matrix::zero(16);
        for row in 0..16 {
            matrix.add(Some(row), Some(row), 2.0);
        }
        // Couple a retained nonlinear port to one eliminated unknown.
        matrix.add(Some(port), Some(15), 1.0);
        matrix.add(Some(15), Some(port), 1.0);
        let mut plan =
            newton_reduction::Reduction::new(&matrix, &solver.branches, Factorization::Current)
                .unwrap();
        let mut rhs = [2.0; 16];
        rhs[port] = 3.0;
        rhs[15] = 3.0;
        assert!(plan.prepare(&rhs));
        let mut stamped = Matrix::zero(plan.port_count());
        assert!(plan.stamp(&mut stamped).is_complete());
        let mut solution = [0.0; 16];
        assert!(plan.solve(&stamped, &rhs, &mut solution));
        for value in &mut solution {
            *value += 0.25;
        }
        let mut residual = [0.0; 16];
        assert_eq!(plan.certify(&rhs, &mut solution, &mut residual), Some(true));
        assert_eq!(solution, [1.0; 16]);
        assert_eq!(
            plan.certify(&rhs, &mut solution, &mut residual),
            Some(false)
        );
    }

    #[test]
    fn diode_reduction_matches_transient_voltages_and_currents_across_switch_events() {
        for load in [Part::Diode, Part::Led] {
            for integration in [Integration::Trapezoidal, Integration::BackwardEuler] {
                let mut circuit = series(Part::SquareVoltage, load);
                circuit.analog.as_mut().unwrap().integration = integration;
                circuit.nodes[0].analog.set_frequency(5_000.0);
                let feed = Point(-80, 0);
                circuit.nodes[0].rotation = 0;
                circuit.nodes[0]
                    .analog
                    .set_geometry(Part::SquareVoltage, &[feed, Point(0, 80)]);
                let mut switch = node(Part::Switch, feed);
                switch.initial = 1;
                circuit.nodes.push(switch);
                let mut capacitor = node(Part::Capacitor, B);
                capacitor.analog.set_value(Part::Capacitor, 0.02);
                capacitor.analog.set_extra(Part::Capacitor, 0, -0.3);
                circuit.nodes.push(capacitor);

                let mut reference = solve(&circuit);
                let mut reduced =
                    Solver::experimental_diode_reduction(&circuit, circuit.analog.unwrap());
                assert!(matches!(reduced.nonlinear_reduction, Diode(_)));
                let mut forward = false;
                let mut reverse = false;
                for step in 0..240 {
                    if step == 73 || step == 116 {
                        circuit.nodes[5].initial ^= 1;
                        reference = reference.after_switch(&circuit);
                        reduced = reduced.after_switch(&circuit);
                        assert!(matches!(reduced.nonlinear_reduction, Diode(_)));
                    }
                    assert!(reference.advance(), "{:?}", reference.error);
                    assert!(reduced.advance(), "{:?}", reduced.error);
                    let expected = reference.sample_with_flow(false);
                    let actual = reduced.sample_with_flow(false);
                    assert_eq!(actual.time, expected.time);
                    for point in [feed, A, B, C] {
                        approx(
                            actual.voltage(point).unwrap(),
                            expected.voltage(point).unwrap(),
                            1e-8,
                        );
                    }
                    for (actual, expected) in actual.currents.iter().zip(expected.currents) {
                        match (*actual, expected) {
                            (Some(actual), Some(expected)) => approx(actual, expected, 1e-10),
                            (actual, expected) => assert_eq!(actual, expected),
                        }
                    }
                    let diode_current = actual.currents[2].unwrap();
                    forward |= diode_current > 0.0;
                    reverse |= diode_current < 0.0;
                    approx(
                        actual.currents[1].unwrap(),
                        diode_current + actual.currents[6].unwrap(),
                        1e-11,
                    );
                }
                assert!(forward && reverse);
            }
        }
    }

    #[test]
    fn diode_reduction_defers_to_newton_for_singular_open_port_or_multiple_junctions() {
        let mut circuit = series(Part::DcVoltage, Part::Diode);
        circuit.nodes.push(node(Part::Led, B));
        let mut solver = Solver::experimental_diode_reduction(&circuit, circuit.analog.unwrap());
        assert!(!matches!(solver.nonlinear_reduction, Diode(_)));
        assert!(solver.advance());

        circuit.nodes.pop();
        circuit.nodes[1] = node(Part::Current, A);
        let mut solver = Solver::experimental_diode_reduction(&circuit, circuit.analog.unwrap());
        assert!(!matches!(solver.nonlinear_reduction, Diode(_)));
        assert!(solver.advance());
        approx(solver.sample().currents[2].unwrap(), 0.01, 1e-10);
    }

    #[test]
    fn switch_preserves_scope_history_and_records_static_changes_immediately() {
        for load in [Part::Resistor, Part::Capacitor] {
            let mut circuit = series(Part::DcVoltage, load);
            circuit.nodes[1] = node(Part::Switch, A);
            let mut solver = solve(&circuit);
            assert_eq!(solver.active(), load == Part::Capacitor);
            solver.add_trace(TraceChannel {
                target: TraceTarget::Voltage(B),
                label: "B".into(),
            });
            for _ in 0..8 {
                assert!(solver.advance());
            }
            let open = solver.sample();
            assert_eq!(open.voltage(B), Some(0.0));
            circuit.nodes[1].initial = 1;
            let mut closed = solver.after_switch(&circuit);
            assert!(closed.advance());
            let closed = closed.sample();
            assert!(closed.time > open.time);
            approx(closed.voltage(B).unwrap(), 5.0, 1e-9);
            assert_eq!(closed.switches[1], Some(1));

            if load == Part::Resistor {
                assert_eq!(closed.trace.len(), open.trace.len() + 1);
                assert!(
                    closed
                        .trace
                        .iter()
                        .take(open.trace.len())
                        .eq(open.trace.iter())
                );
                let reading = closed.trace.back().unwrap();
                assert_eq!(reading.time, closed.time);
                approx(reading.values[0].unwrap(), 5.0, 1e-9);
            } else {
                assert_eq!(closed.trace, open.trace);
            }
        }
    }

    #[test]
    fn scope_aligns_channels_without_backfilling_and_reuses_empty_slots() {
        let circuit = series(Part::DcVoltage, Part::Resistor);
        let mut solver = solve(&circuit);
        assert!(solver.advance());
        let channel = |target| TraceChannel {
            target,
            label: String::new(),
        };
        solver.add_trace(channel(TraceTarget::Voltage(B)));
        for _ in 0..8 {
            assert!(solver.advance());
        }
        solver.add_trace(channel(TraceTarget::Current(2)));
        solver.add_trace(channel(TraceTarget::Current(2)));
        let before = solver.sample();
        assert_eq!(before.trace_channels.iter().flatten().count(), 2);
        assert_eq!(
            before.trace.front().unwrap().values,
            [Some(2.5), None, None, None]
        );
        let last = before.trace.back().unwrap();
        approx(last.values[0].unwrap(), 2.5, 1e-9);
        approx(last.values[1].unwrap(), 0.0025, 1e-12);
        assert_eq!(last.time, before.time);

        solver.remove_trace(0);
        solver.add_trace(channel(TraceTarget::Voltage(A)));
        let after = solver.sample();
        assert_eq!(after.trace.front().unwrap().values[0], None);
        assert_eq!(after.trace.back().unwrap().values[0], Some(5.0));
        for _ in 0..(TRACE_SAMPLES * 5) {
            assert!(solver.advance());
        }
        let bounded = solver.sample();
        assert_eq!(bounded.trace.len(), TRACE_SAMPLES);
        assert!(bounded.trace[1].time > bounded.trace[0].time);
    }

    #[test]
    fn ground_aliases_share_one_trace_slot_when_added_or_restored() {
        let circuit = series(Part::DcVoltage, Part::Resistor);
        let mut solver = solve(&circuit);
        let channel = |point, label: &str| TraceChannel {
            target: TraceTarget::Voltage(point),
            label: label.into(),
        };
        let first = channel(C, "load ground");
        let alias = channel(Point(0, 80), "source ground");
        let signal = channel(B, "load voltage");

        solver.add_trace(first.clone());
        solver.add_trace(alias.clone());
        solver.add_trace(signal.clone());
        assert_eq!(
            solver.trace_channels(),
            &[Some(first.clone()), Some(signal.clone()), None, None]
        );

        solver.set_traces([Some(first.clone()), Some(alias), None, Some(signal.clone())]);
        assert_eq!(
            solver.trace_channels(),
            &[Some(first), None, None, Some(signal)]
        );
    }

    #[test]
    fn generator_waveforms_have_expected_phase_levels_and_ground_reference() {
        let cases = [
            (Part::DcRail, [5.0; 4]),
            (Part::VariableRail, [5.0; 4]),
            (Part::AcRail, [0.0, 5.0, 0.0, -5.0]),
            (Part::SquareVoltage, [5.0, 5.0, -5.0, -5.0]),
            (Part::SquareRail, [5.0, 5.0, -5.0, -5.0]),
            (Part::TriangleVoltage, [-5.0, 0.0, 5.0, 0.0]),
            (Part::SawVoltage, [-5.0, -2.5, 0.0, 2.5]),
            (Part::PulseVoltage, [5.0, 5.0, 0.0, 0.0]),
        ];
        for (kind, expected) in cases {
            let mut circuit = Circuit::analog_circuit();
            circuit.analog.as_mut().unwrap().step_ns = 2_500_000;
            let mut supply = node(kind, A);
            if kind.periodic() {
                supply.analog.set_frequency(100.0);
                supply.analog.set_extra(kind, 2, 40.0);
            }
            circuit.nodes = vec![supply, node(Part::Resistor, A), node(Part::Ground, B)];
            let mut solver = solve(&circuit);
            for voltage in expected {
                assert!(solver.advance(), "{kind:?} {:?}", solver.sample().error);
                let sample = solver.sample();
                approx(sample.voltage(A).unwrap(), voltage, 1e-9);
                approx(sample.currents[1].unwrap(), voltage / 1000.0, 1e-10);
            }
        }
        let mut circuit = Circuit::analog_circuit();
        circuit.analog.as_mut().unwrap().step_ns = 1_000_000;
        let mut sweep = node(Part::Sweep, A);
        for (i, value) in [10.0, 20.0, 0.01, 0.0, 1.0].into_iter().enumerate() {
            sweep.analog.set_extra(Part::Sweep, i, value);
        }
        circuit.nodes.push(sweep);
        let mut solver = solve(&circuit);
        for step in 0..24 {
            assert!(solver.advance());
            let integrated_frequency = (0..step)
                .map(|elapsed| {
                    let segment = elapsed % 20;
                    if segment < 10 {
                        10 + segment
                    } else {
                        30 - segment
                    }
                })
                .sum::<i32>();
            let expected =
                5.0 * (std::f64::consts::TAU * 0.001 * f64::from(integrated_frequency)).sin();
            approx(solver.sample().voltage(A).unwrap(), expected, 1e-10);
        }
    }

    #[test]
    fn sensors_meters_and_junctions_match_their_electrical_models() {
        for (kind, configured, ohms) in [
            (Part::Photoresistor, 100.0, 99_010.0),
            (Part::Photoresistor, 10_000.1, 9.0),
            (Part::Thermistor, 25.0, 10_000.0),
            (Part::Thermistor, 50.0, 3605.0),
            (Part::DifferentialProbe, 1000.0, 1000.0),
        ] {
            let mut circuit = series(Part::DcVoltage, kind);
            circuit.nodes[2].analog.set_value(kind, configured);
            let mut solver = solve(&circuit);
            assert!(solver.advance());
            let sample = solver.sample();
            approx(
                sample.voltage(B).unwrap(),
                5.0 * ohms / (1000.0 + ohms),
                1e-9,
            );
            approx(sample.currents[2].unwrap(), 5.0 / (1000.0 + ohms), 1e-10);
        }

        for kind in [Part::Ammeter, Part::Led, Part::Zener] {
            let mut circuit = series(Part::DcVoltage, kind);
            if kind == Part::Zener {
                circuit.nodes[0].analog.set_value(Part::DcVoltage, -10.6);
            }
            let mut solver = solve(&circuit);
            assert!(solver.advance(), "{kind:?}: {:?}", solver.sample().error);
            let sample = solver.sample();
            let v = sample.voltage(B).unwrap();
            let current = sample.currents[2].unwrap();
            match kind {
                Part::Ammeter => {
                    approx(v, 0.0, 1e-10);
                    approx(current, 5e-3, 1e-10);
                }
                Part::Led => {
                    let drop = v - current * 0.042;
                    let shockley = 93.2e-12 * (drop / (3.73 * 0.025865)).exp_m1();
                    approx(current, shockley, 1e-10);
                    approx(current, (5.0 - v) / 1000.0, 1e-10);
                }
                Part::Zener => {
                    approx(v, -5.6, 1e-5);
                    approx(current, -0.005, 1e-7);
                }
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn controlled_sources_obey_gain_polarity_and_output_limits() {
        for (kind, expected_voltage, expected_current) in [
            (Part::Vcvs, 6.0, -0.06),
            (Part::Vccs, -4.0, 0.04),
            (Part::OpAmp, 15.0002, -0.150002),
        ] {
            let mut circuit = Circuit::analog_circuit();
            let mut source = node(Part::DcRail, A);
            source.analog.set_value(Part::DcRail, 2.0);
            let mut device = node(kind, A);
            let pins = if kind == Part::OpAmp {
                vec![B, A, C]
            } else {
                vec![A, B, C, Point(240, 0)]
            };
            device.analog.set_geometry(kind, &pins);
            if kind == Part::Vcvs {
                device.analog.set_value(kind, 3.0);
            }
            let mut load = node(Part::Resistor, C);
            load.analog.set_value(Part::Resistor, 100.0);
            circuit.nodes = vec![
                source,
                device,
                load,
                node(Part::Ground, B),
                node(Part::Ground, Point(240, 0)),
            ];
            let mut solver = solve(&circuit);
            assert!(solver.advance());
            let sample = solver.sample();
            approx(sample.voltage(C).unwrap(), expected_voltage, 1e-6);
            approx(sample.currents[1].unwrap(), expected_current, 1e-7);
        }
    }

    #[test]
    fn voltage_follower_recovers_from_saturation_after_a_source_edge() {
        let mut circuit = Circuit::analog_circuit();
        let mut source = node(Part::SquareRail, A);
        source.analog.set_value(Part::SquareRail, 7.5);
        source.analog.set_frequency(20_000.0);
        source.analog.set_extra(Part::SquareRail, 0, 12.5);
        let mut amplifier = node(Part::OpAmp, A);
        amplifier.analog.set_geometry(Part::OpAmp, &[B, A, C]);
        circuit.nodes = vec![
            source,
            amplifier,
            node(Part::Resistor, C),
            node(Part::Ground, Point(240, 0)),
        ];
        circuit.wires = vec![Wire(B, C)];
        let mut solver = solve(&circuit);
        assert!(solver.advance(), "{:?}", solver.sample().error);
        let saturated = (15.0 + 1e-4 * (20.0 - 15.0 / 100000.0)) / (1.0 + 1e-4);
        approx(solver.sample().voltage(C).unwrap(), saturated, 1e-10);
        for _ in 0..8 {
            assert!(solver.advance(), "{:?}", solver.sample().error);
        }
        approx(
            solver.sample().voltage(C).unwrap(),
            5.0 * 100000.0 / 100001.0,
            1e-10,
        );
    }

    #[test]
    fn analog_switch_meets_its_threshold_and_momentary_switch_releases() {
        let mut circuit = series(Part::DcVoltage, Part::Resistor);
        let control = Point(80, 80);
        let mut switch = node(Part::AnalogSwitch, A);
        switch
            .analog
            .set_geometry(Part::AnalogSwitch, &[A, B, control]);
        circuit.nodes[1] = switch;
        let mut drive = node(Part::DcRail, control);
        for (control_voltage, on) in [(0.0, false), (2.4999, false), (2.5, true), (5.0, true)] {
            drive.analog.set_value(Part::DcRail, control_voltage);
            circuit.nodes.truncate(5);
            circuit.nodes.push(drive.clone());
            let mut solver = solve(&circuit);
            assert!(solver.advance());
            let sample = solver.sample();
            let expected = if on {
                5.0 / (1.0 + 20.0 * (1.0 / 1000.0 + 1e-10))
            } else {
                0.0
            };
            approx(sample.voltage(B).unwrap(), expected, 1e-9);
        }

        circuit.nodes[1] = node(Part::PushSwitch, A);
        for position in [0, 1, 0] {
            circuit.nodes[1].initial = position;
            let mut solver = solve(&circuit);
            assert!(solver.advance());
            approx(
                solver.sample().voltage(B).unwrap(),
                5.0 * position as f64,
                1e-9,
            );
        }
    }

    #[test]
    fn mosfet_channel_and_body_diode_follow_their_bias() {
        let cases = [
            (5.0, 1.0, false, 0.066),
            (5.0, 5.0, false, 0.18375),
            (0.0, 5.0, false, 5e-8),
            (
                0.0,
                -0.6,
                true,
                -6e-9 - 1.7143528192808883e-7 * (0.6 / (2.0 * THERMAL_VOLTAGE)).exp_m1(),
            ),
        ];
        for (gate, drain, body, expected) in cases {
            let mut circuit = Circuit::analog_circuit();
            let mut mos = node(Part::Nmos, A);
            mos.analog.set_geometry(Part::Nmos, &[A, B, C]);
            mos.analog.set_extra(Part::Nmos, 1, 0.1);
            mos.analog.set_extra(Part::Nmos, 2, f64::from(body));
            let mut gate_bias = node(Part::DcRail, A);
            let mut drain_bias = node(Part::DcRail, B);
            gate_bias.analog.set_value(Part::DcRail, gate);
            drain_bias.analog.set_value(Part::DcRail, drain);
            circuit.nodes = vec![mos, gate_bias, drain_bias, node(Part::Ground, C)];
            let mut solver = solve(&circuit);
            assert!(solver.advance(), "{gate} V gate, {drain} V drain");
            let measured = solver.sample().currents[0].unwrap();
            approx(measured, expected, 1e-8);
        }
    }

    #[test]
    fn ideal_wire_currents_split_at_junctions_and_reverse_with_the_supply() {
        let mut circuit = Circuit::analog_circuit();
        let tee = Point(80, 0);
        let end = Point(200, 0);
        let mut load_a = node(Part::Resistor, tee);
        load_a.rotation = 3;
        let mut load_b = node(Part::Resistor, end);
        load_b.rotation = 3;
        circuit.nodes = vec![
            node(Part::DcRail, A),
            load_a,
            load_b,
            node(Part::Ground, Point(80, 80)),
            node(Part::Ground, Point(200, 80)),
            node(Part::Ground, Point(80, 80)),
        ];
        circuit.wires = vec![Wire(A, end)];
        // The first load's pin lies along the wire and becomes a junction.
        assert!(circuit.join_contacts());
        for sign in [1.0, -1.0] {
            circuit.nodes[0].analog.set_value(Part::DcRail, sign * 5.0);
            let mut solver = solve(&circuit);
            assert!(solver.advance());
            let frame = solver.sample_with_flow(true);
            let measured = |a, b| {
                frame
                    .wire_flow
                    .iter()
                    .find(|wire| wire.start == a && wire.end == b)
                    .unwrap()
                    .current
            };
            assert_eq!(frame.wire_flow.len(), 2);
            approx(measured(A, tee), sign * 0.01, 1e-12);
            approx(measured(tee, end), sign * 0.005, 1e-12);
            approx(frame.pin_currents[0][0], -sign * 0.01, 1e-12);
            approx(frame.pin_currents[1][0], sign * 0.005, 1e-12);
            approx(frame.pin_currents[3][0], sign * 0.005, 1e-12);
            approx(frame.pin_currents[5][0], frame.pin_currents[3][0], 1e-12);
            assert!(solver.sample().wire_flow.is_empty());
        }
    }

    #[test]
    fn crossing_wires_stay_separate_until_a_junction_is_added() {
        let mut circuit = Circuit::analog_circuit();
        let (rail, end) = (Point(-80, 80), Point(80, -80));
        let (top, bottom) = (Point(0, -80), Point(0, 80));
        let junction = Point(0, 0);
        circuit.nodes = vec![node(Part::DcRail, rail)];
        circuit.wires = vec![Wire(end, rail), Wire(bottom, top)];

        let mut solver = solve(&circuit);
        assert!(solver.advance());
        let before = solver.sample();
        approx(before.voltage(end).unwrap(), 5.0, 1e-12);
        approx(before.voltage(top).unwrap(), 0.0, 1e-12);
        assert_eq!(before.voltage(junction), None);

        // A wire that ends on the crossing connects nothing until the wires
        // it touches are split there.
        circuit.wires.push(Wire(Point(80, 0), junction));
        let mut solver = solve(&circuit);
        assert!(solver.advance());
        let touching = solver.sample();
        approx(touching.voltage(junction).unwrap(), 0.0, 1e-12);
        approx(touching.voltage(top).unwrap(), 0.0, 1e-12);

        assert!(circuit.join_contacts());
        let mut solver = solve(&circuit);
        assert!(solver.advance());
        let after = solver.sample();
        for point in [top, bottom, junction, Point(80, 0)] {
            approx(after.voltage(point).unwrap(), 5.0, 1e-12);
        }
        assert_eq!(before.voltage(junction), None);
        approx(before.voltage(top).unwrap(), 0.0, 1e-12);
    }

    #[test]
    fn ideal_wire_loops_animate_the_feeder_with_a_unique_current() {
        let mut circuit = Circuit::analog_circuit();
        let (a, b, c, d) = (Point(60, 0), Point(60, -40), Point(140, -40), Point(140, 0));
        let mut load = node(Part::Resistor, d);
        load.rotation = 3;
        circuit.nodes = vec![
            node(Part::DcRail, A),
            load,
            node(Part::Ground, Point(140, 80)),
        ];
        circuit.wires = vec![Wire(A, a), Wire(a, b), Wire(b, c), Wire(c, d), Wire(d, a)];
        let mut solver = solve(&circuit);
        assert!(solver.advance());
        let frame = solver.sample_with_flow(true);
        assert_eq!(frame.wire_flow.len(), 1);
        let feeder = frame.wire_flow[0];
        assert_eq!((feeder.start, feeder.end), (A, a));
        approx(feeder.current, 0.005, 1e-12);
    }

    #[test]
    fn reports_shorted_sources_and_round_trips_the_analog_document() {
        let mut circuit = series(Part::AcVoltage, Part::Inductor);
        circuit.analog = Some(Settings {
            step_ns: 400,
            integration: Integration::BackwardEuler,
        });
        circuit.nodes[0].analog.set_frequency(120.125);
        circuit.nodes[0].analog.set_value(Part::AcVoltage, 3.75);
        circuit.nodes[2].analog.set_value(Part::Inductor, 0.0125);
        circuit.nodes[2].analog.set_series_resistance(345.0);
        let mut switch = node(Part::Switch, Point(0, 200));
        switch.initial = 1;
        circuit.nodes.push(switch);
        let json = circuit.to_json();
        let loaded = Circuit::from_json(&json).unwrap();
        assert_eq!(loaded.analog, circuit.analog);
        assert_eq!(loaded.nodes, circuit.nodes);
        assert_eq!(loaded.wires, circuit.wires);
        assert_eq!(loaded.to_json(), json);

        circuit.wires.push(Wire(A, Point(0, 80)));
        let mut solver = solve(&circuit);
        solver.add_trace(TraceChannel {
            target: TraceTarget::Voltage(A),
            label: "A".into(),
        });
        assert!(!solver.advance());
        assert!(solver.sample().error.unwrap().contains("Singular"));
        assert_eq!(solver.sample().voltage(A), None);
    }
}
