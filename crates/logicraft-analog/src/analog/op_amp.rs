//! DC equations and preview fixtures for the configurable op-amp.
use super::{Branch, Matrix, Part, Stamp, difference, stamp_current};
use std::f64::consts::TAU;

pub use logicraft_circuit::analog::op_amp::*;

// TI SNOSBS0D Figure 11 (Current Limiting), 25 °C, ±15 V. Digitized
// magnitude pairs in mA and V, recorded separately from the model fit.
pub const LM101A_SWING_REFERENCE: [(f64, f64); 12] = [
    (1.0, 14.2),
    (3.0, 14.1),
    (8.0, 13.9),
    (13.0, 13.4),
    (18.0, 12.8),
    (21.0, 12.1),
    (23.0, 11.6),
    (24.0, 11.1),
    (25.84, 8.0),
    (26.17, 6.0),
    (26.33, 4.0),
    (26.39, 0.5),
];

#[derive(Clone, Copy)]
pub(super) struct OpAmpModel(pub(super) OpAmpSettings);

impl OpAmpModel {
    pub(super) fn gain(&self) -> Option<f64> {
        self.0
            .enabled(Effect::FiniteGain)
            .then(|| self.0.value(Parameter::Gain))
    }

    fn inverse_gain(&self) -> f64 {
        self.gain().map_or(0.0, f64::recip)
    }

    fn angular_bandwidth(&self) -> Option<f64> {
        self.0
            .enabled(Effect::Bandwidth)
            .then(|| TAU * self.0.value(Parameter::UnityGainBandwidth))
    }

    fn slew_bounds(&self) -> Option<[f64; 2]> {
        self.0.enabled(Effect::SlewRate).then(|| {
            [
                -1e6 * self.0.value(Parameter::NegativeSlewRate),
                1e6 * self.0.value(Parameter::PositiveSlewRate),
            ]
        })
    }

    pub(super) fn has_limits(&self) -> bool {
        self.0.enabled(Effect::OutputSwing) || self.0.enabled(Effect::CurrentLimit)
    }

    fn common_mode_range(&self, [positive, negative]: [f64; 2]) -> Option<[f64; 2]> {
        self.0.enabled(Effect::CommonMode).then(|| {
            [
                negative + self.0.value(Parameter::LowCommonModeHeadroom),
                positive - self.0.value(Parameter::HighCommonModeHeadroom),
            ]
        })
    }

