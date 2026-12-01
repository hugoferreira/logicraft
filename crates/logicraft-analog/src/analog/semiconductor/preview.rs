//! Characterization fixtures for the shared semiconductor terminal model.
use super::{Effect, Family, Model, Parameter, Preset, Settings};
use crate::analog::{Integration, Part, Settings as SolverSettings, Solver, format_quantity};
use crate::circuit::{Circuit, Kind, Node, Point};
use std::ops::RangeInclusive;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plot {
    Forward,
    Reverse,
    JunctionCapacitance,
    ReverseRecovery,
    Gain,
    Collector,
    TurnOff,
    Transfer,
    Drain,
    GateCharge,
    BodyRecovery,
}

#[derive(Clone)]
pub struct Field {
    pub id: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
    pub default: f64,
    pub range: RangeInclusive<f64>,
}

impl Field {
    pub const fn new(
        id: &'static str,
        label: &'static str,
        unit: &'static str,
        default: f64,
        range: RangeInclusive<f64>,
    ) -> Self {
        Self { id, label, unit, default, range }
    }
}

pub struct Series {
    pub label: String,
    pub points: Vec<[f64; 2]>,
}

pub struct Curve {
    pub series: Vec<Series>,
    pub status: Option<&'static str>,
}

impl Plot {
    pub fn id(self) -> &'static str {
        match self {
            Self::Forward => "forward",
            Self::Reverse => "reverse",
            Self::JunctionCapacitance => "junction_capacitance",
            Self::ReverseRecovery => "reverse_recovery",
            Self::Gain => "gain",
            Self::Collector => "collector",
            Self::TurnOff => "turn_off",
            Self::Transfer => "transfer",
            Self::Drain => "drain",
            Self::GateCharge => "gate_charge",
            Self::BodyRecovery => "body_recovery",
        }
    }

    pub fn for_family(family: Family) -> &'static [Self] {
        use Plot::*;
        match family {
            Family::Diode => &[Forward, Reverse, JunctionCapacitance, ReverseRecovery],
            Family::Bjt => &[Gain, Collector, TurnOff],
            Family::Mosfet => &[Transfer, Drain, GateCharge, BodyRecovery],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Forward => "Forward current–voltage",
            Self::Reverse => "Reverse current–voltage",
            Self::JunctionCapacitance => "Junction capacitance",
            Self::ReverseRecovery => "Reverse recovery",
            Self::Gain => "Current gain",
            Self::Collector => "Collector characteristics",
            Self::TurnOff => "Turn-off after saturation",
            Self::Transfer => "Transfer characteristics",
            Self::Drain => "Drain characteristics",
            Self::GateCharge => "Gate charge",
            Self::BodyRecovery => "Body-diode recovery",
        }
    }

    pub fn axes(self) -> [(&'static str, &'static str); 2] {
        match self {
            Self::Forward => [("Forward voltage", "V"), ("Forward current", "A")],
            Self::Reverse => [("Reverse voltage", "V"), ("Reverse current", "A")],
            Self::JunctionCapacitance => [("Reverse voltage", "V"), ("Junction capacitance", "F")],
            Self::ReverseRecovery | Self::BodyRecovery => {
                [("Time from commutation", "s"), ("Diode current", "A")]
            }
            Self::Gain => [("Collector current", "A"), ("Current gain", "")],
            Self::Collector => [
                ("Collector–emitter voltage", "V"),
                ("Collector current", "A"),
            ],
            Self::TurnOff => [("Time from turn-off", "s"), ("Collector current", "A")],
            Self::Transfer => [("Gate–source voltage", "V"), ("Drain current", "A")],
            Self::Drain => [("Drain–source voltage", "V"), ("Drain current", "A")],
            Self::GateCharge => [("Gate charge", "C"), ("Gate–source voltage", "V")],
        }
    }

    pub fn log_x(self) -> bool {
        self == Self::Gain
    }

    pub fn fields(self) -> &'static [Field] {
        use Field as F;
        match self {
            Self::Forward => const { &[F::new("voltage_span_v", "Voltage span", "V", 0.9, 0.01..=10.0)] },
            Self::Reverse => const { &[F::new("voltage_span_v", "Voltage span", "V", 10.0, 0.01..=1e4)] },
            Self::JunctionCapacitance => {
                const { &[F::new("reverse_bias_span_v", "Reverse bias span", "V", 20.0, 0.01..=1e4)] }
            }
            Self::ReverseRecovery => {
                const {
                    &[
                        F::new("forward_current_a", "Forward current", "A", 0.01, 1e-6..=1.0),
                        F::new("reverse_drive_current_a", "Reverse drive current", "A", 0.06, 1e-6..=1.0),
                        F::new("series_resistance_ohms", "Series resistance", "Ω", 100.0, 1.0..=1e3),
                    ]
                }
            }
            Self::Gain => {
                const {
                    &[
                        F::new("collector_emitter_bias_v", "Collector–emitter bias", "V", 5.0, 0.1..=100.0),
                        F::new("current_span_a", "Current span", "A", 0.2, 1e-6..=10.0),
                    ]
                }
            }
            Self::Collector => {
                const {
                    &[
                        F::new("collector_voltage_span_v", "Collector voltage span", "V", 5.0, 0.01..=100.0),
                        F::new("base_drive_a", "Highest base drive", "A", 200e-6, 1e-8..=0.1),
                    ]
                }
            }
            Self::TurnOff => {
                const {
                    &[
                        F::new("collector_supply_v", "Collector supply", "V", 3.0, 0.1..=50.0),
                        F::new("collector_load_ohms", "Collector load", "Ω", 290.0, 20.0..=1e5),
                        F::new("base_drive_a", "Base drive current", "A", 1e-3, 1e-8..=0.05),
                    ]
                }
            }
            Self::Transfer => {
                const {
                    &[
                        F::new("drain_source_bias_v", "Drain–source bias", "V", 25.0, 0.01..=100.0),
                        F::new("gate_voltage_span_v", "Gate voltage span", "V", 8.0, 0.1..=30.0),
                    ]
                }
            }
            Self::Drain => {
                const {
                    &[
                        F::new("drain_voltage_span_v", "Drain voltage span", "V", 8.0, 0.01..=100.0),
                        F::new("gate_bias_v", "Highest gate bias", "V", 10.0, 0.1..=30.0),
                    ]
                }
            }
            Self::GateCharge => {
                const {
                    &[
                        F::new("drain_supply_v", "Drain supply", "V", 28.0, 0.1..=100.0),
                        F::new("drain_test_current_a", "Drain test current", "A", 25.0, 1e-6..=500.0),
                        F::new("gate_voltage_span_v", "Gate voltage span", "V", 10.0, 0.1..=30.0),
                    ]
                }
            }
            Self::BodyRecovery => {
                const {
                    &[
                        F::new("forward_current_a", "Forward current", "A", 25.0, 1e-3..=100.0),
                        F::new("current_fall_rate_a_per_us", "Current fall rate", "A/µs", 100.0, 1.0..=1000.0),
                        F::new("reverse_clamp_v", "Reverse clamp", "V", 28.0, 0.1..=55.0),
                    ]
                }
            }
        }
    }

    pub fn defaults(self) -> [f64; 3] {
        let mut defaults = [0.0; 3];
        for (value, field) in defaults.iter_mut().zip(self.fields()) {
            *value = field.default;
        }
        defaults
    }

    /// Evaluates a fixed-size fixture in O(S + K) time for S sweep samples
    /// and K integration steps. Each sample and step has bounded work.
    /// Keeps O(R) points for R returned samples and O(1) fixture scratch.
    pub fn evaluate(self, settings: Settings, [first, second, third]: [f64; 3]) -> Curve {
        let model = Model::new(&settings);
        let polarity = if settings.negative() { -1.0 } else { 1.0 };
        let currents = |control: f64, output: f64| {
            model
                .dc([polarity * control, polarity * output, 0.0])
                .values
                .map(|i| polarity * i)
        };
        let series = match self {
            Self::Forward => vec![series("", first, |v| {
                [v, model.dc([v, 0.0, 0.0]).values[0]]
            })],
            Self::Reverse => vec![series("", first, |v| {
                [v, -model.dc([-v, 0.0, 0.0]).values[0]]
            })],
            Self::JunctionCapacitance => vec![series("", first, |v| {
                [v, model.charge([-v, 0.0, 0.0]).jacobian[0][0]]
            })],
            Self::Gain => vec![series("", 1.0, |fraction| {
                let current = second * 10.0_f64.powf(-4.0 + 4.0 * fraction);
                let base =
                    solve_monotone(0.0, first + 1.5, current, |base| currents(base, first)[1]);
                let [ib, ic, _] = currents(base, first);
                [current, if ib > 0.0 { ic / ib } else { 0.0 }]
            })],
            Self::Collector => [0.25, 0.5, 1.0]
                .into_iter()
                .map(|fraction| {
                    let target = fraction * second;
                    series(&format_quantity(target, "A"), first, |vce| {
                        let base = solve_monotone(0.0, 2.0, target, |base| currents(base, vce)[0]);
                        [vce, currents(base, vce)[1]]
                    })
                })
                .collect(),
            Self::Transfer => vec![series("", second, |v| [v, currents(v, first)[1]])],
            Self::Drain => [0.45, 0.6, 1.0]
                .into_iter()
                .map(|fraction| {
                    let gate = fraction * second;
                    series(&format_quantity(gate, "V"), first, |v| {
                        [v, currents(gate, v)[1]]
                    })
                })
                .collect(),
            Self::GateCharge => {
                if !settings.enabled(Effect::Capacitance) {
                    return Curve {
                        series: Vec::new(),
                        status: Some("Voltage-dependent charge is disabled."),
                    };
                }
                let baseline = model.charge([0.0, polarity * first, 0.0]).values[0];
                vec![series("", third, |gate| {
                    let drain =
                        solve_monotone(0.0, first, second, |drain| currents(gate, drain)[1]);
                    [
                        polarity
                            * (model
                                .charge([polarity * gate, polarity * drain, 0.0])
                                .values[0]
                                - baseline),
                        gate,
                    ]
                })]
            }
            Self::ReverseRecovery => return diode_recovery(settings, &model, first, second, third),
            Self::BodyRecovery => return body_recovery(settings, &model, first, second, third),
            Self::TurnOff => return transistor_turn_off(settings, first, second, third),
        };
        Curve {
            series,
            status: None,
        }
    }
}

