//! Nominal wire and cable values for the analog component Inspector.

use super::{Parameters, Part};

/// Gauge choices shown in the wire preset menu.
pub const AWG_PRESETS: [u8; 11] = [10, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30];

/// Bare round conductor at 20 °C. AWG follows the standard diameter progression.
pub fn awg_resistance(gauge: u8, material: Conductor) -> f64 {
    let diameter_m = 0.000_127 * 92_f64.powf((36.0 - f64::from(gauge)) / 39.0);
    let area = std::f64::consts::FRAC_PI_4 * diameter_m * diameter_m;
    material.resistivity() / area
}

#[derive(Clone, Copy)]
pub enum Conductor {
    Copper,
    Aluminium,
}

impl Conductor {
    pub const ALL: [(Self, &str); 2] = [(Self::Copper, "Copper"), (Self::Aluminium, "Aluminium")];

    fn resistivity(self) -> f64 {
        match self {
            Self::Copper => 1.7241e-8,
            Self::Aluminium => 2.8264e-8,
        }
    }
}

pub struct CablePreset {
    pub number: &'static str,
    pub name: &'static str,
    resistance: [f64; 2],
    inductance: f64,
    capacitance: f64,
    impedance: f64,
    delay: f64,
    loss_at_1_mhz: f64,
}

/// Belden product datasheets, metric nominal specifications. For 9201, derive
/// loop inductance from Z₀ and capacitance and delay from velocity factor.
pub const CABLES: [CablePreset; 2] = [
    CablePreset {
        number: "1505A",
        name: "Belden 1505A · RG-59",
        resistance: [0.03281, 0.0124678],
        inductance: 0.351067,
        capacitance: 53.4803,
        impedance: 75.0,
        delay: 4.068,
        loss_at_1_mhz: 0.00984,
    },
    CablePreset {
        number: "9201",
        name: "Belden 9201 · RG-58",
        resistance: [0.0338, 0.023],
        inductance: 0.252824,
        capacitance: 93.5,
        impedance: 52.0,
        delay: 1e9 / (0.66 * 299_792_458.0),
        loss_at_1_mhz: 0.3 / 30.48,
    },
];

impl CablePreset {
    /// Populates editable parameters, leaving the physical length as entered.
    pub fn apply(&self, part: Part, analog: &mut Parameters) {
        let fields: &[f64] = match part {
            Part::Cable => &[
                self.resistance[0],
                self.resistance[1],
                self.inductance,
                self.capacitance,
            ],
            Part::DistributedCable => &[self.impedance, self.delay, self.loss_at_1_mhz],
            _ => return,
        };
        for (index, &value) in fields.iter().enumerate() {
            analog.set_extra(part, index, value);
        }
    }
}