    pub(super) fn common_mode_fault(
        &self,
        common_mode: f64,
        rails: [f64; 2],
    ) -> Option<&'static str> {
        let [low, high] = self.common_mode_range(rails)?;
        if !valid_interval([low, high]) {
            return Some("Configurable op-amp supplies leave no valid common-mode input range.");
        }
        let tolerance =
            64.0 * f64::EPSILON * common_mode.abs().max(low.abs()).max(high.abs()).max(1.0);
        if common_mode < low - tolerance {
            Some(
                "Configurable op-amp input common-mode voltage is below the lower limit. Check the input bias or negative supply.",
            )
        } else if common_mode > high + tolerance {
            Some(
                "Configurable op-amp input common-mode voltage is above the upper limit. Check the input bias or positive supply.",
            )
        } else {
            None
        }
    }

    fn limits(&self, [positive, negative]: [f64; 2]) -> Limits {
        Limits {
            voltage: self.0.enabled(Effect::OutputSwing).then(|| {
                [
                    negative + self.0.value(Parameter::LowHeadroom),
                    positive - self.0.value(Parameter::HighHeadroom),
                ]
            }),
            current: self.0.enabled(Effect::CurrentLimit).then(|| {
                [
                    -self.0.value(Parameter::SinkLimit),
                    self.0.value(Parameter::SourceLimit),
                ]
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Region {
    Linear,
    LowSwing,
    HighSwing,
    SinkLimit,
    SourceLimit,
    PositiveSlew,
    NegativeSlew,
    HighCommonMode,
    LowCommonMode,
}

impl Region {
    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::LowSwing => "Low-side swing limit",
            Self::HighSwing => "High-side swing limit",
            Self::SinkLimit => "Sink current limit",
            Self::SourceLimit => "Source current limit",
            Self::PositiveSlew => "Positive slew rate",
            Self::NegativeSlew => "Negative slew rate",
            Self::HighCommonMode => "Upper input common-mode limit",
            Self::LowCommonMode => "Lower input common-mode limit",
        }
    }
}

struct Limits {
    voltage: Option<[f64; 2]>,
    current: Option<[f64; 2]>,
}

impl Limits {
    fn valid(&self) -> bool {
        self.voltage.is_none_or(valid_interval)
    }
}

fn valid_interval([low, high]: [f64; 2]) -> bool {
    low.is_finite() && high.is_finite() && low <= high
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Constraint {
    Gain(Option<f64>),
    TrackDrive,
    Swing { high: bool, headroom: f64 },
    Current(f64),
}

impl OpAmpModel {
    pub(super) fn valid_rails(&self, rails: [f64; 2]) -> bool {
        self.limits(rails).valid()
    }

    fn can_track_drive(&self, drive: f64, current: f64, rails: [f64; 2]) -> bool {
        let limits = self.limits(rails);
        limits
            .voltage
            .is_none_or(|[low, high]| (low..=high).contains(&drive))
            && limits
                .current
                .is_none_or(|[sink, source]| (sink..=source).contains(&current))
    }

    pub(super) fn limiting_constraint(&self, differential: f64) -> Constraint {
        use Parameter::*;
        if differential == 0.0 {
            return Constraint::Gain(Some(0.0));
        }
        let high = differential > 0.0;
        if self.0.enabled(Effect::OutputSwing) {
            Constraint::Swing {
                high,
                headroom: self.0.value(if high { HighHeadroom } else { LowHeadroom }),
            }
        } else {
            let current = if high {
                self.0.value(SourceLimit)
            } else {
                -self.0.value(SinkLimit)
            };
            Constraint::Current(current)
        }
    }

    pub(super) fn constraint(
        &self,
        differential: f64,
        output: f64,
        current: f64,
        rails: [f64; 2],
        drive: Option<f64>,
    ) -> Constraint {
        let gain = self.gain();
        let limits = self.limits(rails);
        // The output residual has the sign of the requested voltage change,
        // including when infinite gain leaves only a differential constraint.
        let requested =
            drive.unwrap_or_else(|| gain.map_or(output + differential, |gain| gain * differential));
        let (constraint, change) = match limits.voltage {
            Some([low, high]) if low <= high && requested > high => (
                Constraint::Swing {
                    high: true,
                    headroom: self.0.value(Parameter::HighHeadroom),
                },
                high - output,
            ),
            Some([low, high]) if low <= high && requested < low => (
                Constraint::Swing {
                    high: false,
                    headroom: self.0.value(Parameter::LowHeadroom),
                },
                low - output,
            ),
            _ if drive.is_some() => (Constraint::TrackDrive, requested - output),
            _ => (
                Constraint::Gain(gain),
                gain.map_or(differential, |_| requested - output),
            ),
        };
        if let Some([sink, source]) = limits.current {
            let source_tolerance = 64.0 * f64::EPSILON * source;
            let sink_tolerance = 64.0 * f64::EPSILON * -sink;
            let voltage_tolerance = 64.0 * f64::EPSILON * output.abs().max(1.0);
            // Resolve the voltage constraint first if its correction would
            // bring an over-limit current back toward the feasible interval.
            if (current > source + source_tolerance && change >= -voltage_tolerance)
                || (current >= source - source_tolerance && change > voltage_tolerance)
            {
                return Constraint::Current(source);
            }
            if (current < sink - sink_tolerance && change <= voltage_tolerance)
                || (current <= sink + sink_tolerance && change < -voltage_tolerance)
            {
                return Constraint::Current(sink);
            }
        }
        constraint
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwingConditions {
    pub positive_rail_v: f64,
    pub negative_rail_v: f64,
    pub temperature_c: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SwingStatus {
    Bounded,
    Unbounded,
    Infeasible,
    Unsupported,
}

impl SwingStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bounded => "Bounded",
            Self::Unbounded => "Unlimited in this model",
            Self::Infeasible => "Infeasible output current",
            Self::Unsupported => "Unsupported operating condition",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwingSample {
    pub output_current_a: f64,
    pub output_voltage_v: Option<f64>,
    pub region: Region,
    pub status: SwingStatus,
}

pub struct SwingPreview {
    pub source: Vec<SwingSample>,
    pub sink: Vec<SwingSample>,
}

pub fn output_swing(
    settings: &OpAmpSettings,
    conditions: SwingConditions,
    max_current_a: f64,
    samples: usize,
) -> SwingPreview {
    let settings = OpAmpModel(*settings);
    let rails = [conditions.positive_rail_v, conditions.negative_rail_v];
    let limits = settings.limits(rails);
    // The fixture can bias the inputs inside any nonempty common-mode range.
    let supported = limits.valid()
        && conditions.temperature_c.is_finite()
        && settings.common_mode_range(rails).is_none_or(valid_interval);
    let sample_count = samples.clamp(2, 4096);
    let extent = if max_current_a.is_finite() {
        max_current_a.max(0.0)
    } else {
        0.0
    };
    let sweep = |source: bool| {
        let (side, sign, swing, limit) = if source {
            (1, 1.0, Region::HighSwing, Region::SourceLimit)
        } else {
            (0, -1.0, Region::LowSwing, Region::SinkLimit)
        };
        let knee = limits.current.map(|current| current[side].abs());
        let mut currents: Vec<_> = (0..sample_count)
            .map(|index| extent * (index as f64 / (sample_count - 1) as f64))
            .collect();
        if let Some(knee) = knee.filter(|&knee| knee < extent) {
            match currents.binary_search_by(|value| value.total_cmp(&knee)) {
                Ok(_) => {}
                Err(index) => currents.insert(index, knee),
            }
        }
        let mut series: Vec<_> = currents
            .into_iter()
            .map(|magnitude| {
                let (output_voltage_v, region, status) = if !supported {
                    (None, Region::Linear, SwingStatus::Unsupported)
                } else if knee.is_some_and(|knee| magnitude > knee) {
                    (None, limit, SwingStatus::Infeasible)
                } else {
                    let voltage = limits.voltage.map(|voltage| voltage[side]);
                    let (region, status) = if voltage.is_some() {
                        (swing, SwingStatus::Bounded)
                    } else {
                        (Region::Linear, SwingStatus::Unbounded)
                    };
                    (
                        voltage,
                        if knee == Some(magnitude) {
                            limit
                        } else {
                            region
                        },
                        status,
                    )
                };
                SwingSample {
                    output_current_a: sign * magnitude,
                    output_voltage_v,
                    region,
                    status,
                }
            })
            .collect();
        if !source {
            series.reverse();
        }
        series
    };
    SwingPreview {
        source: sweep(true),
        sink: sweep(false),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct DriveConstraint {
    pub drive: f64,
    pub differential: f64,
    pub rhs: f64,
}

impl DriveConstraint {
    fn held(value: f64) -> Self {
        Self {
            drive: 1.0,
            differential: 0.0,
            rhs: value,
        }
    }
}

impl OpAmpModel {
    pub(super) fn linear_drive(&self, previous: f64, step: f64) -> DriveConstraint {
        let memory = self
            .angular_bandwidth()
            .map_or(0.0, |omega| (omega * step).recip());
        DriveConstraint {
            drive: self.inverse_gain() + memory,
            differential: -1.0,
            rhs: memory * previous,
        }
    }

    pub(super) fn drive_constraint(
        &self,
        differential: f64,
        drive: f64,
        previous: f64,
        step: f64,
        seed: bool,
    ) -> DriveConstraint {
        let linear = self.linear_drive(previous, step);
        let Some([negative, positive]) = self.slew_bounds() else {
            return linear;
        };
        if let Some(omega) = self.angular_bandwidth() {
            let rate = omega * (-self.inverse_gain()).mul_add(drive, differential);
            if rate > positive {
                DriveConstraint::held(positive.mul_add(step, previous))
            } else if rate < negative {
                DriveConstraint::held(negative.mul_add(step, previous))
            } else {
                linear
            }
        } else {
            let low = negative.mul_add(step, previous);
            let high = positive.mul_add(step, previous);
            let requested = self
                .gain()
                .map_or(drive + differential, |gain| gain * differential);
            if requested > high || seed && differential > 0.0 {
                DriveConstraint::held(high)
            } else if requested < low || seed && differential < 0.0 {
                DriveConstraint::held(low)
            } else if seed {
                DriveConstraint::held(previous)
            } else {
                linear
            }
        }
    }

    fn exact_coefficients(&self, bias: f64, feedback: f64) -> Option<DriveFlow> {
        let restoring = self.inverse_gain() - feedback;
        if !restoring.is_finite() || restoring < 0.0 || !bias.is_finite() {
            return None;
        }
        let slew = self
            .slew_bounds()
            .unwrap_or([f64::NEG_INFINITY, f64::INFINITY]);
        if let Some(omega) = self.angular_bandwidth() {
            Some(DriveFlow::Pole {
                bias: omega * bias,
                decay: omega * restoring,
                slew,
            })
        } else if restoring > 0.0 {
            Some(DriveFlow::Slew {
                target: bias / restoring,
                slew,
            })
        } else {
            None
        }
    }
}

enum DriveFlow {
    Pole {
        bias: f64,
        decay: f64,
        slew: [f64; 2],
    },
    Slew {
        target: f64,
        slew: [f64; 2],
    },
}

impl DriveFlow {
    fn advance(&self, previous: f64, step: f64) -> Option<f64> {
        let value = match *self {
            Self::Slew {
                target,
                slew: [negative, positive],
            } => previous + (target - previous).clamp(negative * step, positive * step),
            Self::Pole {
                bias,
                decay,
                slew: [negative, positive],
            } => {
                let rate = (-decay).mul_add(previous, bias);
                if decay == 0.0 {
                    rate.clamp(negative, positive).mul_add(step, previous)
                } else {
                    let bounded = rate.clamp(negative, positive);
                    let ramp = if rate == bounded {
                        0.0
                    } else {
                        ((rate - bounded) / bounded / decay).min(step)
                    };
                    let curved = step - ramp;
                    let delta = (-decay * curved).exp_m1();
                    let rise = if delta == 0.0 {
                        bounded * curved
                    } else {
                        -bounded * (delta / decay)
                    };
                    bounded.mul_add(ramp, previous) + rise
                }
            }
        };
        value.is_finite().then_some(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrequencyConditions {
    pub positive_rail_v: f64,
    pub negative_rail_v: f64,
    pub temperature_c: f64,
    pub load_ohms: f64,
    pub closed_loop_gain: f64,
    pub output_bias_v: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrequencySample {
    pub frequency_hz: f64,
    pub output_peak_to_peak_v: Option<f64>,
    pub region: Region,
    pub status: SwingStatus,
}

/// Steady-state sine envelope in a noninverting fixture with ideal feedback
/// attenuation and a ground-referenced resistive load.
pub fn maximum_undistorted_swing(
    settings: &OpAmpSettings,
    conditions: FrequencyConditions,
    frequencies_hz: &[f64],
) -> Vec<FrequencySample> {
    let settings = OpAmpModel(*settings);
    let rails = [conditions.positive_rail_v, conditions.negative_rail_v];
    let bias = conditions.output_bias_v;
    let limits = settings.limits(rails);
    let common_mode = settings.common_mode_range(rails);
    let feedback = conditions.closed_loop_gain.recip();
    let dc_common_gain = feedback + 0.5 * settings.inverse_gain();
    let supported = limits.valid()
        && common_mode.is_none_or(valid_interval)
        && conditions.temperature_c.is_finite()
        && bias.is_finite()
        && conditions.load_ohms.is_finite()
        && conditions.load_ohms > 0.0
        && conditions.closed_loop_gain.is_finite()
        && conditions.closed_loop_gain >= 1.0;
    frequencies_hz
        .iter()
        .map(|&frequency_hz| {
            let omega = TAU * frequency_hz;
            let mut sample = FrequencySample {
                frequency_hz,
                output_peak_to_peak_v: None,
                region: Region::Linear,
                status: SwingStatus::Unsupported,
            };
            if !supported || !omega.is_finite() || omega <= 0.0 {
                return sample;
            }
            let mut peak = f64::INFINITY;
            let mut bound = |available: f64, region: Region| {
                if available < peak {
                    peak = available;
                    sample.region = region;
                }
            };
            if let Some([low, high]) = limits.voltage {
                bound(high - bias, Region::HighSwing);
                bound(bias - low, Region::LowSwing);
            }
            if let Some([sink, source]) = limits.current {
                bound(
                    source.mul_add(conditions.load_ohms, -bias),
                    Region::SourceLimit,
                );
                bound(
                    (-sink).mul_add(conditions.load_ohms, bias),
                    Region::SinkLimit,
                );
            }
            if let Some([negative, positive]) = settings.slew_bounds() {
                bound(positive / omega, Region::PositiveSlew);
                bound(-negative / omega, Region::NegativeSlew);
            }
            if let Some([low, high]) = common_mode {
                let quadrature = settings
                    .angular_bandwidth()
                    .map_or(0.0, |bandwidth| 0.5 * omega / bandwidth);
                let ac_common_gain = dc_common_gain.hypot(quadrature);
                let common_bias = dc_common_gain * bias;
                bound(
                    (high - common_bias) / ac_common_gain,
                    Region::HighCommonMode,
                );
                bound((common_bias - low) / ac_common_gain, Region::LowCommonMode);
            }
            sample.status = if peak < 0.0 {
                SwingStatus::Infeasible
            } else if (2.0 * peak).is_finite() {
                sample.output_peak_to_peak_v = Some(2.0 * peak);
                SwingStatus::Bounded
            } else {
                SwingStatus::Unbounded
            };
            sample
        })
        .collect()
}

pub(super) struct ExactDrive {
    branch: usize,
    flow: DriveFlow,
    bias: Vec<f64>,
    response: Vec<f64>,
    guard: Option<DriveGuard>,
}

struct DriveGuard {
    current: [f64; 2],
    rails: [[f64; 2]; 2],
}

impl DriveGuard {
    fn allows(&self, model: &OpAmpModel, drive: f64) -> bool {
        let evaluate = |[bias, response]: [f64; 2]| response.mul_add(drive, bias);
        model.can_track_drive(drive, -evaluate(self.current), self.rails.map(evaluate))
    }
}

impl ExactDrive {
    pub(super) fn new(base: &Matrix, branches: &[Option<Branch>]) -> Option<Self> {
        let branch = branches.iter().position(|branch| {
            branch
                .as_ref()
                .is_some_and(|branch| branch.op_amp_drive.is_some())
        })?;
        let amplifier = branches[branch].as_ref()?;
        let model = amplifier.op_amp.as_ref()?;
        if !branches.iter().enumerate().all(|(index, entry)| {
            let Some(entry) = entry else { return true };
            index == branch || super::exact::linear_algebraic(entry)
        }) {
            return None;
        }
        let drive = amplifier.op_amp_drive?;
        let mut clamped = base.clone();
        clamped.add(Some(drive), Some(drive), 1.0);
        if model.has_limits() {
            amplifier.stamp_op_amp(&mut clamped, Constraint::TrackDrive);
        }
        let mut factor = clamped.factor_cached()?;
        let mut rhs = vec![0.0; base.size()];
        let mut bias = vec![0.0; base.size()];
        let mut response = vec![0.0; base.size()];
        let mut correction = vec![0.0; base.size()];
        for branch in branches.iter().flatten() {
            if let Some(source) = branch.source {
                rhs[source] = branch.source_voltage(0.0);
            }
            if matches!(branch.kind, Part::Current | Part::Ohmmeter) {
                stamp_current(&mut rhs, branch.terminals, branch.history(false));
            }
        }
        if !factor.solve_checked(&clamped, &rhs, &mut bias, &mut correction) {
            return None;
        }
        rhs.fill(0.0);
        rhs[drive] = 1.0;
        if !factor.solve_checked(&clamped, &rhs, &mut response, &mut correction) {
            return None;
        }
        let flow = model.exact_coefficients(
            difference(amplifier.controls, &bias),
            difference(amplifier.controls, &response),
        )?;
        let guard = model.has_limits().then(|| {
            let projection = |pin: Option<usize>| pin.map_or([0.0; 2], |i| [bias[i], response[i]]);
            DriveGuard {
                current: projection(amplifier.source),
                rails: amplifier.op_amp_rails.map(projection),
            }
        });
        Some(Self {
            branch,
            flow,
            bias,
            response,
            guard,
        })
    }

    pub(super) fn advance(
        &self,
        branches: &[Option<Branch>],
        candidate: &mut [f64],
        dt: f64,
    ) -> bool {
        let amplifier = branches[self.branch].as_ref().unwrap();
        let previous = amplifier.state[0];
        let Some(drive) = self.flow.advance(previous, dt) else {
            return false;
        };
        if let Some(guard) = &self.guard {
            let model = amplifier.op_amp.as_ref().unwrap();
            // The single-state trajectory is monotone and the bounds and
            // terminal quantities are affine in drive, so both endpoints
            // certify the whole interval.
            if !guard.allows(model, previous) || !guard.allows(model, drive) {
                return false;
            }
        }
        candidate
            .iter_mut()
            .zip(&self.bias)
            .zip(&self.response)
            .all(|((output, bias), response)| {
                *output = response.mul_add(drive, *bias);
                output.is_finite()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lm101a() -> OpAmpSettings {
        OpAmpSettings::from_preset(Preset::Lm101a)
    }

    // Model voltage at a sampled output current, or None where the fixture
    // reports the current infeasible. The swing envelope is flat up to the
    // current limit, so the nearest sample is exact away from the knee.
    fn swing_voltage_at(series: &[SwingSample], current_a: f64) -> Option<f64> {
        series
            .iter()
            .min_by(|left, right| {
                (left.output_current_a - current_a)
                    .abs()
                    .total_cmp(&(right.output_current_a - current_a).abs())
            })
            .and_then(|sample| sample.output_voltage_v)
    }

    #[test]
    fn lm101a_preset_matches_its_documented_source_points() {
        let settings = lm101a();
        assert_eq!(settings.source_preset(), Some(Preset::Lm101a));
        assert_eq!(settings.preset(), Some(Preset::Lm101a));
        assert_eq!(settings.value(Parameter::Gain), 160_000.0);
        assert_eq!(settings.value(Parameter::HighHeadroom), 0.8);
        assert_eq!(settings.value(Parameter::LowHeadroom), 0.8);
        assert_eq!(settings.value(Parameter::HighCommonModeHeadroom), 0.0);
        assert_eq!(settings.value(Parameter::LowCommonModeHeadroom), 2.0);
        assert_eq!(settings.value(Parameter::SourceLimit), 0.025);
        assert_eq!(settings.value(Parameter::SinkLimit), 0.025);
        assert_eq!(settings.value(Parameter::UnityGainBandwidth), 1e6);
        assert_eq!(settings.value(Parameter::PositiveSlewRate), 0.5);
        assert_eq!(settings.value(Parameter::NegativeSlewRate), 0.5);
        for effect in Effect::ALL {
            assert!(settings.enabled(effect), "{effect:?} disabled");
        }

        let preview = output_swing(
            &settings,
            SwingConditions {
                positive_rail_v: 15.0,
                negative_rail_v: -15.0,
                temperature_c: 25.0,
            },
            0.03,
            3001,
        );
        // The reference magnitudes cover both polarities: the sink series
        // must mirror the source series at the same currents.
        assert_eq!(preview.source.len(), preview.sink.len());
        for (index, source) in preview.source.iter().enumerate() {
            let sink = preview.sink[preview.sink.len() - 1 - index];
            assert!(
                (source.output_current_a + sink.output_current_a).abs() < 1e-12,
                "mirror mismatch at {index}"
            );
            assert!(
                (source.output_voltage_v.unwrap_or(0.0)
                    - sink.output_voltage_v.unwrap_or(0.0).abs())
                .abs()
                    < 1e-12,
                "mirror voltage mismatch at {index}"
            );
        }
        let mut low_error = 0.0_f64;
        let mut full_error = 0.0_f64;
        for (milliamps, reference) in LM101A_SWING_REFERENCE {
            let current_a = milliamps * 1e-3;
            let fitted = swing_voltage_at(&preview.source, current_a);
            match fitted {
                Some(voltage) => {
                    let error = (voltage - reference).abs();
                    if milliamps <= 13.0 {
                        low_error = low_error.max(error);
                    }
                    full_error = full_error.max(error);
                }
                None => assert!(
                    milliamps > 25.0,
                    "{milliamps} mA is infeasible in the model but inside the reference curve"
                ),
            }
            let sink = swing_voltage_at(&preview.sink, -current_a);
            assert_eq!(
                fitted.map(f64::abs),
                sink.map(f64::abs),
                "{milliamps} mA differs between polarities"
            );
        }
        // The rectangular envelope matches the reference within 0.8 V while
        // the output stage holds its low-current swing (up to 13 mA); past
        // that the reference folds back toward the 25 mA short-circuit
        // limit while the model holds 14.2 V until its current limit.
        assert!(low_error < 0.81, "{low_error} V");
        assert!(full_error < 3.11, "{full_error} V");
        println!(
            "LM101A fit errors: {low_error:.3} V up to 13 mA, {full_error:.3} V up to 24 mA; points past 25 mA are infeasible in the model"
        );
    }

    #[test]
    fn lm101a_large_signal_swing_compares_with_ti_figure_23() {
        let conditions = FrequencyConditions {
            positive_rail_v: 15.0,
            negative_rail_v: -15.0,
            temperature_c: 25.0,
            load_ohms: 2000.0,
            closed_loop_gain: 1.0,
            output_bias_v: 0.0,
        };
        // Read from TI SNOSBS0D Figure 23, single-pole C1 = 30 pF at ±15 V
        // and 25 °C. The plotted swing is peak voltage (±V).
        let anchors = [
            (1_000.0, 14.4, 1.55),
            (10_000.0, 6.6, 1.55),
            (20_000.0, 3.7, 0.50),
            (100_000.0, 0.8, 0.20),
        ];
        let frequencies = anchors.map(|(frequency, _, _)| frequency);
        let samples = maximum_undistorted_swing(&lm101a(), conditions, &frequencies);
        for (sample, (frequency, reference_peak, tolerance)) in samples.into_iter().zip(anchors) {
            assert_eq!(sample.status, SwingStatus::Bounded);
            let model_peak = sample.output_peak_to_peak_v.unwrap() / 2.0;
            let error = (model_peak - reference_peak).abs();
            assert!(
                error <= tolerance,
                "{frequency} Hz: {model_peak:.2} V peak, TI Figure 23 about {reference_peak:.1} V"
            );
            println!(
                "LM101A {frequency:>6.0} Hz: {model_peak:.2} V peak, TI {reference_peak:.1} V, error {error:.2} V"
            );
        }
    }

    #[test]
    fn lm101a_large_signal_response_follows_the_30pf_slew_rate() {
        let settings = lm101a();
        let conditions = FrequencyConditions {
            positive_rail_v: 15.0,
            negative_rail_v: -15.0,
            temperature_c: 25.0,
            load_ohms: 2000.0,
            closed_loop_gain: 1.0,
            output_bias_v: 0.0,
        };
        let samples =
            maximum_undistorted_swing(&settings, conditions, &[100.0, 1000.0, 8000.0, 100_000.0]);
        // At low frequency the unity-gain fixture is capped at 26 Vpp by the
        // −13 V input common-mode floor, not by the 14.2 V swing; past the
        // slew corner the response follows 0.5 V/µs exactly.
        for (sample, expected, region) in [
            (samples[0], 26.0, Region::LowCommonMode),
            (samples[1], 26.0, Region::LowCommonMode),
            (
                samples[2],
                0.5e6 / (std::f64::consts::PI * 8000.0),
                Region::PositiveSlew,
            ),
            (
                samples[3],
                0.5e6 / (std::f64::consts::PI * 100_000.0),
                Region::PositiveSlew,
            ),
        ] {
            assert_eq!(sample.status, SwingStatus::Bounded);
            assert_eq!(sample.region, region);
            let voltage = sample.output_peak_to_peak_v.unwrap();
            assert!(
                (voltage - expected).abs() < 0.05,
                "{} Hz: {voltage} Vpp vs {expected} Vpp",
                sample.frequency_hz
            );
        }
        // Full-power bandwidth at 20 Vpp from the 0.5 V/µs slew rate.
        let scan: Vec<_> = (0..200)
            .map(|index| 100.0 * 10_f64.powf(3.0 * index as f64 / 199.0))
            .collect();
        let swept = maximum_undistorted_swing(&settings, conditions, &scan);
        let crossing = swept
            .iter()
            .find(|sample| sample.output_peak_to_peak_v.is_some_and(|v| v < 20.0))
            .map(|sample| sample.frequency_hz)
            .unwrap();
        assert!(
            (7500.0..=8500.0).contains(&crossing),
            "full-power bandwidth at 20 Vpp: {crossing} Hz"
        );
        println!(
            "LM101A large-signal response: 26.0 Vpp at 100 Hz, full-power bandwidth {crossing:.0} Hz at 20 Vpp"
        );
    }
}