fn series(label: &str, max: f64, evaluate: impl Fn(f64) -> [f64; 2]) -> Series {
    let points = (0..=120)
        .map(|index| evaluate(f64::from(index) * max / 120.0))
        .collect();
    Series {
        label: label.into(),
        points,
    }
}

fn solve_monotone(mut low: f64, mut high: f64, target: f64, value: impl Fn(f64) -> f64) -> f64 {
    if value(high) <= target {
        return high;
    }
    if value(low) >= target {
        return low;
    }
    for _ in 0..42 {
        let midpoint = low.midpoint(high);
        if value(midpoint) < target {
            low = midpoint;
        } else {
            high = midpoint;
        }
    }
    low.midpoint(high)
}

fn component(part: Part, terminals: &[Point]) -> Node {
    let mut node = Node::new(Kind::Analog(part), Point(0, 0), "");
    node.analog.set_geometry(part, terminals);
    node
}

fn valued(part: Part, terminals: &[Point], value: f64) -> Node {
    let mut node = component(part, terminals);
    node.analog.set_value(part, value);
    node
}

fn square(pin: Point, high: f64, low: f64) -> Node {
    let part = Part::SquareRail;
    let mut node = valued(part, &[pin], 0.5 * (high - low).abs());
    node.analog.set_extra(part, 0, high.midpoint(low));
    if high < low {
        node.analog.set_extra(part, 1, 180.0);
    }
    node.analog.set_frequency(1e6);
    node
}

