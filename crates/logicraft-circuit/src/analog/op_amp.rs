use std::ops::RangeInclusive;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Preset {
    Ideal,
    Generic,
    Lm101a,
}

impl Preset {
    pub const ALL: [Self; 3] = [Self::Ideal, Self::Generic, Self::Lm101a];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ideal => "Ideal",
            Self::Generic => "Generic",
            Self::Lm101a => "LM101A",
        }
    }

    fn id(self) -> u32 {
        match self {
            Self::Ideal => 1,
            Self::Generic => 2,
            Self::Lm101a => 3,
        }
    }

    fn from_id(id: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.id() == id)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Effect {
    FiniteGain = 0,
    OutputSwing = 1,
    CurrentLimit = 2,
    CommonMode = 3,
    Bandwidth = 4,
    SlewRate = 5,
}

impl Effect {
    pub fn library_key(self) -> &'static str {
        match self {
            Self::FiniteGain => "FiniteGain",
            Self::OutputSwing => "OutputSwing",
            Self::CurrentLimit => "CurrentLimit",
            Self::CommonMode => "CommonMode",
            Self::Bandwidth => "Bandwidth",
            Self::SlewRate => "SlewRate",
        }
    }

    pub const ALL: [Self; 6] = [
        Self::FiniteGain,
        Self::OutputSwing,
        Self::CurrentLimit,
        Self::CommonMode,
        Self::Bandwidth,
        Self::SlewRate,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::FiniteGain => "Finite open-loop gain",
            Self::OutputSwing => "Output swing",
            Self::CurrentLimit => "Output current limiting",
            Self::CommonMode => "Input common-mode range",
            Self::Bandwidth => "Small-signal bandwidth",
            Self::SlewRate => "Slew-rate limiting",
        }
    }

    pub fn parameters(self) -> &'static [Parameter] {
        use Parameter::*;
        match self {
            Self::FiniteGain => &[Gain],
            Self::OutputSwing => &[HighHeadroom, LowHeadroom],
            Self::CurrentLimit => &[SourceLimit, SinkLimit],
            Self::CommonMode => &[HighCommonModeHeadroom, LowCommonModeHeadroom],
            Self::Bandwidth => &[UnityGainBandwidth],
            Self::SlewRate => &[PositiveSlewRate, NegativeSlewRate],
        }
    }

    pub fn mask(self) -> u8 {
        1 << self as u8
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Parameter {
    Gain,
    HighHeadroom,
    LowHeadroom,
    SourceLimit,
    SinkLimit,
    HighCommonModeHeadroom,
    LowCommonModeHeadroom,
    UnityGainBandwidth,
    PositiveSlewRate,
    NegativeSlewRate,
}

impl Parameter {
    pub fn library_key(self) -> &'static str {
        match self {
            Self::Gain => "Gain",
            Self::HighHeadroom => "HighHeadroom",
            Self::LowHeadroom => "LowHeadroom",
            Self::SourceLimit => "SourceLimit",
            Self::SinkLimit => "SinkLimit",
            Self::HighCommonModeHeadroom => "HighCommonModeHeadroom",
            Self::LowCommonModeHeadroom => "LowCommonModeHeadroom",
            Self::UnityGainBandwidth => "UnityGainBandwidth",
            Self::PositiveSlewRate => "PositiveSlewRate",
            Self::NegativeSlewRate => "NegativeSlewRate",
        }
    }

    pub const ALL: [Self; 10] = [
        Self::Gain,
        Self::HighHeadroom,
        Self::LowHeadroom,
        Self::SourceLimit,
        Self::SinkLimit,
        Self::HighCommonModeHeadroom,
        Self::LowCommonModeHeadroom,
        Self::UnityGainBandwidth,
        Self::PositiveSlewRate,
        Self::NegativeSlewRate,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Gain => "Open-loop gain",
            Self::HighHeadroom | Self::HighCommonModeHeadroom => "High headroom",
            Self::LowHeadroom | Self::LowCommonModeHeadroom => "Low headroom",
            Self::SourceLimit => "Source limit",
            Self::SinkLimit => "Sink limit",
            Self::UnityGainBandwidth => "Unity-gain BW",
            Self::PositiveSlewRate => "Positive rate",
            Self::NegativeSlewRate => "Negative rate",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Self::Gain => "V/V",
            Self::HighHeadroom
            | Self::LowHeadroom
            | Self::HighCommonModeHeadroom
            | Self::LowCommonModeHeadroom => "V",
            Self::SourceLimit | Self::SinkLimit => "A",
            Self::UnityGainBandwidth => "Hz",
            Self::PositiveSlewRate | Self::NegativeSlewRate => "V/µs",
        }
    }

    pub fn range(self) -> RangeInclusive<f64> {
        match self {
            Self::Gain => 1.0..=1e8,
            Self::HighHeadroom
            | Self::LowHeadroom
            | Self::HighCommonModeHeadroom
            | Self::LowCommonModeHeadroom => 0.0..=1e4,
            Self::SourceLimit | Self::SinkLimit => 1e-9..=1e3,
            Self::UnityGainBandwidth => 1e-3..=1e10,
            Self::PositiveSlewRate | Self::NegativeSlewRate => 1e-6..=1e4,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OpAmpSettings {
    values: [u64; Parameter::ALL.len()],
    source_id: u32,
    revision: u16,
    effects: u8,
    custom: bool,
}

pub struct Encoding {
    pub source: u32,
    pub revision: u16,
    pub effects: u8,
    pub custom: bool,
    pub values: [f64; 5],
    pub common_mode_headroom: Option<[f64; 2]>,
    pub dynamics: Option<[f64; 3]>,
}

const DEFAULT_DYNAMICS: [f64; 3] = [1e6, 0.5, 0.5];
const DEFAULT_COMMON_MODE_HEADROOM: [f64; 2] = [2.0; 2];

impl Default for OpAmpSettings {
    fn default() -> Self {
        Self::from_preset(Preset::Ideal)
    }
}

impl OpAmpSettings {
    pub fn from_preset(preset: Preset) -> Self {
        let crate::model_library::Model::OpAmp(model) =
            crate::model_library::builtin(crate::model_library::Family::OpAmp, preset.id())
        else {
            unreachable!()
        };
        model
    }

    pub fn library_id(self) -> u32 {
        self.source_id
    }

    pub fn library_revision(self) -> u16 {
        self.revision
    }

    pub fn with_library_preset(mut self, id: u32, revision: u16) -> Self {
        self.source_id = id;
        self.revision = revision;
        self.custom = false;
        self
    }

    pub fn preset(&self) -> Option<Preset> {
        let preset = self.source_preset()?;
        (!self.custom && *self == Self::from_preset(preset)).then_some(preset)
    }

    pub fn source_preset(&self) -> Option<Preset> {
        Preset::from_id(self.source_id)
    }

    pub fn enabled(&self, effect: Effect) -> bool {
        self.effects & effect.mask() != 0
    }

    pub fn set_enabled(&mut self, effect: Effect, enabled: bool) {
        if enabled != self.enabled(effect) {
            self.effects ^= effect.mask();
            self.custom = true;
        }
    }

    pub fn disable_all(&mut self) {
        if self.effects != 0 {
            self.effects = 0;
            self.custom = true;
        }
    }

    pub fn reset_preset(&mut self) -> bool {
        if let Some(preset) = self.source_preset() {
            *self = Self::from_preset(preset);
            true
        } else {
            false
        }
    }

    pub fn value(&self, parameter: Parameter) -> f64 {
        f64::from_bits(self.values[parameter as usize])
    }

    pub fn set_value(&mut self, parameter: Parameter, value: f64) -> Result<(), &'static str> {
        if !parameter.range().contains(&value) {
            return Err("The value is outside the model parameter range.");
        }
        let saved = &mut self.values[parameter as usize];
        if *saved != value.to_bits() {
            *saved = value.to_bits();
            self.custom = true;
        }
        Ok(())
    }

    pub fn encoding(&self) -> Encoding {
        let [
            gain,
            high,
            low,
            source,
            sink,
            common_high,
            common_low,
            bandwidth,
            positive,
            negative,
        ] = self.values.map(f64::from_bits);
        let common_mode = [common_high, common_low];
        let dynamics = [bandwidth, positive, negative];
        let include_dynamics = self.is_dynamic() || dynamics != DEFAULT_DYNAMICS;
        let include_common_mode = self.enabled(Effect::CommonMode)
            || common_mode.map(f64::to_bits) != DEFAULT_COMMON_MODE_HEADROOM.map(f64::to_bits);
        Encoding {
            source: self.source_id,
            revision: self.revision,
            effects: self.effects,
            custom: self.custom,
            values: [gain, high, low, source, sink],
            common_mode_headroom: include_common_mode.then_some(common_mode),
            dynamics: include_dynamics.then_some(dynamics),
        }
    }

    pub fn from_encoding(encoding: Encoding) -> Option<Self> {
        let Encoding {
            source,
            revision,
            effects,
            custom,
            values,
            common_mode_headroom,
            dynamics,
        } = encoding;
        let [gain, high, low, source_limit, sink_limit] = values;
        let [common_high, common_low] =
            common_mode_headroom.unwrap_or(DEFAULT_COMMON_MODE_HEADROOM);
        let [bandwidth, positive, negative] = dynamics.unwrap_or(DEFAULT_DYNAMICS);
        let values = [
            gain,
            high,
            low,
            source_limit,
            sink_limit,
            common_high,
            common_low,
            bandwidth,
            positive,
            negative,
        ];
        let dynamic_effects = Effect::Bandwidth.mask() | Effect::SlewRate.mask();
        if (effects & Effect::CommonMode.mask() != 0 && common_mode_headroom.is_none())
            || (effects & dynamic_effects != 0 && dynamics.is_none())
        {
            return None;
        }
        Self::from_values(source, revision, effects, custom, values)
    }

    pub fn from_values(
        source: u32,
        revision: u16,
        effects: u8,
        custom: bool,
        values: [f64; Parameter::ALL.len()],
    ) -> Option<Self> {
        let supported = Effect::ALL
            .into_iter()
            .fold(0, |mask, effect| mask | effect.mask());
        if effects & !supported != 0
            || !Parameter::ALL
                .iter()
                .zip(values)
                .all(|(&parameter, value)| parameter.range().contains(&value))
        {
            return None;
        }
        Some(Self {
            source_id: source,
            revision,
            effects,
            custom,
            values: values.map(f64::to_bits),
        })
    }
    pub fn is_dynamic(&self) -> bool {
        self.enabled(Effect::Bandwidth) || self.enabled(Effect::SlewRate)
    }

    pub fn requires_supplies(&self) -> bool {
        self.enabled(Effect::OutputSwing) || self.enabled(Effect::CommonMode)
    }
}
