//! Ordered entries in the digital property inspector.

use super::has_value_field;
use crate::circuit::{Kind, Node};
use crate::terminal::KeyboardMode;

macro_rules! inspector_entries {
    (
        $(#[$attribute:meta])*
        $visibility:vis enum $name:ident ($node:ident, $kind:ident) {
            $( $entry:ident => $applies:expr ),+ $(,)?
        }
    ) => {
        $(#[$attribute])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        $visibility enum $name {
            $( $entry, )+
        }

        impl $name {
            $visibility const ORDER: &[Self] = &[$(Self::$entry),+];

            $visibility fn applies(self, $node: &Node) -> bool {
                let $kind = $node.kind;
                match self {
                    $( Self::$entry => $applies, )+
                }
            }
        }
    };
}

inspector_entries! {
    /// Property rows in the order shown on the card.
    pub(in crate::workbench) enum Row(node, kind) {
        Label => true,

        // The shape of the data the component handles.
        BitWidth => kind.width_editable(),
        OutputWidth => kind == Kind::BitExtend,
        Inputs => kind.fan_in(),
        Selector => {
            kind.has_selector() || matches!(kind, Kind::BitSelect | Kind::PinPriorityEncoder)
        },
        AddressWidth => kind.writable_memory() || kind.read_only_memory(),
        Splitter => node.splitter.is_some(),

        // The behaviour of one family.
        Clock => kind == Kind::Clock,
        Button => kind.button(),
        Display => kind.display(),
        Matrix => kind == Kind::MatrixDisplay,
        Terminal => matches!(kind, Kind::Terminal | Kind::ParallelTerminal),
        Keyboard => kind == Kind::Keyboard,
        Keypad => kind == Kind::DigitKeypad,
        BaudRate => {
            kind == Kind::Terminal
                || kind == Kind::Keyboard && node.terminal.keyboard_mode == KeyboardMode::Uart
        },
        Speaker => kind == Kind::Speaker,
        Delay => matches!(kind, Kind::PropagationDelay | Kind::DelayedBuffer),
        Shift => kind == Kind::Shift,
        ToggleInput => kind == Kind::TFlipFlop,
        Signed => kind.signed_arithmetic(),
        CountLimit => kind == Kind::CounterPreset,
        Driver => kind == Kind::Driver,
        ResetLevel => kind == Kind::StartupReset,
        Blown => kind.can_blow(),
        SdCapacity => kind == Kind::SdCard,
        Rectangle => kind == Kind::Rectangle,

        // The value the component shows or stores.
        NumberFormat => kind.number_format(),
        Value => has_value_field(node),
        InputPin => kind == Kind::Input,
        SwitchMemory => kind == Kind::DipSwitch,

        // The symbol on the canvas.
        LightColor => kind.light_color(),
        ChipView => node.supports_chip_view() || node.module.is_some(),
        PinLayout => node.supports_pin_layout(),
        PinSpacing => kind == Kind::BusTransceiver || node.package().is_some(),
    }
}

impl Row {
    /// Native keys edited by this row, using the same applicability as the UI.
    pub(in crate::workbench) fn native_fields(self, node: &Node) -> &'static [&'static str] {
        if !self.applies(node) {
            return &[];
        }
        match self {
            Self::Label => &["label"],
            Self::BitWidth => &["bits"],
            Self::OutputWidth => &["outputBits"],
            Self::Inputs => &["inputs"],
            Self::Selector if node.kind == Kind::PinPriorityEncoder => &["selectorBits"],
            Self::Selector => &["selectorBits", "flipSelector"],
            Self::AddressWidth => &["addressBits"],
            Self::Splitter => &["splitter"],
            Self::Clock => &["frequency", "duty", "realtime", "initial"],
            Self::Button => &["buttonMode", "activeLow", "buttonCycles"],
            Self::Display if node.kind == Kind::SevenSegment => &[
                "size",
                "commonPin",
                "commonAnode",
                "segmentBus",
                "decimalPoint",
                "segmentsActiveLow",
            ],
            Self::Display => &["size"],
            Self::Matrix => &["matrix"],
            Self::Terminal | Self::Keyboard | Self::BaudRate => &["terminal"],
            Self::Keypad => &["keypadMode"],
            Self::Speaker => &["volume", "speakerBufferMs"],
            Self::Delay => &["delayCycles"],
            Self::Shift => &["shiftRight", "shiftMode", "signed"],
            Self::ToggleInput => &["enable"],
            Self::Signed if node.kind == Kind::DigitalDivide => &["signed", "remainderPositive"],
            Self::Signed => &["signed"],
            Self::CountLimit => &["countMax"],
            Self::Driver => &["selectActiveLow", "invertOutput", "flipSelector"],
            Self::ResetLevel => &["invertOutput"],
            Self::Blown | Self::Value => &["initial"],
            Self::SdCapacity => &["sdSizeMiB", "sdImage"],
            Self::Rectangle => &["dimensions", "stroke", "strokeWidth", "fill"],
            Self::NumberFormat => &["numberFormat"],
            Self::InputPin => &["highZ", "threeState", "bidirectional"],
            Self::SwitchMemory => &["rememberSwitches"],
            Self::LightColor => &["color"],
            Self::ChipView => &["chipView"],
            Self::PinLayout => &["pinLayout"],
            Self::PinSpacing if node.kind == Kind::BusTransceiver => &["busSpacing"],
            Self::PinSpacing => &["pinSpacing"],
        }
    }
}

inspector_entries! {
    /// Component-specific blocks below the property card.
    pub(super) enum Group(node, kind) {
        RomContents => kind.read_only_memory() && !node.unsupported_options,
        KeyMatrix => kind == Kind::Keyboard && node.terminal.keyboard_mode == KeyboardMode::Matrix,
        SdImage => kind == Kind::SdCard,
    }
}