fn diode_recovery(
    settings: Settings,
    model: &Model,
    forward: f64,
    reverse: f64,
    resistance: f64,
) -> Curve {
    let gnd = Point(0, 100);
    let driven = Point(120, 0);
    let input = Point(240, 0);
    let voltage = solve_monotone(0.0, 10.0, forward, |v| model.dc([v, 0.0, 0.0]).values[0]);
    let mut device = component(Part::ConfigurableDiode, &[driven, gnd]);
    device.set_semiconductor_settings(settings).unwrap();
    let mut circuit = Circuit::analog_circuit();
    circuit.nodes.extend([
        device,
        valued(Part::Resistor, &[input, driven], resistance),
        square(input, voltage + forward * resistance, -reverse * resistance),
        component(Part::Ground, &[gnd]),
    ]);
    transient(&circuit, 0, 1.0, 48)
}

// Current-driven commutation with a finite reverse clamp. Integrate the same
// terminal charge as the circuit solver using a one-variable backward-Euler step.
fn body_recovery(
    settings: Settings,
    model: &Model,
    forward: f64,
    fall_rate: f64,
    clamp: f64,
) -> Curve {
    if !settings.enabled(Effect::BodyDiode) {
        return Curve {
            series: Vec::new(),
            status: Some("The body diode is disabled."),
        };
    }
    let negative = settings.negative();
    let anode = if negative { 1 } else { 2 };
    let voltages = |voltage| [0.0, if negative { voltage } else { -voltage }, 0.0];
    let dc = |voltage| model.dc(voltages(voltage)).values[anode];
    let charge = |voltage| model.charge(voltages(voltage)).values[anode];
    let initial_voltage = solve_monotone(0.0, 10.0, forward, dc);
    let mut previous_charge = charge(initial_voltage);
    let rate = fall_rate * 1e6;
    let zero = forward / rate;
    let dt = 1e-9_f64.max(zero / 512.0);
    let mut points = Vec::new();
    for index in 1..=((zero + 300e-9) / dt).ceil() as usize {
        let time = index as f64 * dt;
        let requested = forward - rate * time;
        let terminal_current = |voltage| {
            let (dc, charge) = model.transient(voltages(voltage));
            dc.values[anode] + (charge.values[anode] - previous_charge) / dt
        };
        let voltage = solve_monotone(-clamp, initial_voltage, requested, terminal_current);
        if time >= (zero - 10.0 * dt).max(0.0) {
            points.push([time - zero, terminal_current(voltage)]);
        }
        previous_charge = charge(voltage);
    }
    Curve {
        series: vec![Series {
            label: String::new(),
            points,
        }],
        status: None,
    }
}

