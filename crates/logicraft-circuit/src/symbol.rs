use crate::Point;
use crate::package::DEFAULT_PIN_SPACING;
use std::collections::BTreeMap;

/// How a circuit is drawn when another circuit uses it as a subcircuit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SymbolLayout {
    #[default]
    Default,
    Simple,
    Dil,
    Custom,
    /// A layout named by an imported file that this application does not draw.
    Unsupported(String),
}

impl SymbolLayout {
    pub fn id(&self) -> &str {
        match self {
            Self::Default => "default",
            Self::Simple => "simple",
            Self::Dil => "dil",
            Self::Custom => "custom",
            Self::Unsupported(name) => name,
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id.to_ascii_lowercase().as_str() {
            "default" => Self::Default,
            "simple" => Self::Simple,
            "dil" => Self::Dil,
            "custom" => Self::Custom,
            _ => Self::Unsupported(id.into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub generic: bool,
    /// Only inputs and outputs marked with a durable port ID are public.
    pub explicit_ports: bool,
    pub layout: SymbolLayout,
    /// Body width in grid intervals.
    pub width: u16,
    /// Package pin count. Zero derives the count from the numbered pins.
    pub pin_count: u16,
    /// Rows between adjacent package pins.
    pub pin_spacing: u16,
    /// Pin positions for the custom layout, keyed by port label.
    pub custom_pins: BTreeMap<String, Point>,
}

impl Symbol {
    pub const WIDTH: std::ops::RangeInclusive<u16> = 2..=100;
    pub const DEFAULT_WIDTH: u16 = 3;
}

impl Default for Symbol {
    fn default() -> Self {
        Self {
            generic: false,
            explicit_ports: false,
            layout: SymbolLayout::Default,
            width: Self::DEFAULT_WIDTH,
            pin_count: 0,
            pin_spacing: DEFAULT_PIN_SPACING,
            custom_pins: BTreeMap::new(),
        }
    }
}