fn transistor_turn_off(settings: Settings, supply: f64, load: f64, drive: f64) -> Curve {
    let gnd = Point(0, 120);
    let base = Point(80, 0);
    let input = Point(0, 0);
    let collector = Point(160, 0);
    let rail = Point(240, 0);
    let polarity = if settings.negative() { -1.0 } else { 1.0 };
    let model = Model::new(&settings);
    let base_voltage = solve_monotone(0.0, 2.0, drive, |vbe| {
        let currents = |vce| model.dc([polarity * vbe, polarity * vce, 0.0]).values;
        let collector = solve_monotone(0.0, supply, supply / load, |vce| {
            polarity * currents(vce)[1] + vce / load
        });
        polarity * currents(collector)[0]
    });
    let drive_resistance = 1e3;
    let drive_swing = drive * drive_resistance;
    let mut device = component(Part::ConfigurableBjt, &[base, collector, gnd]);
    device.set_semiconductor_settings(settings).unwrap();
    let mut circuit = Circuit::analog_circuit();
    circuit.nodes.extend([
        device,
        valued(Part::Resistor, &[input, base], drive_resistance),
        square(
            input,
            polarity * (base_voltage + drive_swing),
            polarity * (base_voltage - drive_swing),
        ),
        valued(Part::Resistor, &[rail, collector], load),
        valued(Part::DcRail, &[rail], polarity * supply),
        component(Part::Ground, &[gnd]),
    ]);
    transient(&circuit, 1, polarity, 450)
}

fn transient(circuit: &Circuit, terminal: usize, sign: f64, duration_ns: u32) -> Curve {
    let step_ns = if duration_ns > 100 { 2 } else { 1 };
    let mut solver = Solver::new(
        circuit,
        SolverSettings {
            step_ns,
            integration: Integration::BackwardEuler,
        },
    );
    let mut points = Vec::new();
    for step in 1..=(500 + duration_ns) / step_ns {
        if !solver.advance() {
            return Curve {
                series: Vec::new(),
                status: Some("The switching fixture did not converge for these settings."),
            };
        }
        if step * step_ns >= 490 {
            let sample = solver.sample_with_flow(true);
            points.push([
                sample.time - 500e-9,
                sign * sample.pin_currents[0][terminal],
            ]);
        }
    }
    Curve {
        series: vec![Series {
            label: String::new(),
            points,
        }],
        status: None,
    }
}

#[derive(Clone, Copy)]
pub struct Reference {
    pub label: &'static str,
    pub points: &'static [[f64; 2]],
}

impl Plot {
    pub fn reference(self, settings: Settings, [first, second, _]: [f64; 3]) -> Option<Reference> {
        let temperature = if settings.enabled(Effect::Temperature) {
            settings.value(Parameter::JunctionTemperature)
        } else {
            25.0
        };
        if temperature != 25.0 || settings.negative() {
            return None;
        }
        let (label, points) = match (settings.source_preset()?, self) {
            (Preset::N4148, Self::Forward) => ("Vishay Fig. 2 · typical · 25 °C", DIODE_FORWARD),
            (Preset::N4148, Self::Reverse) => ("Vishay Fig. 3 · typical · 25 °C", DIODE_REVERSE),
            (Preset::N3904, Self::Gain) if first == 5.0 => {
                ("onsemi Fig. 1 · typical · 5 V, 25 °C", BJT_GAIN)
            }
            (Preset::Irlz44n, Self::Transfer) if first == 25.0 => {
                ("Infineon Fig. 3 · typical · 25 V, 25 °C", MOS_TRANSFER)
            }
            (Preset::Irlz44n, Self::GateCharge) if first == 28.0 && second == 25.0 => {
                ("Infineon Fig. 6 · typical · 28 V, 25 A", MOS_GATE_CHARGE)
            }
            _ => return None,
        };
        Some(Reference { label, points })
    }
}

// Digitized manufacturer typical curves, recorded in SI units separately from the model fit.
const DIODE_FORWARD: &[[f64; 2]] = &[
    [0.295, 2e-6],
    [0.378, 10e-6],
    [0.494, 0.1e-3],
    [0.607, 1e-3],
    [0.725, 10e-3],
    [0.822, 50e-3],
    [0.854, 80e-3],
];
const DIODE_REVERSE: &[[f64; 2]] = &[
    [2.0, 5.68e-9],
    [5.0, 6.81e-9],
    [10.0, 8.18e-9],
    [20.0, 9.47e-9],
    [40.0, 11.57e-9],
    [60.0, 12.92e-9],
    [80.0, 14.15e-9],
    [95.0, 15.79e-9],
];
const BJT_GAIN: &[[f64; 2]] = &[
    [0.1e-3, 231.0],
    [1e-3, 229.0],
    [10e-3, 223.0],
    [20e-3, 216.0],
    [50e-3, 193.0],
    [0.1, 157.0],
];
const MOS_TRANSFER: &[[f64; 2]] = &[
    [2.35, 2.17],
    [2.65, 7.58],
    [2.8, 12.39],
    [3.1, 21.93],
    [3.35, 29.71],
    [3.6, 40.6],
    [3.85, 50.75],
    [4.2, 64.58],
    [4.8, 87.47],
    [5.2, 102.71],
    [5.6, 118.48],
    [6.2, 139.13],
];
const MOS_GATE_CHARGE: &[[f64; 2]] = &[
    [0.0, 0.0],
    [5.5e-9, 3.0],
    [20e-9, 3.25],
    [30e-9, 5.0],
    [40e-9, 6.8],
    [50e-9, 8.55],
    [57.5e-9, 10.0],
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discrete_presets_agree_with_reviewed_datasheet_points() {
        let diode = Settings::from_preset(Family::Diode, Preset::N4148).unwrap();
        let model = Model::new(&diode);
        let forward_error = DIODE_FORWARD
            .iter()
            .map(|&[voltage, current]| {
                let fitted = solve_monotone(0.0, 2.0, current, |voltage| {
                    model.dc([voltage, 0.0, 0.0]).values[0]
                });
                (fitted - voltage).abs()
            })
            .fold(0.0_f64, f64::max);
        let reverse_error = DIODE_REVERSE
            .iter()
            .map(|&[voltage, current]| {
                (-model.dc([-voltage, 0.0, 0.0]).values[0] / current - 1.0).abs()
            })
            .fold(0.0_f64, f64::max);
        assert!(forward_error < 0.005, "{forward_error} V");
        assert!(reverse_error < 0.18, "{reverse_error}");
        assert!(model.charge([0.0; 3]).jacobian[0][0] <= 4.0e-12);
        for (temperature, expected) in [(75.0, 0.65), (150.0, 0.535)] {
            let mut settings = diode;
            settings
                .set_value(Parameter::JunctionTemperature, temperature)
                .unwrap();
            let model = Model::new(&settings);
            let voltage = solve_monotone(0.0, 1.2, 0.01, |v| model.dc([v, 0.0, 0.0]).values[0]);
            assert!(
                (voltage - expected).abs() < 0.025,
                "{temperature} °C: {voltage} V"
            );
        }

        let bjt = Settings::from_preset(Family::Bjt, Preset::N3904).unwrap();
        let model = Model::new(&bjt);
        let gain_error = BJT_GAIN
            .iter()
            .map(|&[current, gain]| {
                let base = solve_monotone(0.0, 1.1, current, |voltage| {
                    model.dc([voltage, 5.0, 0.0]).values[1]
                });
                let base_current = model.dc([base, 5.0, 0.0]).values[0];
                (current / base_current / gain - 1.0).abs()
            })
            .fold(0.0_f64, f64::max);
        assert!(gain_error < 0.08, "{gain_error}");
        let gains = [-40.0, 25.0, 125.0].map(|temp| {
            let mut settings = bjt;
            settings
                .set_value(Parameter::JunctionTemperature, temp)
                .unwrap();
            let model = Model::new(&settings);
            let base = solve_monotone(0.0, 1.1, 1e-3, |v| model.dc([v, 5.0, 0.0]).values[1]);
            1e-3 / model.dc([base, 5.0, 0.0]).values[0]
        });
        for (fitted, reference) in gains.into_iter().zip([143.0, 229.0, 380.0]) {
            assert!((fitted - reference).abs() < 20.0, "{fitted} vs {reference}");
        }

        let mos = Settings::from_preset(Family::Mosfet, Preset::Irlz44n).unwrap();
        let model = Model::new(&mos);
        let transfer_error = MOS_TRANSFER
            .iter()
            .map(|&[gate, current]| (model.dc([gate, 25.0, 0.0]).values[1] / current - 1.0).abs())
            .fold(0.0_f64, f64::max);
        assert!(transfer_error < 0.22, "{transfer_error}");
        for (gate, current, maximum) in
            [(4.0, 21.0, 0.035), (5.0, 25.0, 0.025), (10.0, 25.0, 0.022)]
        {
            let drain = solve_monotone(0.0, 3.0, current, |voltage| {
                model.dc([gate, voltage, 0.0]).values[1]
            });
            assert!(
                drain / current <= maximum,
                "{gate} V: {} Ω",
                drain / current
            );
        }
        let rds_at = |temperature| {
            let mut settings = mos;
            settings
                .set_value(Parameter::JunctionTemperature, temperature)
                .unwrap();
            let model = Model::new(&settings);
            solve_monotone(0.0, 4.0, 41.0, |v| model.dc([10.0, v, 0.0]).values[1]) / 41.0
        };
        let rds_25 = rds_at(25.0);
        for (temperature, expected) in [(100.0, 1.54), (175.0, 2.22)] {
            let normalized = rds_at(temperature) / rds_25;
            assert!(
                (normalized - expected).abs() < 0.15,
                "{temperature} °C: {normalized}"
            );
        }
        let plotted = Plot::GateCharge.evaluate(mos, Plot::GateCharge.defaults());
        let samples = &plotted.series[0].points;
        assert!(samples.windows(2).all(|pair| pair[0][0] < pair[1][0]));
        let charge_error = MOS_GATE_CHARGE
            .iter()
            .map(|&[charge, voltage]| {
                let fitted = samples
                    .windows(2)
                    .find_map(|window| {
                        let [[lo, low], [hi, high]] = [window[0], window[1]];
                        (lo..=hi)
                            .contains(&charge)
                            .then(|| low + (high - low) * (charge - lo) / (hi - lo))
                    })
                    .unwrap();
                (fitted - voltage).abs()
            })
            .fold(0.0_f64, f64::max);
        assert!(charge_error < 0.45, "{charge_error} V");
        let body_error = [(10.0, 0.86), (30.0, 1.035), (50.0, 1.23), (100.0, 1.58)]
            .into_iter()
            .map(|(current, voltage)| {
                let fitted =
                    solve_monotone(0.0, 3.0, current, |v| model.dc([0.0, -v, 0.0]).values[2]);
                (fitted - voltage).abs()
            })
            .fold(0.0_f64, f64::max);
        assert!(body_error < 0.075, "{body_error} V");
        println!(
            "fit errors: diode {forward_error:.5} V forward, {reverse_error:.4} reverse; BJT {gain_error:.4} gain; MOSFET {transfer_error:.4} transfer, {charge_error:.4} V gate charge, {body_error:.4} V body voltage"
        );
    }

    #[test]
    fn switching_fixtures_exercise_the_datasheet_time_scales() {
        let diode = Settings::from_preset(Family::Diode, Preset::N4148).unwrap();
        let recovery = Plot::ReverseRecovery.evaluate(diode, Plot::ReverseRecovery.defaults());
        let points = &recovery.series[0].points;
        let (peak_index, peak) = points
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a[1].total_cmp(&b[1]))
            .unwrap();
        assert!(peak[1] < -0.025, "reverse peak {peak:?}");
        let end = points[peak_index..]
            .iter()
            .find(|sample| sample[1] > 0.1 * peak[1])
            .unwrap();
        assert!(
            (end[0] - peak[0]) <= 4e-9 + 1e-15,
            "diode recovery {peak:?} to {end:?}"
        );
        let bjt = Settings::from_preset(Family::Bjt, Preset::N3904).unwrap();
        let recovery = Plot::TurnOff.evaluate(bjt, Plot::TurnOff.defaults());
        let points = &recovery.series[0].points;
        let on_current = points.iter().rfind(|sample| sample[0] < -1e-9).unwrap()[1];
        let stored = points
            .iter()
            .find(|sample| sample[0] >= 0.0 && sample[1] <= on_current * 0.9)
            .unwrap()[0];
        let off = points
            .iter()
            .find(|sample| sample[0] >= stored && sample[1] <= on_current * 0.1)
            .unwrap()[0];
        assert!(
            (9e-3..=10.5e-3).contains(&on_current),
            "collector current {on_current}"
        );
        assert!(
            stored > 10e-9 && stored <= 200e-9 + 2e-9,
            "storage time {stored}"
        );
        assert!(off - stored <= 50e-9 + 2e-9, "fall time {}", off - stored);
        let mos = Settings::from_preset(Family::Mosfet, Preset::Irlz44n).unwrap();
        let recovery = Plot::BodyRecovery.evaluate(mos, Plot::BodyRecovery.defaults());
        let points = &recovery.series[0].points;
        let (mos_peak_index, mos_peak) = points
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a[1].total_cmp(&b[1]))
            .unwrap();
        let mos_end = points[mos_peak_index..]
            .iter()
            .find(|sample| sample[1] > 0.25 * mos_peak[1])
            .unwrap()[0];
        let recovered_charge = points
            .windows(2)
            .filter(|pair| pair[0][0] >= 0.0)
            .map(|pair| {
                let [[t0, i0], [t1, i1]] = [pair[0], pair[1]];
                -0.5 * (i0.min(0.0) + i1.min(0.0)) * (t1 - t0)
            })
            .sum::<f64>();
        assert!(
            (55e-9..=120e-9).contains(&mos_end),
            "MOSFET body recovery {mos_end} s"
        );
        assert!(
            (150e-9..=270e-9).contains(&recovered_charge),
            "MOSFET recovery charge {recovered_charge} C"
        );
        println!(
            "switching measurement: diode recovery {:.1} ns; BJT storage {:.1} ns, fall {:.1} ns; MOSFET recovery {:.1} ns and {:.1} nC",
            (end[0] - peak[0]) * 1e9,
            stored * 1e9,
            (off - stored) * 1e9,
            mos_end * 1e9,
            recovered_charge * 1e9,
        );
    }
}
