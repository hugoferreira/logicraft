pub mod ram;
pub mod topology;

pub use crate::numeric::number;
pub use crate::{
    GRID, MAX_BUS_WIDTH, NumberFormat, Point, Signal, Symbol, SymbolLayout, Wire, connections, mask,
};

use crate::analog::{
    Parameters as AnalogParameters, Part as AnalogPart, Settings as AnalogSettings,
};
use crate::bus::{BitRange, Splitter};
use crate::displays::DisplaySettings;
use crate::keypad::{KEY_BITS, KeypadMode};
use crate::matrix::MatrixSettings;
use crate::package::{DEFAULT_PIN_SPACING, Package};
use crate::rom::RomImage;
use crate::sdcard::Settings as SdSettings;
use crate::subcircuit::Module;
use crate::terminal::{KeyboardMode, TerminalSettings};
use std::{collections::HashMap, path::Path, sync::Arc};

/// The fastest clock that follows wall time. A higher setting runs unpaced.
pub const MAX_PACED_CLOCK_HZ: u32 = 10_000_000;
/// Digital alternates a clock every floor(500,000 / frequency) microseconds
/// and runs it at maximum speed once that half-period reaches zero.
pub const DIGITAL_MAX_PACED_CLOCK_HZ: u32 = 500_000;
pub const RECTANGLE_SIZE: std::ops::RangeInclusive<i32> = 2..=50_000;
pub const MAX_RECTANGLE_STROKE: u8 = 16;
pub const MAX_SELECTOR_BITS: u8 = 8;
pub const MAX_BIT_INDEX_BITS: u8 = 6;
pub const MAX_DELAY_CYCLES: u16 = 1024;
pub const BUTTON_CYCLES: std::ops::RangeInclusive<u16> = 1..=10_000;
pub const DEFAULT_SPEAKER_BUFFER_MS: u16 = 60;
pub const SPEAKER_BUFFER_MS: std::ops::RangeInclusive<u16> = 10..=250;
pub const OSCILLATION_LIMIT: usize = 1_000;
pub const OSCILLATION_GRACE: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Analog(AnalogPart),
    Input,
    Button,
    ResetButton,
    DipSwitch,
    Output,
    LedArray,
    MatrixDisplay,
    Terminal,
    DigitKeypad,
    Keyboard,
    Speaker,
    Clock,
    Constant,
    Ground,
    Power,
    PullUp,
    PullDown,
    Led,
    Probe,
    And,
    Or,
    Not,
    Xor,
    Nand,
    Nor,
    Xnor,
    Dff,
    DffAsync,
    JkFlipFlop,
    TFlipFlop,
    DLatch,
    SrLatch,
    ShiftRegister,
    RegisterBank,
    Sram,
    Buffer,
    DelayedBuffer,
    Mux,
    Demux,
    Decoder,
    PriorityEncoder,
    Add,
    Subtract,
    Multiply,
    Divide,
    Compare,
    Negate,
    BitCount,
    BitExtend,
    BitSelect,
    Shift,
    Counter,
    CounterPreset,
    Rom,
    SdCard,
    Mos6502,
    Driver,
    Register,
    Splitter,
    Tunnel,
    SevenSegment,
    HexDisplay,
    SixteenSegment,
    Subcircuit,
    Note,
    Rectangle,
    Test,
    PropagationDelay,
    Prng,
    PolarityLed,
    PinPriorityEncoder,
    DigitalDivide,
    StartupReset,
    DiodeForward,
    DiodeBackward,
    Fuse,
    NoConnect,
    RgbLed,
    LightBulb,
    SrFlipFlop,
    JkAsync,
    RomDual,
    LookupTable,
    RamAsync,
    RamDual,
    RamBlock,
    RamDualAccess,
    RamSingle,
    RamSelected,
    Eeprom,
    BusTransceiver,
    PowerCheck,
    ParallelTerminal,
    Other,
}

impl Kind {
    /// The logic function is invariant under a permutation of its input pins.
    pub fn has_interchangeable_inputs(self) -> bool {
        matches!(
            self,
            Self::And | Self::Nand | Self::Or | Self::Nor | Self::Xor | Self::Xnor
        )
    }

    pub const IO: &[Self] = &[
        Self::Input,
        Self::Button,
        Self::ResetButton,
        Self::DipSwitch,
        Self::Output,
        Self::LedArray,
        Self::MatrixDisplay,
        Self::Terminal,
        Self::DigitKeypad,
        Self::Keyboard,
        Self::Speaker,
        Self::Clock,
        Self::Constant,
        Self::Led,
        Self::Probe,
        Self::SevenSegment,
        Self::HexDisplay,
        Self::SixteenSegment,
        Self::StartupReset,
        Self::RgbLed,
        Self::LightBulb,
        Self::PolarityLed,
        Self::ParallelTerminal,
    ];
    pub const GATES: &[Self] = &[
        Self::And,
        Self::Or,
        Self::Not,
        Self::Xor,
        Self::Nand,
        Self::Nor,
        Self::Xnor,
    ];
    pub const ADVANCED: &[Self] = &[
        Self::Mux,
        Self::Demux,
        Self::Decoder,
        Self::PriorityEncoder,
        Self::Add,
        Self::Subtract,
        Self::Multiply,
        Self::Divide,
        Self::Compare,
        Self::Negate,
        Self::BitCount,
        Self::BitExtend,
        Self::BitSelect,
        Self::Shift,
        Self::Counter,
        Self::CounterPreset,
        Self::Rom,
        Self::SdCard,
        Self::Mos6502,
        Self::Driver,
        Self::Register,
        Self::Splitter,
        Self::Tunnel,
        Self::Dff,
        Self::DffAsync,
        Self::JkFlipFlop,
        Self::TFlipFlop,
        Self::DLatch,
        Self::SrLatch,
        Self::ShiftRegister,
        Self::RegisterBank,
        Self::Sram,
        Self::Buffer,
        Self::DelayedBuffer,
        Self::SrFlipFlop,
        Self::JkAsync,
        Self::RomDual,
        Self::LookupTable,
        Self::RamAsync,
        Self::RamDual,
        Self::RamBlock,
        Self::RamDualAccess,
        Self::RamSingle,
        Self::RamSelected,
        Self::PropagationDelay,
        Self::Prng,
        Self::PinPriorityEncoder,
        Self::DigitalDivide,
        Self::Eeprom,
        Self::BusTransceiver,
    ];
    pub const MORE: &[Self] = &[
        Self::Ground,
        Self::Power,
        Self::PullUp,
        Self::PullDown,
        Self::Note,
        Self::Rectangle,
        Self::DiodeForward,
        Self::DiodeBackward,
        Self::Fuse,
        Self::NoConnect,
        Self::PowerCheck,
    ];

    pub fn library_kinds() -> impl Iterator<Item = Self> {
        [Self::IO, Self::GATES, Self::ADVANCED, Self::MORE]
            .into_iter()
            .flatten()
            .copied()
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::ParallelTerminal => "Parallel terminal",
            Self::PowerCheck => "Power supply check",
            Self::BusTransceiver => "Bidirectional bus splitter",
            Self::Eeprom => "Parallel EEPROM",
            Self::PropagationDelay => "Propagation delay",
            Self::Prng => "Pseudo-random generator",
            Self::PolarityLed => "Polarity-sensitive LED",
            Self::PinPriorityEncoder => "Priority encoder (separate inputs)",
            Self::DigitalDivide => "Divider (signed or unsigned)",
            Self::StartupReset => "Startup reset",
            Self::DiodeForward => "Digital diode (forward)",
            Self::DiodeBackward => "Digital diode (backward)",
            Self::Fuse => "Fuse",
            Self::NoConnect => "No connect",
            Self::RgbLed => "RGB LED",
            Self::LightBulb => "Light bulb",
            Self::SrFlipFlop => "Clocked SR flip-flop",
            Self::JkAsync => "JK flip-flop with set and clear",
            Self::RomDual => "Dual-port ROM",
            Self::LookupTable => "Lookup table",
            Self::RamAsync => "Asynchronous RAM",
            Self::RamDual => "RAM with separate data pins",
            Self::RamBlock => "Block RAM",
            Self::RamDualAccess => "RAM with two read addresses",
            Self::RamSingle => "RAM with shared data bus",
            Self::RamSelected => "RAM with chip select",
            Self::Input => "Input",
            Self::Button => "Button",
            Self::ResetButton => "Reset button",
            Self::PullUp => "Pull-up",
            Self::PullDown => "Pull-down",
            Self::Buffer => "Buffer",
            Self::DelayedBuffer => "Delayed buffer",
            Self::JkFlipFlop => "JK flip-flop",
            Self::TFlipFlop => "T flip-flop",
            Self::DLatch => "D latch",
            Self::SrLatch => "SR latch",
            Self::ShiftRegister => "Shift register",
            Self::RegisterBank => "Register bank",
            Self::Sram => "SRAM",
            Self::DipSwitch => "DIP switch bank",
            Self::LedArray => "LED array",
            Self::MatrixDisplay => "LCD matrix display",
            Self::Terminal => "VT100 terminal",
            Self::DigitKeypad => "Digit keypad",
            Self::Keyboard => "Full keyboard",
            Self::Speaker => "Speaker",
            Self::Output => "Output",
            Self::Clock => "Clock",
            Self::Constant => "Constant",
            Self::Ground => "Ground",
            Self::Power => "Power",
            Self::Led => "LED",
            Self::Probe => "Probe",
            Self::And => "AND",
            Self::Or => "OR",
            Self::Not => "NOT",
            Self::Xor => "XOR",
            Self::Nand => "NAND",
            Self::Nor => "NOR",
            Self::Xnor => "XNOR",
            Self::Dff => "D flip-flop",
            Self::DffAsync => "D flip-flop with set and clear",
            Self::Mux => "Multiplexer",
            Self::Demux => "Demultiplexer",
            Self::PriorityEncoder => "Priority encoder",
            Self::Decoder => "Decoder",
            Self::Add => "Adder",
            Self::Subtract => "Subtractor",
            Self::Divide => "Divider",
            Self::Multiply => "Multiplier",
            Self::Compare => "Comparator",
            Self::Negate => "Negate",
            Self::BitCount => "Bit count",
            Self::BitExtend => "Sign extender",
            Self::BitSelect => "Bit selector",
            Self::Shift => "Barrel shifter",
            Self::Counter => "Counter",
            Self::CounterPreset => "Preset counter",
            Self::Rom => "ROM",
            Self::SdCard => "SD card",
            Self::Mos6502 => "MOS 6502",
            Self::Driver => "Tri-state buffer",
            Self::Register => "Register",
            Self::Splitter => "Bus splitter / joiner",
            Self::Tunnel => "Tunnel",
            Self::SevenSegment => "7-segment display",
            Self::HexDisplay => "Hex display",
            Self::SixteenSegment => "16-segment display",
            Self::Subcircuit => "Subcircuit",
            Self::Note => "Text note",
            Self::Rectangle => "Rectangle",
            Self::Test => "Test case",
            Self::Analog(part) => part.name(),
            Self::Other => "Unsupported part",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::ParallelTerminal => "Terminal",
            Self::PowerCheck => "PowerSupply",
            Self::BusTransceiver => "BusSplitter",
            Self::Eeprom => "EEPROM",
            Self::PropagationDelay => "Delay",
            Self::Prng => "PRNG",
            Self::PolarityLed => "PolarityAwareLED",
            Self::PinPriorityEncoder => "PriorityEncoder",
            Self::DigitalDivide => "Div",
            Self::StartupReset => "Reset",
            Self::DiodeForward => "DiodeForward",
            Self::DiodeBackward => "DiodeBackward",
            Self::Fuse => "Fuse",
            Self::NoConnect => "NotConnected",
            Self::RgbLed => "RGBLED",
            Self::LightBulb => "LightBulb",
            Self::SrFlipFlop => "RS_FF",
            Self::JkAsync => "JK_FF_AS",
            Self::RomDual => "ROMDualPort",
            Self::LookupTable => "LookUpTable",
            Self::RamAsync => "RAMAsync",
            Self::RamDual => "RAMDualPort",
            Self::RamBlock => "BlockRAMDualPort",
            Self::RamDualAccess => "RAMDualAccess",
            Self::RamSingle => "RAMSinglePort",
            Self::RamSelected => "RAMSinglePortSel",
            Self::Input => "In",
            Self::Button => "Button",
            Self::ResetButton => "LogicraftResetButton",
            Self::PullUp => "PullUp",
            Self::PullDown => "PullDown",
            Self::Buffer => "LogicraftBuffer",
            Self::DelayedBuffer => "LogicraftDelayedBuffer",
            Self::JkFlipFlop => "JK_FF",
            Self::TFlipFlop => "T_FF",
            Self::DLatch => "LogicraftDLatch",
            Self::SrLatch => "RS_FF_AS",
            Self::ShiftRegister => "LogicraftShiftRegister",
            Self::RegisterBank => "RegisterFile",
            Self::Sram => "LogicraftSram",
            Self::DipSwitch => "LogicraftDipBank",
            Self::LedArray => "LogicraftLedArray",
            Self::MatrixDisplay => "LogicraftMatrix",
            Self::Terminal => "LogicraftVt100",
            Self::DigitKeypad => "LogicraftDigitKeypad",
            Self::Keyboard => "LogicraftKeyboard",
            Self::Speaker => "LogicraftSpeaker",
            Self::Output => "Out",
            Self::Clock => "Clock",
            Self::Constant => "Const",
            Self::Ground => "Ground",
            Self::Power => "VDD",
            Self::Led => "LED",
            Self::Probe => "Probe",
            Self::And => "And",
            Self::Or => "Or",
            Self::Not => "Not",
            Self::Xor => "XOr",
            Self::Nand => "NAnd",
            Self::Nor => "NOr",
            Self::Xnor => "XNOr",
            Self::Dff => "D_FF",
            Self::DffAsync => "D_FF_AS",
            Self::Mux => "Multiplexer",
            Self::Demux => "Demultiplexer",
            Self::PriorityEncoder => "LogicraftPriorityEncoder",
            Self::Decoder => "Decoder",
            Self::Add => "Add",
            Self::Subtract => "Sub",
            Self::Divide => "LogicraftDivider",
            Self::Multiply => "Mul",
            Self::Compare => "Comparator",
            Self::Negate => "Neg",
            Self::BitCount => "BitCount",
            Self::BitExtend => "BitExtender",
            Self::BitSelect => "BitSelector",
            Self::Shift => "BarrelShifter",
            Self::Counter => "Counter",
            Self::CounterPreset => "CounterPreset",
            Self::Rom => "ROM",
            Self::SdCard => "LogicraftSdCard",
            Self::Mos6502 => "LogicraftMos6502",
            Self::Driver => "Driver",
            Self::Register => "Register",
            Self::Splitter => "Splitter",
            Self::Tunnel => "Tunnel",
            Self::SevenSegment => "Seven-Seg",
            Self::HexDisplay => "Seven-Seg-Hex",
            Self::SixteenSegment => "SixteenSeg",
            Self::Subcircuit => "",
            Self::Note => "Text",
            Self::Rectangle => "Rectangle",
            Self::Test => "Testcase",
            Self::Analog(part) => part.id(),
            Self::Other => "",
        }
    }
    pub fn source(self) -> bool {
        matches!(
            self,
            Self::Input
                | Self::Button
                | Self::ResetButton
                | Self::DipSwitch
                | Self::Clock
                | Self::Constant
                | Self::Ground
                | Self::Power
                | Self::PullUp
                | Self::PullDown
        )
    }
    pub fn public_port(self) -> bool {
        matches!(self, Self::Input | Self::Output | Self::Clock)
    }
    pub fn sink(self) -> bool {
        matches!(
            self,
            Self::Output
                | Self::Led
                | Self::LedArray
                | Self::MatrixDisplay
                | Self::Speaker
                | Self::Probe
        )
    }
    pub fn live_source(self) -> bool {
        matches!(self, Self::Input | Self::DipSwitch | Self::Clock)
    }
    pub fn shows_live_signal(self) -> bool {
        self.live_source() || self.sink() && self != Self::MatrixDisplay
    }
    pub fn has_automatic_trace(self) -> bool {
        self.shows_live_signal() || self.button() || self.stores_data()
    }
    pub fn button(self) -> bool {
        matches!(self, Self::Button | Self::ResetButton)
    }
    pub fn can_blow(self) -> bool {
        matches!(self, Self::Fuse | Self::DiodeForward | Self::DiodeBackward)
    }

    pub fn pull(self) -> bool {
        matches!(self, Self::PullUp | Self::PullDown)
    }
    pub fn writable_memory(self) -> bool {
        matches!(self, Self::RegisterBank | Self::Sram) || self.imported_ram()
    }

    pub fn read_only_memory(self) -> bool {
        matches!(self, Self::Rom | Self::RomDual | Self::LookupTable)
    }

    pub fn shared_ram_bus(self) -> bool {
        ram::layout(self).is_some_and(|layout| layout.shared_bus)
    }

    pub fn imported_ram(self) -> bool {
        ram::layout(self).is_some()
    }

    pub fn register_view(self) -> bool {
        matches!(
            self,
            Self::Register | Self::ShiftRegister | Self::RegisterBank | Self::Sram
        )
    }
    pub fn initial_storage_value(self) -> bool {
        matches!(
            self,
            Self::Dff
                | Self::DffAsync
                | Self::JkAsync
                | Self::SrFlipFlop
                | Self::JkFlipFlop
                | Self::TFlipFlop
                | Self::DLatch
                | Self::SrLatch
                | Self::ShiftRegister
        )
    }
    pub fn inverted_pin_names(self) -> &'static [&'static str] {
        match self {
            Self::Dff | Self::Register | Self::Counter | Self::CounterPreset => &["", "C"],
            Self::DffAsync => &["Set", "D", "C", "Clr"],
            Self::JkAsync => &["Set", "J", "C", "K", "Clr"],
            Self::SrFlipFlop => &["S", "C", "R"],
            Self::JkFlipFlop => &["J", "C", "K"],
            Self::TFlipFlop => &["T", "C"],
            Self::SrLatch => &["S", "R"],
            Self::RamSelected | Self::Eeprom => &["A", "CS", "WE", "OE"],
            _ => &[],
        }
    }
    pub fn number_format(self) -> bool {
        self.register_view()
            || matches!(
                self,
                Self::Input | Self::Output | Self::Probe | Self::DipSwitch | Self::LedArray
            )
    }
    pub fn light_color(self) -> bool {
        self.display()
            || matches!(
                self,
                Self::Led | Self::LedArray | Self::LightBulb | Self::PolarityLed
            )
    }
    pub fn display(self) -> bool {
        matches!(
            self,
            Self::SevenSegment | Self::HexDisplay | Self::SixteenSegment
        )
    }
    pub fn fan_in(self) -> bool {
        Self::GATES.contains(&self) && self != Self::Not
    }
    pub fn inverted(self) -> bool {
        matches!(self, Self::Not | Self::Nand | Self::Nor | Self::Xnor)
    }
    pub fn has_selector(self) -> bool {
        matches!(self, Self::Mux | Self::Demux | Self::Decoder)
    }
    pub fn stores_data(self) -> bool {
        self.writable_memory()
            || matches!(
                self,
                Self::Dff
                    | Self::DffAsync
                    | Self::JkAsync
                    | Self::SrFlipFlop
                    | Self::JkFlipFlop
                    | Self::TFlipFlop
                    | Self::DLatch
                    | Self::SrLatch
                    | Self::ShiftRegister
                    | Self::RegisterBank
                    | Self::Sram
                    | Self::ParallelTerminal
                    | Self::DelayedBuffer
                    | Self::Prng
                    | Self::Register
                    | Self::Counter
                    | Self::CounterPreset
                    | Self::SdCard
                    | Self::Mos6502
            )
    }
    pub fn signed_arithmetic(self) -> bool {
        matches!(self, Self::Multiply | Self::Compare | Self::DigitalDivide)
    }
    pub fn passive(self) -> bool {
        matches!(
            self,
            Self::Note | Self::Rectangle | Self::Test | Self::Other | Self::Analog(_)
        )
    }
    pub fn width_editable(self) -> bool {
        !self.passive()
            && !self.display()
            && !matches!(
                self,
                Self::RgbLed
                    | Self::LightBulb
                    | Self::PolarityLed
                    | Self::PinPriorityEncoder
                    | Self::DiodeForward
                    | Self::DiodeBackward
                    | Self::StartupReset
                    | Self::Led
                    | Self::Speaker
                    | Self::MatrixDisplay
                    | Self::Terminal
                    | Self::ParallelTerminal
                    | Self::PowerCheck
                    | Self::Keyboard
                    | Self::DigitKeypad
                    | Self::Button
                    | Self::ResetButton
                    | Self::JkAsync
                    | Self::SrFlipFlop
                    | Self::JkFlipFlop
                    | Self::TFlipFlop
                    | Self::SrLatch
                    | Self::Decoder
                    | Self::BitSelect
                    | Self::Clock
                    | Self::Probe
                    | Self::Splitter
                    | Self::SdCard
                    | Self::Mos6502
                    | Self::Tunnel
                    | Self::Subcircuit
            )
    }
    pub fn description(self) -> &'static str {
        match self {
            Self::ParallelTerminal => "Show a character on each enabled rising clock edge.",
            Self::PowerCheck => "Check for high on VDD and low on GND.",
            Self::BusTransceiver => "Split the bus when enabled and assemble it when disabled.",
            Self::Eeprom => "Store on the end of a write pulse and read through the shared bus.",
            Self::PropagationDelay => {
                "Delay a signal by a configurable number of propagation steps."
            }
            Self::Prng => "On a rising edge, optionally set the seed and generate the next word.",
            Self::PolarityLed => "Light when the anode is high and the cathode is low.",
            Self::PinPriorityEncoder => {
                "Report the highest numbered active input and indicate when any input is high."
            }
            Self::DigitalDivide => {
                "Return quotient and remainder. For a zero divisor, divide by one."
            }
            Self::StartupReset => "Assert reset while the simulator initializes, then release it.",
            Self::DiodeForward => {
                "Pass logic high and float otherwise. Use a pull-down on the output."
            }
            Self::DiodeBackward => {
                "Pass logic low and float otherwise. Use a pull-up on the output."
            }
            Self::Fuse => "Join the terminals when intact and leave them disconnected when blown.",
            Self::NoConnect => "Mark an intentionally unused terminal without driving it.",
            Self::RgbLed => "Light the red, green and blue channels independently.",
            Self::LightBulb => "Light when its two terminals have opposite logic levels.",
            Self::SrFlipFlop => {
                "Set or reset Q on a rising edge. Both inputs high give an indeterminate state."
            }
            Self::JkAsync => "Update Q on the rising edge. Asynchronous set overrides clear.",
            Self::RomDual => {
                "Read two addresses independently, with a separate output enable for each port."
            }
            Self::LookupTable => {
                "Use individual inputs to select a stored word. Input 0 is the least-significant address bit."
            }
            Self::RamAsync => "Read the addressed word and write while write enable is high.",
            Self::RamDual => "Write on a rising edge. Load enables an asynchronous read.",
            Self::RamBlock => "Read on a rising edge. A simultaneous write returns the old word.",
            Self::RamDualAccess => {
                "Read two addresses and write through the first port on a rising edge."
            }
            Self::RamSingle => {
                "Write on a rising edge using the shared data bus. Load enables a read."
            }
            Self::RamSelected => {
                "Write while chip select and write enable are high. Read when selected with output enable high and write enable low."
            }
            Self::Input => "Supply a value to the circuit.",
            Self::Button => "Click the button to drive a one-bit signal.",
            Self::ResetButton => "Assert a reset signal on demand. Defaults to active low.",
            Self::PullUp => "Weakly drive a floating wire or bus high.",
            Self::PullDown => "Weakly drive a floating wire or bus low.",
            Self::Buffer => "Drive a copy of the input without inverting it.",
            Self::DelayedBuffer => {
                "Sample the input on rising edges and output it after a set number of clock cycles."
            }
            Self::JkFlipFlop => "Set, reset, or toggle Q on the rising edge.",
            Self::TFlipFlop => "Toggle Q on rising edges while T is high. The T pin is optional.",
            Self::DLatch => "Follow D while Enable is high and hold it when Enable goes low.",
            Self::SrLatch => "Set or reset Q without a clock.",
            Self::ShiftRegister => {
                "Shift one bit in on a rising edge while enabled. Clear resets the word on the next edge."
            }
            Self::Sram => {
                "Asynchronous static RAM with active-low chip, output, and write enables."
            }
            Self::RegisterBank => {
                "Write one addressed word on a rising edge. Two read ports update immediately."
            }
            Self::DipSwitch => "Click individual switches to set the bits of an output bus.",
            Self::LedArray => "Show every bit of an input bus as a separate light.",
            Self::MatrixDisplay => {
                "Draw pixels on a configurable LCD using parallel or serial signals."
            }
            Self::Terminal => {
                "Display incoming UART text. Enable TX to send keyboard input and terminal replies."
            }
            Self::DigitKeypad => {
                "Use the twelve keys to drive a key bus or generate telephone tones."
            }
            Self::Keyboard => {
                "Click to capture your keyboard. Press Shift+Esc or click outside to release it."
            }
            Self::Speaker => "Play a one-bit PWM signal through the computer’s audio output.",
            Self::Output => "Read the value at an output pin.",
            Self::Clock => "Drive a signal with timed or manual pulses.",
            Self::Constant => "Drive a fixed value.",
            Self::Ground => "Drive all bits low.",
            Self::Power => "Drive all bits high.",
            Self::Led => "Light up when the input is high.",
            Self::Probe => "Monitor the value on a wire.",
            Self::And => "High only when every input is high.",
            Self::Or => "High when any input is high.",
            Self::Not => "Invert the incoming signal.",
            Self::Xor => "High when an odd number of inputs are high.",
            Self::Nand => "Invert the result of an AND gate.",
            Self::Nor => "Invert the result of an OR gate.",
            Self::Xnor => "Invert the result of an XOR gate.",
            Self::Dff => "Store D on the rising clock edge.",
            Self::DffAsync => "Store D on the rising edge, with immediate set and clear inputs.",
            Self::Mux => "Use the selector to choose which input goes to the output.",
            Self::Demux => {
                "Send the input to the selected output. Other outputs use the default value."
            }
            Self::PriorityEncoder => {
                "Encode the highest asserted input bit and indicate whether any input is set."
            }
            Self::Divide => "Divide unsigned integers into quotient and remainder.",
            Self::Decoder => "Turn on one output for the value on the selector.",
            Self::Add => "Add two values and carry-in. The second output reports carry.",
            Self::Subtract => "Subtract B and borrow-in from A. The second output reports borrow.",
            Self::Multiply => {
                "Multiply signed or unsigned inputs to produce a double-width result."
            }
            Self::Compare => {
                "Compare two values and indicate greater than, equal to, or less than."
            }
            Self::Counter => {
                "Count rising clock edges while enabled. Clear resets the count on the next edge."
            }
            Self::CounterPreset => "Count up or down, load a value, or clear on a rising edge.",
            Self::Rom => "Look up a stored word by address. Select enables the output.",
            Self::SdCard => "Read and write a raw SD card image over SPI mode 0.",
            Self::Mos6502 => {
                "Run a program from a wired ROM or RAM. Connect a clock, address bus, data bus, and read/write control."
            }
            Self::Driver => {
                "Drive a shared bus when selected. Otherwise the output is disconnected."
            }
            Self::Register => "Store D on a rising clock edge while enable is high.",
            Self::Negate => "Negate a signed number in two’s complement.",
            Self::BitCount => "Count the number of high bits in a bus.",
            Self::BitExtend => "Copy the sign bit into the extra high bits of a wider bus.",
            Self::BitSelect => "Use a binary index to select one bit, starting at bit 0.",
            Self::Shift => "Shift or rotate a bus by the amount on the shift input.",
            Self::Splitter => "Split a bus into smaller groups or join groups into one bus.",
            Self::Tunnel => "Connect wires that have the same tunnel name.",
            Self::SevenSegment => {
                "Drive the segments and optional decimal point with individual pins or one bus."
            }
            Self::HexDisplay => {
                "Show a hexadecimal digit from four bits, with a separate decimal point."
            }
            Self::SixteenSegment => {
                "Drive sixteen segments with a bit mask and control the decimal point separately."
            }
            Self::Subcircuit => "Use another circuit as a component with its own pins and state.",
            Self::Note => "Place a text label on the canvas.",
            Self::Rectangle => "Outline a group of components.",
            Self::Test => "Test data from the original circuit.",
            Self::Analog(AnalogPart::Current) => "Drive a constant current between two terminals.",
            Self::Analog(AnalogPart::Spdt) => {
                "Connect one common pin to one of 2–10 throws. Click to change position."
            }
            Self::Analog(_) => "Place this part and connect its terminals.",
            Self::Other => "This part is preserved when saving. Its behavior is unavailable here.",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShiftMode {
    #[default]
    Logical,
    Arithmetic,
    Rotate,
}

impl ShiftMode {
    pub const ALL: [Self; 3] = [Self::Logical, Self::Arithmetic, Self::Rotate];

    pub fn name(self) -> &'static str {
        match self {
            Self::Logical => "Logical",
            Self::Arithmetic => "Arithmetic",
            Self::Rotate => "Rotate",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PinLayout {
    #[default]
    Default,
    Split,
    AllLeft,
    AllRight,
}

impl PinLayout {
    pub const ALL: [Self; 4] = [Self::Default, Self::Split, Self::AllLeft, Self::AllRight];

    pub fn name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Split => "In left, out right",
            Self::AllLeft => "All left",
            Self::AllRight => "All right",
        }
    }
}

/// Where the caption of an analog part is drawn relative to its symbol.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptionSide {
    /// Above a horizontal part and to the right of a vertical one.
    #[default]
    Automatic,
    Above,
    Below,
    Left,
    Right,
    Hidden,
}

impl CaptionSide {
    pub const ALL: [Self; 6] = [
        Self::Automatic,
        Self::Above,
        Self::Below,
        Self::Left,
        Self::Right,
        Self::Hidden,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::Above => "Above",
            Self::Below => "Below",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Hidden => "Hidden",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub analog: AnalogParameters,
    pub semiconductor: Option<Arc<crate::analog::semiconductor::Settings>>,
    pub kind: Kind,
    /// The file or definition a subcircuit refers to, or the foreign name of
    /// an unsupported part. Other kinds keep their kind name here.
    pub original_id: String,
    pub label: String,
    pub pos: Point,
    pub rotation: u8,
    /// Placement of an analog part's caption.
    pub caption: CaptionSide,
    /// Whether an analog part's caption includes its value or reading.
    pub caption_value: bool,
    pub bits: u8,
    pub inputs: u8,
    pub bus_spacing: u8,
    pub selector_bits: u8,
    pub splitter: Option<Box<Splitter>>,
    pub display: DisplaySettings,
    pub matrix: MatrixSettings,
    pub terminal: TerminalSettings,
    pub number_format: NumberFormat,
    pub module: Option<Arc<Module>>,
    pub module_setting: Option<Arc<crate::subcircuit::ModuleSetting>>,
    pub module_error: Option<String>,
    /// Overrides the symbol layout that the definition asks for.
    pub module_layout: Option<SymbolLayout>,
    pub chip_view: bool,
    pub chip_pin_spacing: Option<u16>,
    pub pin_number: Option<u16>,
    pub async_invert: u64,
    pub with_enable: bool,
    pub flip_selector: bool,
    /// A driver that conducts while its select input is low.
    pub select_active_low: bool,
    pub signed: bool,
    pub remainder_positive: bool,
    pub count_max: u32,
    pub address_bits: u8,
    pub output_bits: u8,
    pub shift_right: bool,
    pub shift_mode: ShiftMode,
    pub rom: Option<Arc<RomImage>>,
    /// Digital test programs can replace this ROM for an isolated test run.
    pub program_memory: bool,
    pub ram_image: Option<Arc<RomImage>>,
    pub sd_card: SdSettings,
    pub pin_layout: PinLayout,
    pub invert_output: bool,
    pub initial: u64,
    pub remember_dip: bool,
    pub high_z: bool,
    pub three_state: bool,
    pub bidirectional: Option<bool>,
    pub avoid_active_low: bool,
    pub frequency: u32,
    pub duty: u8,
    pub delay_cycles: u16,
    pub volume: u8,
    pub speaker_buffer_ms: u16,
    pub realtime: bool,
    pub wide: bool,
    pub mirrored: bool,
    pub dimensions: Point,
    pub rectangle: RectangleStyle,
    pub button: ButtonSettings,
    pub keypad_mode: KeypadMode,
    pub unsupported_options: bool,
    /// Test vectors of a test case, in Digital's table syntax.
    pub test_data: Option<Arc<str>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonMode {
    #[default]
    Hold,
    Toggle,
    Clocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonSettings {
    pub mode: ButtonMode,
    pub active_low: bool,
    pub cycles: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RectangleStyle {
    pub stroke: Option<[u8; 4]>,
    pub stroke_width: u8,
    pub fill: [u8; 4],
}

impl Default for RectangleStyle {
    fn default() -> Self {
        Self {
            stroke: None,
            stroke_width: 1,
            fill: [0; 4],
        }
    }
}

pub fn parse_rgba(text: &str) -> Option<[u8; 4]> {
    (text.len() == 8)
        .then(|| u32::from_str_radix(text, 16).ok().map(u32::to_be_bytes))
        .flatten()
}

#[derive(Clone, Copy, Debug)]
pub struct Pin {
    pub offset: Point,
    pub output: bool,
    /// The pin carries an inversion bubble.
    pub inverted: bool,
    pub name: &'static str,
    pub channel: Option<u16>,
    pub range: Option<BitRange>,
    pub bits: Option<u8>,
}

impl Node {
    pub fn semiconductor_settings(&self) -> Option<crate::analog::semiconductor::Settings> {
        let Kind::Analog(part) = self.kind else {
            return None;
        };
        let family = part.semiconductor_family()?;
        Some(
            self.semiconductor
                .as_deref()
                .copied()
                .unwrap_or_else(|| crate::analog::semiconductor::Settings::new(family)),
        )
    }

    pub fn set_semiconductor_settings(
        &mut self,
        settings: crate::analog::semiconductor::Settings,
    ) -> Result<(), &'static str> {
        use crate::analog::semiconductor::Settings;
        let Kind::Analog(part) = self.kind else {
            return Err("This component does not support a semiconductor model.");
        };
        if part.semiconductor_family() != Some(settings.family()) {
            return Err("The semiconductor model must match the component family.");
        }
        self.semiconductor =
            (settings != Settings::new(settings.family())).then(|| Arc::new(settings));
        Ok(())
    }

    pub fn new(kind: Kind, pos: Point, label: impl Into<String>) -> Self {
        Self {
            kind,
            original_id: kind.id().into(),
            analog: AnalogParameters::new(kind),
            semiconductor: None,
            label: label.into(),
            pos,
            rotation: 0,
            bits: match kind {
                Kind::DipSwitch | Kind::BitExtend | Kind::ShiftRegister => 8,
                Kind::LedArray => 10,
                Kind::DigitKeypad => KEY_BITS,
                _ => 1,
            },
            inputs: 2,
            bus_spacing: 1,
            selector_bits: 1,
            display: DisplaySettings::default(),
            matrix: MatrixSettings::default(),
            terminal: TerminalSettings::default(),
            number_format: NumberFormat::Automatic,
            module: None,
            module_setting: None,
            module_error: None,
            module_layout: None,
            chip_view: false,
            chip_pin_spacing: None,
            pin_number: None,
            async_invert: 0,
            with_enable: true,
            splitter: (kind == Kind::Splitter).then(|| Box::new(Splitter::default())),
            flip_selector: false,
            select_active_low: false,
            signed: false,
            remainder_positive: true,
            count_max: 0,
            address_bits: 2,
            output_bits: 16,
            shift_right: false,
            shift_mode: ShiftMode::Logical,
            rom: None,
            program_memory: false,
            ram_image: None,
            sd_card: SdSettings::default(),
            pin_layout: PinLayout::Default,
            invert_output: kind == Kind::StartupReset,
            initial: u64::from(kind == Kind::Constant),
            remember_dip: false,
            high_z: false,
            three_state: false,
            bidirectional: None,
            avoid_active_low: false,
            frequency: 1,
            duty: 50,
            delay_cycles: 1,
            volume: 50,
            speaker_buffer_ms: DEFAULT_SPEAKER_BUFFER_MS,
            realtime: false,
            wide: false,
            mirrored: false,
            caption: CaptionSide::Automatic,
            caption_value: true,
            dimensions: Point(3, 3),
            rectangle: RectangleStyle::default(),
            keypad_mode: KeypadMode::Bus,
            button: ButtonSettings {
                mode: ButtonMode::Hold,
                active_low: kind == Kind::ResetButton,
                cycles: 1,
            },
            unsupported_options: false,
            test_data: None,
        }
    }
    pub fn name(&self) -> &str {
        if self.kind == Kind::Subcircuit {
            Path::new(&self.original_id)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(&self.original_id)
        } else if self.kind == Kind::Other {
            &self.original_id
        } else {
            self.kind.name()
        }
    }
    pub fn format_signal(&self, signal: Signal) -> String {
        signal.display_as(self.number_format)
    }

    pub fn set_number_format(&mut self, format: NumberFormat) {
        self.number_format = format;
    }

    pub fn display_label(&self) -> &str {
        if self.label.is_empty() {
            self.name()
        } else {
            &self.label
        }
    }

    /// The local net alias of a named tunnel.
    pub fn tunnel_name(&self) -> Option<&str> {
        (self.kind == Kind::Tunnel)
            .then(|| self.label.trim())
            .filter(|name| !name.is_empty())
    }

    pub fn count_width(&self) -> u8 {
        self.bits.ilog2() as u8 + 1
    }

    pub fn shift_width(&self) -> u8 {
        self.count_width() + u8::from(self.signed)
    }

    /// Checks fixed-size component fields in O(1) time and space.
    pub fn library_options_unsupported(&self) -> bool {
        self.unsupported_options
            || self.kind == Kind::Clock && self.bits != 1
            || self.kind == Kind::Multiply && self.bits > 32
            || self.kind == Kind::BitExtend && self.output_bits <= self.bits
            || self.kind == Kind::BitSelect && self.selector_bits > MAX_BIT_INDEX_BITS
    }

    pub fn can_float(&self) -> bool {
        self.kind == Kind::Input
            && (self.three_state || self.high_z || self.bidirectional == Some(true))
    }

    pub fn toggle_bit_count(&self) -> Option<u8> {
        match self.kind {
            Kind::DipSwitch => Some(self.bits.min(MAX_BUS_WIDTH)),
            Kind::DigitKeypad if self.keypad_mode == KeypadMode::Bus => {
                Some(self.bits.min(KEY_BITS))
            }
            _ => None,
        }
    }

    pub fn next_single_bit_value(&self, signal: Signal) -> Signal {
        debug_assert_eq!(self.bits, 1);
        if self.can_float() {
            return match signal {
                Signal::Z if self.avoid_active_low => Signal::Bits(1, 1),
                Signal::Z => Signal::Bits(0, 1),
                Signal::Bits(0, 1) => Signal::Bits(1, 1),
                _ => Signal::Z,
            };
        }
        Signal::Bits(u64::from(signal != Signal::Bits(1, 1)), 1)
    }

    pub fn clock_unpaced(&self) -> bool {
        self.frequency > MAX_PACED_CLOCK_HZ
    }

    pub fn clock_durations(&self) -> [f64; 2] {
        let frequency = self.frequency.max(1);
        let micros = DIGITAL_MAX_PACED_CLOCK_HZ / frequency;
        let half_period = if micros == 0 {
            0.5 / f64::from(frequency)
        } else {
            f64::from(micros) / 1_000_000.0
        };
        let duty = f64::from(self.duty.clamp(1, 99)) / 100.0;
        [2.0 * half_period * (1.0 - duty), 2.0 * half_period * duty]
    }

    pub fn count_limit(&self) -> u64 {
        let width_mask = mask(self.bits);
        match (self.count_max as i32 as i64 as u64) & width_mask {
            0 => width_mask,
            limit => limit,
        }
    }

    pub fn active_low_driver(&self) -> bool {
        self.select_active_low
    }

    pub fn transform(&self, offset: Point) -> Point {
        let Point(x, y) = offset;
        let y = if self.mirrored { -y } else { y };
        self.pos
            + match self.rotation {
                1 => Point(y, -x),
                2 => Point(-x, -y),
                3 => Point(-y, x),
                _ => Point(x, y),
            }
    }
    pub fn channel_count(&self) -> i32 {
        1 << self.selector_bits
    }

    pub fn module_simple(&self) -> bool {
        self.module_layout == Some(SymbolLayout::Simple)
    }

    pub fn module_chip(&self) -> bool {
        self.module
            .as_ref()
            .is_some_and(|module| match &self.module_layout {
                Some(SymbolLayout::Dil) => true,
                None | Some(SymbolLayout::Default) => module.chip_default,
                _ => false,
            })
    }

    pub fn supports_chip_view(&self) -> bool {
        Kind::GATES.contains(&self.kind)
            || Kind::ADVANCED.contains(&self.kind) && self.kind != Kind::Tunnel
    }

    pub fn default_chip_spacing(&self) -> u16 {
        self.module
            .as_ref()
            .map_or(DEFAULT_PIN_SPACING, |module| module.package.spacing)
    }

    pub fn package(&self) -> Option<Package> {
        if self.module_chip() {
            let mut package = self.module.as_ref()?.package;
            package.spacing = self.chip_pin_spacing.unwrap_or(package.spacing);
            return Some(package);
        }
        self.primitive_chip()
            .then(|| self.primitive_package(&self.schematic_pins()))
    }

    fn primitive_chip(&self) -> bool {
        self.chip_view && self.supports_chip_view()
    }

    fn primitive_package(&self, pins: &[Pin]) -> Package {
        let inputs = pins.iter().filter(|pin| !pin.output).count();
        let rows = inputs.max(pins.len() - inputs).max(2) as u16;
        Package {
            width: 3,
            count: 2 * rows,
            spacing: self.chip_pin_spacing.unwrap_or(DEFAULT_PIN_SPACING),
        }
    }

    pub fn module_usable(&self) -> bool {
        self.module.as_ref().is_some_and(|module| {
            !module.generic
                && (self.module_simple()
                    || self.module_chip()
                    || matches!(
                        self.module_layout,
                        None | Some(SymbolLayout::Default | SymbolLayout::Custom)
                    ) && module.supported_layout)
        })
    }

    pub fn pin_name(&self, pin: &Pin) -> String {
        if let Some(module) = &self.module
            && let Some(index) = pin.channel
        {
            let port = &module.ports[usize::from(index)];
            let label = if self.module_chip() {
                format!("Pin {} · {}", port.number, port.name)
            } else {
                port.name.clone()
            };
            return if port.bidirectional {
                format!("{label} · INOUT")
            } else {
                label
            };
        }
        if self.kind.shared_ram_bus() && pin.output {
            return format!("{} · INOUT", pin.name);
        }
        if pin.name == "Select" && matches!(self.kind, Kind::Mux | Kind::Demux) {
            return if self.kind == Kind::Mux {
                "Select input"
            } else {
                "Select output"
            }
            .to_owned();
        }
        if let Some(range) = pin.range {
            return format!("{} bits {}", pin.name, range.label());
        }
        pin.channel
            .map_or_else(|| pin.name.to_owned(), |i| format!("{} {i}", pin.name))
    }

    pub fn pins(&self) -> Vec<Pin> {
        self.pins_in(false)
    }

    /// The row of the last channel of a multiplexer, demultiplexer or decoder.
    /// Two channels stand two grid steps apart.
    pub fn last_channel_row(&self) -> i32 {
        let count = self.channel_count();
        if count == 2 { 2 * GRID } else { (count - 1) * GRID }
    }

    /// Offset of the select pin of a multiplexer, demultiplexer or decoder:
    /// one grid step below the last channel, or above the first when flipped,
    /// so that it lies outside the body. `inside` gives the position of
    /// format versions up to 4 and of Digital, which is inside the body.
    fn selector_offset(&self, inside: bool) -> Point {
        let count = self.channel_count();
        let y = match (inside, self.flip_selector) {
            (true, true) => 0,
            (true, false) if self.kind == Kind::Decoder && count > 2 => (count - 1) * GRID,
            (true, false) => count * GRID,
            (false, true) => -GRID,
            (false, false) => self.last_channel_row() + GRID,
        };
        Point(GRID, y)
    }

    /// Where the select pin was inside the body and where it is now, when the
    /// two differ.
    fn moved_selector(&self) -> Option<(Point, Point)> {
        if !self.kind.has_selector() || self.pin_layout_columns().is_some() {
            return None;
        }
        let old = self.transform(self.selector_offset(true));
        let new = self.transform(self.selector_offset(false));
        (old != new).then_some((old, new))
    }

    /// Where each pin that left its version 1 position was, and where it is.
    fn moved_pins(&self) -> Vec<(Point, Point)> {
        if self.async_invert == 0 {
            return Vec::new();
        }
        self.pins_in(true)
            .into_iter()
            .zip(self.pins())
            .map(|(old, new)| (self.transform(old.offset), self.transform(new.offset)))
            .filter(|(old, new)| old != new)
            .collect()
    }

    fn pins_in(&self, legacy: bool) -> Vec<Pin> {
        let mut pins = self.schematic_pins_in(legacy);
        if self.primitive_chip() {
            let package = self.primitive_package(&pins);
            let mut first = 1;
            let mut last = package.count;
            for pin in &mut pins {
                let number = if pin.output {
                    let number = last;
                    last -= 1;
                    number
                } else {
                    let number = first;
                    first += 1;
                    number
                };
                pin.offset = package.offset(number);
            }
        } else if let Some((left, right)) = self.pin_layout_columns() {
            let mut rows = [0, 0];
            for pin in &mut pins {
                let on_right = self.pin_layout == PinLayout::AllRight
                    || self.pin_layout == PinLayout::Split && pin.output;
                let row = &mut rows[usize::from(on_right)];
                pin.offset = Point(if on_right { right } else { left }, *row * GRID);
                *row += 1;
            }
        }
        pins
    }

    pub fn positioned_pins(&self) -> impl Iterator<Item = (Pin, Point)> + '_ {
        self.pins().into_iter().map(|pin| {
            let point = self.transform(pin.offset);
            (pin, point)
        })
    }

    /// Give each bidirectional terminal separate read and drive slots on the same net.
    pub fn simulation_pins(&self) -> Vec<Pin> {
        let mut pins = self.pins();
        let end = pins.len();
        let start = if self.kind.shared_ram_bus() {
            end.checked_sub(1).expect("shared RAM data pin")
        } else if self.kind == Kind::BusTransceiver {
            1 // Every terminal after OE reads and drives.
        } else {
            return pins;
        };
        pins.extend_from_within(start..end);
        for pin in &mut pins[start..end] {
            pin.output = false;
        }
        pins
    }

    pub fn supports_pin_layout(&self) -> bool {
        if self.kind == Kind::Subcircuit {
            return self
                .module
                .as_ref()
                .is_some_and(|module| !module.ports.is_empty())
                && !self.module_chip();
        }
        let boxed = Kind::ADVANCED.contains(&self.kind)
            && !matches!(
                self.kind,
                Kind::Buffer | Kind::Driver | Kind::Splitter | Kind::Tunnel
            );
        (boxed
            || matches!(
                self.kind,
                Kind::Terminal | Kind::Keyboard | Kind::MatrixDisplay | Kind::DigitKeypad
            ))
            && self.package().is_none()
    }

    pub fn terminal_box_size(&self) -> Point {
        Point(
            (i32::from(self.terminal.columns) * 6 + 48).clamp(186, 440),
            (i32::from(self.terminal.rows) * 11 + 8).clamp(72, 330),
        )
    }

    pub fn priority_width(&self) -> u8 {
        (u8::BITS - self.bits.saturating_sub(1).leading_zeros()).max(1) as u8
    }

    pub fn pin_layout_columns(&self) -> Option<(i32, i32)> {
        if self.pin_layout == PinLayout::Default || !self.supports_pin_layout() {
            return None;
        }
        let (left, right) = match self.kind {
            Kind::Terminal => (-2 * GRID, self.terminal_box_size().0 + 2 * GRID),
            Kind::MatrixDisplay => (-2 * GRID, 100 + self.matrix.screen_size().0),
            Kind::Keyboard | Kind::DigitKeypad => (-2 * GRID, 180),
            Kind::Mos6502 => (0, 160),
            Kind::Subcircuit => (
                0,
                self.schematic_pins()
                    .iter()
                    .map(|pin| pin.offset.0)
                    .max()
                    .unwrap_or(0)
                    .max(100),
            ),
            _ => (0, 100),
        };
        Some((left, (right + GRID - 1) / GRID * GRID))
    }

    pub fn schematic_pins(&self) -> Vec<Pin> {
        self.schematic_pins_in(false)
    }

    /// The schematic pins. `legacy` gives the layout of format version 1 and
    /// of Digital files, where an inverted input sits one grid interval
    /// further out than its neighbours.
    fn schematic_pins_in(&self, legacy: bool) -> Vec<Pin> {
        let input = |x, y, name, bits| Pin {
            offset: Point(x, y),
            output: false,
            inverted: false,
            name,
            channel: None,
            range: None,
            bits,
        };
        let output = |x, y, name| Pin {
            offset: Point(x, y),
            output: true,
            inverted: false,
            name,
            channel: None,
            range: None,
            bits: Some(self.bits),
        };
        if let Some(module) = &self.module {
            let package = self.package();
            let simple = self.module_simple();
            return module
                .ports
                .iter()
                .enumerate()
                .map(|(i, port)| Pin {
                    offset: package.map_or_else(
                        || module.offset(port, simple),
                        |package| package.offset(port.number),
                    ),
                    output: port.output,
                    inverted: false,
                    name: if port.bidirectional {
                        "InOut"
                    } else if port.output {
                        "Out"
                    } else {
                        "In"
                    },
                    channel: Some(i as u16),
                    range: None,
                    bits: Some(port.bits),
                })
                .collect();
        }
        if let Kind::Analog(part) = self.kind {
            let geometry = self.analog.geometry();
            return self
                .analog
                .pins(part)
                .iter()
                .enumerate()
                .map(|(i, &(default, name))| {
                    let Point(x, y) = geometry.map_or(default, |pins| pins[i]);
                    input(x, y, name, None)
                })
                .collect();
        }
        if self.kind == Kind::Tunnel {
            return vec![input(0, 0, "Net", None)];
        }
        if self.kind.display() {
            return self.display.pins(self.kind);
        }
        if self.kind == Kind::MatrixDisplay {
            return self
                .matrix
                .inputs()
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    input(
                        0,
                        index as i32 * GRID,
                        name,
                        Some(self.matrix.pin_width(index)),
                    )
                })
                .collect();
        }
        let one_bit = |x, y, name| Pin {
            bits: Some(1),
            ..output(x, y, name)
        };
        if self.kind.button() {
            let name = if self.kind == Kind::ResetButton {
                "Reset"
            } else {
                "Out"
            };
            let mut pins = vec![one_bit(0, 0, name)];
            if self.button.mode == ButtonMode::Clocked {
                pins.insert(0, input(-3 * GRID, GRID, "Clock", Some(1)));
            }
            return pins;
        }
        match self.kind {
            Kind::ParallelTerminal => {
                return vec![
                    input(0, 0, "Data", None),
                    input(0, GRID, "Clock", Some(1)),
                    input(0, 2 * GRID, "Enable", Some(1)),
                ];
            }
            Kind::PowerCheck => {
                return vec![input(0, 0, "VDD", Some(1)), input(0, GRID, "GND", Some(1))];
            }
            Kind::BusTransceiver => {
                let mut pins = vec![input(0, GRID, "OE", Some(1)), output(0, 0, "Bus")];
                pins.extend((0..self.bits).map(|bit| Pin {
                    channel: Some(u16::from(bit)),
                    ..one_bit(
                        GRID,
                        i32::from(bit) * i32::from(self.bus_spacing) * GRID,
                        "D",
                    )
                }));
                return pins;
            }
            Kind::Terminal => {
                let mut pins = Vec::new();
                if self.terminal.rx {
                    pins.push(input(0, 0, "RX", Some(1)));
                }
                if self.terminal.tx {
                    pins.push(one_bit(0, GRID, "TX"));
                }
                return pins;
            }
            Kind::Keyboard => {
                return match self.terminal.keyboard_mode {
                    KeyboardMode::Uart => vec![one_bit(7 * GRID, 0, "TX")],
                    KeyboardMode::Ps2 => vec![
                        one_bit(7 * GRID, 0, "Data"),
                        one_bit(7 * GRID, GRID, "Clock"),
                    ],
                    KeyboardMode::Matrix => vec![
                        Pin {
                            bits: Some(8),
                            ..output(7 * GRID, 0, "Columns")
                        },
                        Pin {
                            bits: Some(8),
                            ..output(7 * GRID, 2 * GRID, "Rows")
                        },
                    ],
                };
            }
            Kind::DigitKeypad => {
                return match self.keypad_mode {
                    KeypadMode::Bus => vec![Pin {
                        bits: Some(KEY_BITS),
                        ..output(7 * GRID, 0, "Keys")
                    }],
                    KeypadMode::Tone => vec![one_bit(7 * GRID, 0, "PWM")],
                };
            }
            _ => {}
        }
        if let Some(splitter) = &self.splitter {
            let Ok(ports) = &splitter.ports else {
                return Vec::new();
            };
            let side = |ranges: &[BitRange], right: bool| {
                ranges
                    .iter()
                    .enumerate()
                    .map(move |(i, &range)| Pin {
                        offset: Point(
                            i32::from(right) * GRID,
                            i as i32 * i32::from(splitter.spacing) * GRID,
                        ),
                        output: right,
                        inverted: false,
                        name: if right { "Out" } else { "In" },
                        channel: Some(i as u16),
                        range: Some(range),
                        bits: Some(range.width),
                    })
                    .collect::<Vec<_>>()
            };
            let mut pins = side(&ports.inputs, false);
            pins.extend(side(&ports.outputs, true));
            return pins;
        }
        match self.kind {
            Kind::StartupReset => return vec![output(0, 0, "Reset")],
            Kind::DiodeForward | Kind::DiodeBackward => {
                let y = if self.kind == Kind::DiodeForward {
                    GRID
                } else {
                    -GRID
                };
                return vec![input(0, 0, "in", Some(1)), output(0, y, "out")];
            }
            Kind::Fuse => {
                return vec![
                    input(0, 0, "Terminal 1", Some(self.bits)),
                    input(GRID, 0, "Terminal 2", Some(self.bits)),
                ];
            }
            Kind::NoConnect => return vec![input(0, 0, "No connect", Some(self.bits))],
            Kind::RgbLed => {
                return ["R", "G", "B"]
                    .into_iter()
                    .zip([-GRID, 0, GRID])
                    .map(|(name, y)| input(0, y, name, Some(1)))
                    .collect();
            }
            Kind::PolarityLed => {
                return vec![input(0, 0, "A", Some(1)), input(0, 4 * GRID, "C", Some(1))];
            }
            Kind::LightBulb => {
                return vec![input(0, 0, "A", Some(1)), input(0, 2 * GRID, "B", Some(1))];
            }
            _ => {}
        }
        if self.kind.source() {
            return vec![output(0, 0, "Out")];
        }
        if self.kind.sink() {
            return vec![input(
                0,
                0,
                "In",
                (!matches!(self.kind, Kind::Probe | Kind::Led)).then_some(self.bits),
            )];
        }
        let flag = Some(1);
        let data = Some(self.bits);
        let right = 3 * GRID;
        // An input that carries a bubble when its `async_invert` bit is set.
        let invertible = |bit: u8, y, name, bits| {
            let inverted = self.async_invert & (1 << bit) != 0;
            Pin {
                inverted,
                ..input(if inverted && legacy { -GRID } else { 0 }, y, name, bits)
            }
        };
        match self.kind {
            Kind::PropagationDelay => {
                return vec![input(0, 0, "in", data), output(2 * GRID, 0, "out")];
            }
            Kind::Prng => {
                return vec![
                    input(0, 0, "S", data),
                    input(0, GRID, "se", flag),
                    input(0, 3 * GRID, "ne", flag),
                    input(0, 4 * GRID, "C", flag),
                    output(right, 2 * GRID, "R"),
                ];
            }
            Kind::Buffer => return vec![input(0, 0, "In", data), output(2 * GRID, 0, "Out")],
            Kind::DelayedBuffer => {
                return vec![
                    input(0, 0, "D", data),
                    input(0, GRID, "Clock", flag),
                    output(right, 0, "Q"),
                ];
            }
            Kind::DLatch => {
                return vec![
                    input(0, 0, "D", data),
                    input(0, 2 * GRID, "Enable", flag),
                    output(right, GRID, "Q"),
                ];
            }
            Kind::SrLatch => {
                return vec![
                    invertible(0, 0, "S", flag),
                    invertible(1, GRID, "R", flag),
                    output(right, 0, "Q"),
                    output(right, GRID, "¬Q"),
                ];
            }
            Kind::SrFlipFlop | Kind::JkAsync => {
                let mut pins: Vec<_> = self
                    .kind
                    .inverted_pin_names()
                    .iter()
                    .enumerate()
                    .map(|(row, &name)| invertible(row as u8, row as i32 * GRID, name, flag))
                    .collect();
                pins.extend([output(right, 0, "Q"), output(right, GRID, "¬Q")]);
                return pins;
            }
            Kind::JkFlipFlop => {
                return vec![
                    invertible(0, 0, "J", flag),
                    invertible(1, GRID, "Clock", flag),
                    invertible(2, 2 * GRID, "K", flag),
                    output(right, 0, "Q"),
                    output(right, GRID, "¬Q"),
                ];
            }
            Kind::TFlipFlop => {
                let mut pins = Vec::with_capacity(4);
                if self.with_enable {
                    pins.push(invertible(0, 0, "T", flag));
                }
                pins.push(invertible(
                    1,
                    if self.with_enable { GRID } else { 0 },
                    "Clock",
                    flag,
                ));
                pins.extend([output(right, 0, "Q"), output(right, GRID, "¬Q")]);
                return pins;
            }
            Kind::ShiftRegister => {
                return vec![
                    input(0, 0, "Serial in", flag),
                    input(0, GRID, "Clock", flag),
                    input(0, 2 * GRID, "Enable", flag),
                    input(0, 3 * GRID, "Clear", flag),
                    output(right, 0, "Q"),
                ];
            }
            Kind::RegisterBank => {
                let address = Some(self.address_bits);
                return vec![
                    input(0, 0, "Data in", data),
                    input(0, GRID, "Write enable", flag),
                    input(0, 2 * GRID, "Write address", address),
                    input(0, 3 * GRID, "Clock", flag),
                    input(0, 4 * GRID, "Read address A", address),
                    input(0, 5 * GRID, "Read address B", address),
                    output(4 * GRID, 0, "Data A"),
                    output(4 * GRID, GRID, "Data B"),
                ];
            }
            _ => {}
        }
        if self.kind == Kind::Dff {
            return vec![
                input(0, 0, "D", Some(self.bits)),
                invertible(1, GRID, "Clock", Some(1)),
                output(3 * GRID, 0, "Q"),
                output(3 * GRID, 2 * GRID, "¬Q"),
            ];
        }
        if self.kind == Kind::DffAsync {
            return vec![
                invertible(0, 0, "Set", Some(1)),
                invertible(1, GRID, "D", Some(self.bits)),
                invertible(2, 2 * GRID, "Clock", Some(1)),
                invertible(3, 3 * GRID, "Clear", Some(1)),
                output(3 * GRID, 0, "Q"),
                output(3 * GRID, GRID, "¬Q"),
            ];
        }
        if self.kind == Kind::Register {
            return vec![
                input(0, 0, "D", data),
                invertible(1, GRID, "Clock", Some(1)),
                input(0, 2 * GRID, "Enable", Some(1)),
                output(3 * GRID, GRID, "Q"),
            ];
        }
        if matches!(self.kind, Kind::Add | Kind::Subtract) {
            let add = self.kind == Kind::Add;
            return vec![
                input(0, 0, "A", data),
                input(0, GRID, "B", data),
                input(
                    0,
                    2 * GRID,
                    if add { "Carry in" } else { "Borrow in" },
                    Some(1),
                ),
                output(3 * GRID, 0, if add { "Sum" } else { "Difference" }),
                Pin {
                    bits: Some(1),
                    ..output(3 * GRID, GRID, if add { "Carry out" } else { "Borrow out" })
                },
            ];
        }
        match self.kind {
            Kind::Multiply => {
                return vec![
                    input(0, 0, "A", data),
                    input(0, 2 * GRID, "B", data),
                    Pin {
                        bits: Some((self.bits * 2).min(MAX_BUS_WIDTH)),
                        ..output(right, GRID, "Product")
                    },
                ];
            }
            Kind::Compare => {
                let mut pins = vec![input(0, 0, "A", data), input(0, GRID, "B", data)];
                pins.extend(
                    [">", "=", "<"]
                        .into_iter()
                        .enumerate()
                        .map(|(row, name)| Pin {
                            bits: flag,
                            ..output(right, row as i32 * GRID, name)
                        }),
                );
                return pins;
            }
            Kind::Counter | Kind::CounterPreset => {
                let mut pins = vec![
                    input(0, 0, "Enable", flag),
                    invertible(1, GRID, "Clock", flag),
                ];
                if self.kind == Kind::CounterPreset {
                    pins.extend([
                        input(0, 2 * GRID, "Down", flag),
                        input(0, 3 * GRID, "Data", data),
                        input(0, 4 * GRID, "Load", flag),
                    ]);
                }
                pins.push(input(0, pins.len() as i32 * GRID, "Clear", flag));
                pins.extend([
                    output(right, 0, "Count"),
                    Pin {
                        bits: flag,
                        ..output(right, GRID, "Overflow")
                    },
                ]);
                return pins;
            }
            Kind::Negate | Kind::BitCount | Kind::BitExtend => {
                let width = match self.kind {
                    Kind::BitCount => self.count_width(),
                    Kind::BitExtend => self.output_bits,
                    _ => self.bits,
                };
                return vec![
                    input(0, 0, "In", data),
                    Pin {
                        bits: Some(width),
                        ..output(right, 0, "Out")
                    },
                ];
            }
            Kind::BitSelect => {
                return vec![
                    input(
                        0,
                        0,
                        "Data",
                        Some(1 << self.selector_bits.min(MAX_BIT_INDEX_BITS)),
                    ),
                    input(
                        GRID,
                        if self.flip_selector { -GRID } else { GRID },
                        "Select",
                        Some(self.selector_bits),
                    ),
                    Pin {
                        bits: flag,
                        ..output(2 * GRID, 0, "Bit")
                    },
                ];
            }
            Kind::Shift => {
                return vec![
                    input(0, 0, "Data", data),
                    input(0, 2 * GRID, "Shift", Some(self.shift_width())),
                    output(right, GRID, "Out"),
                ];
            }
            Kind::PinPriorityEncoder => {
                let mut pins: Vec<_> = (0..self.channel_count())
                    .map(|row| Pin {
                        channel: Some(row as u16),
                        ..input(0, row * GRID, "In", flag)
                    })
                    .collect();
                pins.extend([
                    Pin {
                        bits: Some(self.selector_bits),
                        ..output(4 * GRID, 0, "num")
                    },
                    one_bit(4 * GRID, GRID, "any"),
                ]);
                return pins;
            }
            Kind::DigitalDivide => {
                return vec![
                    input(0, 0, "a", data),
                    input(0, GRID, "b", data),
                    output(right, 0, "q"),
                    output(right, GRID, "r"),
                ];
            }
            Kind::PriorityEncoder => {
                return vec![
                    input(0, 0, "Data", data),
                    input(0, 2 * GRID, "Enable", flag),
                    Pin {
                        bits: Some(self.priority_width()),
                        ..output(5 * GRID, 0, "Index")
                    },
                    one_bit(5 * GRID, 2 * GRID, "Valid"),
                ];
            }
            Kind::Divide => {
                return vec![
                    input(0, 0, "Dividend", data),
                    input(0, 2 * GRID, "Divisor", data),
                    output(5 * GRID, 0, "Quotient"),
                    output(5 * GRID, GRID, "Remainder"),
                    one_bit(5 * GRID, 2 * GRID, "Div 0"),
                ];
            }
            Kind::Sram => {
                return vec![
                    input(0, 0, "Address", Some(self.address_bits)),
                    input(0, GRID, "D IN", data),
                    input(0, 2 * GRID, "CS#", flag),
                    input(0, 3 * GRID, "OE#", flag),
                    input(0, 4 * GRID, "WE#", flag),
                    output(5 * GRID, GRID, "D OUT"),
                ];
            }
            Kind::SdCard => {
                return vec![
                    input(0, 0, "SCK", flag),
                    input(0, GRID, "MOSI", flag),
                    input(0, 2 * GRID, "CS#", flag),
                    one_bit(5 * GRID, GRID, "MISO"),
                ];
            }
            Kind::Mos6502 => {
                let right = 8 * GRID;
                return vec![
                    input(0, 0, "PHI2", flag),
                    input(0, GRID, "RESET#", flag),
                    input(0, 2 * GRID, "RDY", flag),
                    input(0, 3 * GRID, "IRQ#", flag),
                    input(0, 4 * GRID, "NMI#", flag),
                    input(0, 5 * GRID, "SO#", flag),
                    input(0, 6 * GRID, "D IN", Some(8)),
                    Pin {
                        bits: Some(16),
                        ..output(right, 0, "A")
                    },
                    one_bit(right, 2 * GRID, "R/W"),
                    one_bit(right, 4 * GRID, "SYNC"),
                    Pin {
                        bits: Some(8),
                        ..output(right, 6 * GRID, "D OUT")
                    },
                ];
            }
            Kind::RomDual => {
                let address = Some(self.address_bits);
                return vec![
                    input(0, 0, "A1", address),
                    input(0, GRID, "s1", flag),
                    input(0, 2 * GRID, "A2", address),
                    input(0, 3 * GRID, "s2", flag),
                    output(right, 0, "D1"),
                    output(right, GRID, "D2"),
                ];
            }
            Kind::LookupTable => {
                let mut pins: Vec<_> = (0..self.address_bits)
                    .map(|row| Pin {
                        channel: Some(u16::from(row)),
                        ..input(
                            0,
                            (i32::from(row)
                                + i32::from(
                                    self.address_bits.is_multiple_of(2)
                                        && row >= self.address_bits / 2,
                                ))
                                * GRID,
                            "In",
                            flag,
                        )
                    })
                    .collect();
                pins.push(output(
                    right,
                    i32::from(self.address_bits / 2) * GRID,
                    "out",
                ));
                return pins;
            }
            kind if let Some(layout) = ram::layout(kind) => {
                return layout.schematic_pins(self, legacy);
            }
            Kind::Rom => {
                return vec![
                    input(0, 0, "Address", Some(self.address_bits)),
                    input(0, 2 * GRID, "Select", flag),
                    output(right, GRID, "Data"),
                ];
            }
            Kind::Driver => {
                return vec![
                    input(-GRID, 0, "In", data),
                    input(
                        0,
                        if self.flip_selector { GRID } else { -GRID },
                        "Select",
                        flag,
                    ),
                    output(GRID * (1 + i32::from(self.invert_output)), 0, "Out"),
                ];
            }
            _ => {}
        }
        if self.kind.has_selector() {
            let count = self.channel_count();
            let center = count / 2 * GRID;
            let Point(x, y) = self.selector_offset(false);
            let selector = input(x, y, "Select", Some(self.selector_bits));
            let row = |i| if count == 2 { i * 2 * GRID } else { i * GRID };
            let channel = |i| Some(i as u16);
            if self.kind == Kind::Mux {
                return std::iter::once(selector)
                    .chain((0..count).map(|i| Pin {
                        channel: channel(i),
                        ..input(0, row(i), "In", data)
                    }))
                    .chain([output(2 * GRID, center, "Out")])
                    .collect();
            }
            let input_data = (self.kind == Kind::Demux).then(|| input(0, center, "In", data));
            return std::iter::once(selector)
                .chain(input_data)
                .chain((0..count).map(|i| Pin {
                    channel: channel(i),
                    bits: if self.kind == Kind::Decoder {
                        Some(1)
                    } else {
                        data
                    },
                    ..output(2 * GRID, row(i), "Out")
                }))
                .collect();
        }
        if self.kind == Kind::Not {
            return vec![
                input(0, 0, "In", Some(self.bits)),
                output((2 + i32::from(self.wide)) * GRID, 0, "Out"),
            ];
        }
        if self.kind.fan_in() {
            let n = i32::from(self.inputs);
            let pins = (0..n).map(|i| {
                let gap = i32::from(n % 2 == 0 && i >= n / 2);
                invertible(i as u8, (i + gap) * GRID, "In", Some(self.bits))
            });
            let width = 3 + i32::from(self.wide) + i32::from(self.kind.inverted());
            return pins
                .chain([output(width * GRID, n / 2 * GRID, "Out")])
                .collect();
        }
        Vec::new()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Circuit {
    pub analog: Option<AnalogSettings>,
    pub nodes: Vec<Node>,
    pub wires: Vec<Wire>,
    pub symbol: Symbol,
    /// Reusable definitions kept in this document even with no placements.
    pub subcircuits: Vec<Arc<Module>>,
}

/// An inverse edit stores only the portions of a design that changed.
pub struct CircuitEdit {
    nodes: Option<NodeEdit>,
    wires: Option<Splice<Wire>>,
    symbol: Option<Symbol>,
    analog: Option<Option<AnalogSettings>>,
    subcircuits: Option<Vec<Arc<Module>>>,
}

enum NodeEdit {
    Splice(Splice<Node>),
    InitialValues(Vec<(usize, u64)>),
}

/// Unchanged ends of a contiguous sequence edit. Same-length edits keep
/// positional identity; callers can check the content of each mapped item.
pub struct EditPositions {
    before: usize,
    after: usize,
    prefix: usize,
    suffix: usize,
}

impl EditPositions {
    fn identity(len: usize) -> Self {
        Self {
            before: len,
            after: len,
            prefix: len,
            suffix: 0,
        }
    }

    pub fn for_reuse<T: PartialEq>(before: &[T], after: &[T]) -> Self {
        if before.len() == after.len() {
            Self::identity(before.len())
        } else {
            Self::between(before, after)
        }
    }

    pub fn between<T: PartialEq>(before: &[T], after: &[T]) -> Self {
        let prefix = before.iter().zip(after).take_while(|(a, b)| a == b).count();
        let suffix = before[prefix..]
            .iter()
            .rev()
            .zip(after[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        Self {
            before: before.len(),
            after: after.len(),
            prefix,
            suffix,
        }
    }

    pub fn changes_count(&self) -> bool {
        self.before != self.after
    }

    pub fn after_index(&self, before_index: usize) -> Option<usize> {
        self.remap(before_index, self.before, self.after)
    }

    pub fn before_index(&self, after_index: usize) -> Option<usize> {
        self.remap(after_index, self.after, self.before)
    }

    fn remap(&self, index: usize, from: usize, to: usize) -> Option<usize> {
        if index >= from {
            return None;
        }
        if from == to || index < self.prefix {
            Some(index)
        } else if index >= from - self.suffix {
            Some(to - (from - index))
        } else {
            None
        }
    }
}

struct Splice<T> {
    start: usize,
    replaced: usize,
    values: Vec<T>,
}

impl<T: PartialEq> Splice<T> {
    fn between(mut previous: Vec<T>, current: &[T]) -> Option<Self> {
        let positions = EditPositions::between(&previous, current);
        let start = positions.prefix;
        if start == positions.before && start == positions.after {
            return None;
        }
        let end = positions.before - positions.suffix;
        let mut values = Vec::with_capacity(end - start);
        previous.truncate(end);
        values.extend(previous.drain(start..));
        Some(Self {
            start,
            replaced: positions.after - positions.suffix - start,
            values,
        })
    }

    fn apply(self, current: &mut Vec<T>) -> Self {
        let replaced = self.values.len();
        let values = current
            .splice(self.start..self.start + self.replaced, self.values)
            .collect();
        Self {
            start: self.start,
            replaced,
            values,
        }
    }
}

impl CircuitEdit {
    pub fn between(previous: Circuit, current: &Circuit) -> Option<Self> {
        let nodes = Splice::between(previous.nodes, &current.nodes).map(NodeEdit::Splice);
        let wires = Splice::between(previous.wires, &current.wires);
        let symbol = (previous.symbol != current.symbol).then_some(previous.symbol);
        let analog = (previous.analog != current.analog).then_some(previous.analog);
        let subcircuits =
            (previous.subcircuits != current.subcircuits).then_some(previous.subcircuits);
        (nodes.is_some()
            || wires.is_some()
            || symbol.is_some()
            || analog.is_some()
            || subcircuits.is_some())
        .then_some(Self {
            nodes,
            wires,
            symbol,
            analog,
            subcircuits,
        })
    }

    pub fn node(index: usize, previous: Node) -> Self {
        Self {
            nodes: Some(NodeEdit::Splice(Splice {
                start: index,
                replaced: 1,
                values: vec![previous],
            })),
            wires: None,
            symbol: None,
            analog: None,
            subcircuits: None,
        }
    }

    /// Records the previous startup values at distinct existing node indices.
    /// Applying the edit swaps K values in O(K) time and O(1) auxiliary space.
    pub fn initial_values(previous: Vec<(usize, u64)>) -> Self {
        Self {
            nodes: Some(NodeEdit::InitialValues(previous)),
            wires: None,
            symbol: None,
            analog: None,
            subcircuits: None,
        }
    }

    pub fn apply(self, circuit: &mut Circuit) -> Self {
        Self {
            nodes: self.nodes.map(|change| match change {
                NodeEdit::Splice(change) => NodeEdit::Splice(change.apply(&mut circuit.nodes)),
                NodeEdit::InitialValues(mut values) => {
                    for (index, initial) in &mut values {
                        std::mem::swap(initial, &mut circuit.nodes[*index].initial);
                    }
                    NodeEdit::InitialValues(values)
                }
            }),
            wires: self.wires.map(|change| change.apply(&mut circuit.wires)),
            symbol: self
                .symbol
                .map(|previous| std::mem::replace(&mut circuit.symbol, previous)),
            analog: self
                .analog
                .map(|previous| std::mem::replace(&mut circuit.analog, previous)),
            subcircuits: self
                .subcircuits
                .map(|previous| std::mem::replace(&mut circuit.subcircuits, previous)),
        }
    }

    pub fn node_positions(&self, len: usize) -> EditPositions {
        if let Some(NodeEdit::Splice(change)) = &self.nodes {
            EditPositions {
                before: len - change.replaced + change.values.len(),
                after: len,
                prefix: change.start,
                suffix: len - change.start - change.replaced,
            }
        } else {
            EditPositions::identity(len)
        }
    }

    pub fn changes_wires(&self) -> bool {
        self.wires.is_some()
    }
}

impl Circuit {
    pub fn half_adder() -> Self {
        let mut nodes = vec![
            Node::new(Kind::Input, Point(0, 0), "A"),
            Node::new(Kind::Input, Point(0, 160), "B"),
            Node::new(Kind::Xor, Point(200, 0), ""),
            Node::new(Kind::And, Point(200, 120), ""),
            Node::new(Kind::Output, Point(380, 20), "SUM"),
            Node::new(Kind::Output, Point(380, 140), "CARRY"),
        ];
        nodes[0].initial = 1;
        let wires = [
            ((0, 0), (60, 0)),
            ((60, 0), (200, 0)),
            ((60, 0), (60, 120)),
            ((60, 120), (200, 120)),
            ((0, 160), (120, 160)),
            ((120, 160), (200, 160)),
            ((120, 160), (120, 40)),
            ((120, 40), (200, 40)),
            ((260, 20), (380, 20)),
            ((260, 140), (380, 140)),
        ]
        .map(|((ax, ay), (bx, by))| Wire(Point(ax, ay), Point(bx, by)))
        .into();
        Self {
            nodes,
            wires,
            ..Self::default()
        }
    }

    pub fn wire_path(&mut self, path: &[Point]) {
        for &point in path {
            let mut additions = Vec::new();
            self.wires.retain(|wire| {
                if point != wire.0 && point != wire.1 && wire.contains(point) {
                    additions.push(Wire(wire.0, point));
                    additions.push(Wire(point, wire.1));
                    false
                } else {
                    true
                }
            });
            self.wires.extend(additions);
        }
        for pair in path.windows(2) {
            let wire = Wire(pair[0], pair[1]);
            if wire.0 != wire.1
                && !self
                    .wires
                    .iter()
                    .any(|w| *w == wire || *w == Wire(wire.1, wire.0))
            {
                self.wires.push(wire);
            }
        }
    }

    /// Makes every contact a junction: a wire is split at each pin and wire
    /// end that lies along it. Connectivity joins wires only at their ends, so
    /// this is what connects a part or a wire that touches the middle of
    /// another wire. Returns whether a wire was split.
    pub fn join_contacts(&mut self) -> bool {
        self.join_contacts_where(|_, _| true, None)
    }

    /// [`Self::join_contacts`] for the contacts an edit made: those of a pin
    /// or a wire that `previous` does not have at the same place. A contact
    /// that was already there stays as it was.
    pub fn join_new_contacts(&mut self, previous: &Self) -> bool {
        self.join_new_contacts_tracking(previous, None)
    }

    /// Like `join_new_contacts`, but can update the index where appended
    /// wires begin after earlier wires split or overlapping pieces are merged.
    /// Building the previous point and wire sets takes expected O(P + W)
    /// time and space for P previous pin/end contacts and W previous wires,
    /// in addition to the contact-splitting pass.
    pub fn join_new_contacts_tracking(
        &mut self,
        previous: &Self,
        appended_at: Option<&mut usize>,
    ) -> bool {
        use std::collections::HashSet;
        let old_points: HashSet<Point> = previous.contact_points().collect();
        let old_wires: HashSet<(Point, Point)> = previous
            .wires
            .iter()
            .map(|wire| (wire.0.min(wire.1), wire.0.max(wire.1)))
            .collect();
        self.join_contacts_where(
            |wire, point| {
                !old_points.contains(&point)
                    || !old_wires.contains(&(wire.0.min(wire.1), wire.0.max(wire.1)))
            },
            appended_at,
        )
    }

    /// The points that connect: every pin and both ends of every wire.
    fn contact_points(&self) -> impl Iterator<Item = Point> + '_ {
        self.nodes
            .iter()
            .flat_map(|node| node.positioned_pins().map(|(_, point)| point))
            .chain(self.wires.iter().flat_map(|wire| [wire.0, wire.1]))
    }

    // For C pin/end contacts before deduplication, W wires and S output
    // pieces, worst-case time is O(C log(C + 1) + W * C log(C + 1)), with
    // expected constant-time hash lookups, and scratch space is O(C + S).
    fn join_contacts_where(
        &mut self,
        joins: impl Fn(Wire, Point) -> bool,
        appended_at: Option<&mut usize>,
    ) -> bool {
        let mut points: Vec<Point> = self.contact_points().collect();
        points.sort_unstable();
        points.dedup();
        // Most wires are horizontal or vertical, so look their contacts up by
        // row and column instead of testing every point.
        let mut rows: HashMap<i32, Vec<i32>> = HashMap::new();
        let mut columns: HashMap<i32, Vec<i32>> = HashMap::new();
        for &Point(x, y) in &points {
            rows.entry(y).or_default().push(x);
            columns.entry(x).or_default().push(y);
        }
        rows.values_mut().for_each(|row| row.sort_unstable());
        let between = |line: Option<&Vec<i32>>, a: i32, b: i32| -> Vec<i32> {
            let (low, high) = (a.min(b), a.max(b));
            line.map_or_else(Vec::new, |line| {
                let start = line.partition_point(|&value| value <= low);
                let end = line.partition_point(|&value| value < high);
                line[start..end.max(start)].to_vec()
            })
        };
        let mut split = false;
        let mut wires = Vec::with_capacity(self.wires.len());
        let first_appended = appended_at.as_deref().copied();
        let mut split_boundary = None;
        for (index, &wire) in self.wires.iter().enumerate() {
            if first_appended == Some(index) {
                split_boundary = Some(wires.len());
            }
            let Wire(a, b) = wire;
            let mut cuts: Vec<Point> = if a.1 == b.1 {
                between(rows.get(&a.1), a.0, b.0)
                    .into_iter()
                    .map(|x| Point(x, a.1))
                    .collect()
            } else if a.0 == b.0 {
                between(columns.get(&a.0), a.1, b.1)
                    .into_iter()
                    .map(|y| Point(a.0, y))
                    .collect()
            } else {
                points
                    .iter()
                    .copied()
                    .filter(|&point| point != a && point != b && wire.contains(point))
                    .collect()
            };
            cuts.retain(|&point| joins(wire, point));
            if cuts.is_empty() {
                wires.push(wire);
                continue;
            }
            split = true;
            // Order the cuts from the wire's first end to its second.
            cuts.sort_unstable_by_key(|&Point(x, y)| {
                (i64::from(x) - i64::from(a.0)).abs() + (i64::from(y) - i64::from(a.1)).abs()
            });
            let mut from = a;
            for point in cuts.into_iter().chain([b]) {
                wires.push(Wire(from, point));
                from = point;
            }
        }
        if split {
            // Overlapping wires split into equal pieces.
            let mut seen = std::collections::HashSet::new();
            let key = |wire: &Wire| (wire.0.min(wire.1), wire.0.max(wire.1));
            if let Some(appended_at) = appended_at {
                let boundary = split_boundary.unwrap_or(wires.len());
                let mut index = 0;
                *appended_at = 0;
                wires.retain(|wire| {
                    let keep = seen.insert(key(wire));
                    *appended_at += usize::from(index < boundary && keep);
                    index += 1;
                    keep
                });
            } else {
                wires.retain(|wire| seen.insert(key(wire)));
            }
            self.wires = wires;
        }
        split
    }

    /// Wires each pin that left its version 1 position to that position when
    /// a wire or another pin was attached there. Subcircuit definitions are
    /// left as they are.
    pub fn connect_moved_pins(&mut self) {
        let moved: Vec<_> = self.nodes.iter().flat_map(Node::moved_pins).collect();
        if moved.is_empty() {
            return;
        }
        let mut pins = HashMap::<Point, usize>::new();
        for node in &self.nodes {
            for pin in node.pins_in(true) {
                *pins.entry(node.transform(pin.offset)).or_default() += 1;
            }
        }
        let attached: Vec<_> = moved
            .into_iter()
            .filter(|(old, _)| pins[old] > 1 || self.wires.iter().any(|wire| wire.contains(*old)))
            .collect();
        for (old, new) in attached {
            self.wire_path(&[old, new]);
        }
    }

    /// Reconnects each moved selector to the wire ends and pins at its old
    /// position. A lone incoming wire can be shortened if it passes through
    /// the new position. Shared contacts retain their old junction.
    ///
    /// For N components, P pins, S moved selectors and W original wires,
    /// expected time is O(N + P + S * (W + S)) with O(N + S) scratch.
    pub fn connect_moved_selectors(&mut self) {
        let moves: Vec<_> = self.nodes.iter().map(Node::moved_selector).collect();
        let mut old_pin_counts: HashMap<_, usize> =
            moves.iter().flatten().map(|&(old, _)| (old, 0)).collect();
        if old_pin_counts.is_empty() {
            return;
        }
        for (node, motion) in self.nodes.iter().zip(&moves) {
            for (pin, at) in node.positioned_pins() {
                let old_at = match motion {
                    Some((old, new)) if pin.name == "Select" && at == *new => *old,
                    _ => at,
                };
                if let Some(count) = old_pin_counts.get_mut(&old_at) {
                    *count += 1;
                }
            }
        }

        for (old, new) in moves.into_iter().flatten() {
            let mut contacts = self.wires.iter().enumerate().filter(|(_, wire)| {
                wire.0 != wire.1 && (wire.0 == old || wire.1 == old)
            });
            let first = contacts.next().map(|(index, &wire)| (index, wire));
            let shared = old_pin_counts[&old] > 1 || contacts.next().is_some();
            if let Some((index, wire)) = first
                && !shared
                && wire.contains(new)
            {
                self.wires[index] = if wire.0 == old {
                    Wire(new, wire.1)
                } else {
                    Wire(wire.0, new)
                };
            } else if (first.is_some() || shared)
                && !self.wires.iter().any(|wire| *wire == Wire(old, new) || *wire == Wire(new, old))
            {
                // Native digital wires connect at endpoints. Avoid splitting
                // unrelated wires that happen to cross the bridge endpoints.
                self.wires.push(Wire(old, new));
            }
        }
        self.wires.retain(|wire| wire.0 != wire.1);
    }

    fn node_wire_remap(&self, index: usize, replacement: &Node) -> HashMap<Point, Point> {
        let old = &self.nodes[index];
        let new_pins = replacement.pins();
        let mut remap = HashMap::new();
        for (i, pin) in old.pins().into_iter().enumerate() {
            let old_point = old.transform(pin.offset);
            let same = if let (Some(old_module), Some(new_module), Some(channel)) =
                (&old.module, &replacement.module, pin.channel)
                && let Some(port) = old_module.ports.get(usize::from(channel))
            {
                new_pins.iter().find(|next| {
                    next.channel
                        .and_then(|id| new_module.ports.get(usize::from(id)))
                        .is_some_and(|next_port| port.matches(next_port))
                })
            } else if old.kind.fan_in() && !pin.output {
                new_pins.get(i).filter(|p| !p.output)
            } else {
                new_pins
                    .iter()
                    .find(|p| (p.name, p.output, p.channel) == (pin.name, pin.output, pin.channel))
            };
            if let Some(next) = same {
                let new_point = replacement.transform(next.offset);
                if old_point != new_point {
                    remap.insert(old_point, new_point);
                }
            } else if (old.kind == Kind::TFlipFlop && pin.name == "T"
                || old.kind == Kind::MatrixDisplay)
                && new_pins
                    .iter()
                    .any(|pin| replacement.transform(pin.offset) == old_point)
            {
                // Leave the old wire short of a different pin that takes its place.
                remap.insert(old_point, old.transform(pin.offset + Point(-GRID, 0)));
            }
        }
        remap
    }

    fn replace_node(
        &mut self,
        index: usize,
        replacement: Node,
        remap: &HashMap<Point, Point>,
    ) -> Node {
        if !remap.is_empty() {
            for Wire(a, b) in &mut self.wires {
                *a = remap.get(a).copied().unwrap_or(*a);
                *b = remap.get(b).copied().unwrap_or(*b);
            }
            self.wires.retain(|w| w.0 != w.1);
        }
        std::mem::replace(&mut self.nodes[index], replacement)
    }

    pub fn set_node(&mut self, index: usize, replacement: Node) {
        let remap = self.node_wire_remap(index, &replacement);
        self.replace_node(index, replacement, &remap);
    }

    pub fn set_node_recorded(&mut self, index: usize, replacement: Node) -> Option<CircuitEdit> {
        if self.nodes[index] == replacement {
            return None;
        }
        let remap = self.node_wire_remap(index, &replacement);
        let wires = (!remap.is_empty()).then(|| self.wires.clone());
        let previous = self.replace_node(index, replacement, &remap);
        Some(CircuitEdit {
            wires: wires.and_then(|wires| Splice::between(wires, &self.wires)),
            ..CircuitEdit::node(index, previous)
        })
    }

    pub fn move_node(&mut self, index: usize, pos: Point, rotation: u8) {
        let mut node = self.nodes[index].clone();
        node.pos = pos;
        node.rotation = rotation;
        self.set_node(index, node);
    }

    pub fn analog_circuit() -> Self {
        Self {
            analog: Some(AnalogSettings::default()),
            ..Self::default()
        }
    }

    pub fn chip_settings(&self) -> (bool, Package) {
        (
            self.symbol.layout == SymbolLayout::Dil,
            Package::from_symbol(&self.symbol),
        )
    }

    pub fn configure_chip(&mut self, enabled: bool, package: Package, pins: &[(usize, u16)]) {
        let current = self.symbol.layout == SymbolLayout::Dil;
        if !enabled && !current {
            return;
        }
        if enabled {
            self.symbol.layout = SymbolLayout::Dil;
            self.symbol.width = package.width;
            self.symbol.pin_count = package.count;
            self.symbol.pin_spacing = package.spacing;
        } else {
            self.symbol.layout = SymbolLayout::Default;
        }
        for &(index, number) in pins {
            self.nodes[index].pin_number = Some(number);
        }
    }

    pub fn unsupported(&self) -> usize {
        fn count(circuit: &Circuit, cache: &mut HashMap<*const Module, usize>) -> usize {
            circuit.nodes.iter().fold(0usize, |total, node| {
                let own = usize::from(
                    node.kind == Kind::Other
                        || node.library_options_unsupported()
                        || node.splitter.as_ref().is_some_and(|s| s.ports.is_err())
                        || node.kind == Kind::Subcircuit && !node.module_usable(),
                );
                let children = node.module.as_ref().map_or(0, |module| {
                    let key = Arc::as_ptr(module);
                    if let Some(&cached) = cache.get(&key) {
                        return cached;
                    }
                    let count = count(&module.circuit, cache);
                    cache.insert(key, count);
                    count
                });
                total.saturating_add(own).saturating_add(children)
            })
        }
        count(self, &mut HashMap::new())
    }

    pub fn has_sequential_parts(&self) -> bool {
        fn has_storage(
            circuit: &Circuit,
            seen: &mut std::collections::HashSet<*const Module>,
        ) -> bool {
            circuit.nodes.iter().any(|node| {
                node.kind.stores_data()
                    || node.module.as_ref().is_some_and(|module| {
                        seen.insert(Arc::as_ptr(module)) && has_storage(&module.circuit, seen)
                    })
            })
        }
        self.nodes.iter().any(|node| node.kind == Kind::Clock)
            || has_storage(self, &mut std::collections::HashSet::new())
    }
}

#[cfg(test)]
mod clock_tests {
    use super::*;

    fn clock(frequency: u32) -> Node {
        let mut clock = Node::new(Kind::Clock, Point(0, 0), "");
        clock.frequency = frequency;
        clock
    }

    #[test]
    fn clocks_up_to_the_digital_limit_keep_whole_microsecond_half_periods() {
        assert_eq!(clock(200_000).clock_durations(), [2e-6, 2e-6]);
        assert_eq!(clock(300_000).clock_durations(), [1e-6, 1e-6]);
        assert_eq!(clock(500_000).clock_durations(), [1e-6, 1e-6]);
    }

    #[test]
    fn faster_clocks_are_paced_at_their_exact_period_up_to_the_limit() {
        assert_eq!(clock(1_000_000).clock_durations(), [5e-7, 5e-7]);
        assert!(!clock(1_000_000).clock_unpaced());
        assert!(!clock(MAX_PACED_CLOCK_HZ).clock_unpaced());
        assert!(clock(MAX_PACED_CLOCK_HZ + 1).clock_unpaced());
    }
}

#[cfg(test)]
mod edit_position_tests {
    use super::EditPositions;

    #[test]
    fn remaps_unchanged_ends_and_rejects_the_replaced_span() {
        let positions = EditPositions::between(&[1, 2, 3, 4, 5], &[1, 8, 2, 9, 4, 5]);
        assert!(positions.changes_count());
        let forward = (0..=5).map(|index| positions.after_index(index));
        let backward = (0..=6).map(|index| positions.before_index(index));
        assert!(forward.eq([Some(0), None, None, Some(4), Some(5), None]));
        assert!(backward.eq([Some(0), None, None, None, Some(3), Some(4), None]));

        let positions = EditPositions::between(&[1, 2], &[1, 3]);
        assert!(!positions.changes_count());
        assert_eq!(positions.after_index(1), Some(1));
        assert_eq!(positions.before_index(1), Some(1));
    }
}

#[cfg(test)]
mod inverted_pin_tests {
    use super::*;

    #[test]
    fn inverted_and_plain_inputs_share_one_column() {
        let mut parts = Vec::new();
        for kind in [Kind::And, Kind::Or, Kind::Xor, Kind::Nand] {
            let mut gate = Node::new(kind, Point(0, 0), "");
            gate.inputs = 3;
            gate.async_invert = 0b010;
            parts.push(gate);
        }
        for kind in [
            Kind::Dff,
            Kind::DffAsync,
            Kind::JkFlipFlop,
            Kind::JkAsync,
            Kind::SrFlipFlop,
            Kind::TFlipFlop,
            Kind::SrLatch,
            Kind::Register,
            Kind::Counter,
            Kind::CounterPreset,
            Kind::RamSelected,
            Kind::Eeprom,
        ] {
            let mut part = Node::new(kind, Point(0, 0), "");
            part.async_invert = 0b10;
            parts.push(part);
        }
        for part in parts {
            let pins = part.pins();
            let inputs = || pins.iter().filter(|pin| !pin.output);
            assert_eq!(
                inputs().filter(|pin| pin.inverted).count(),
                1,
                "{:?}",
                part.kind
            );
            assert!(inputs().all(|pin| pin.offset.0 == 0), "{:?}", part.kind);
            // The version 1 layout moved the inverted input alone.
            let old: Vec<_> = part.pins_in(true).iter().map(|pin| pin.offset).collect();
            let moved: Vec<_> = pins
                .iter()
                .zip(&old)
                .filter(|(pin, old)| pin.offset != **old)
                .map(|(pin, old)| (pin.inverted, *old - pin.offset))
                .collect();
            assert_eq!(moved, [(true, Point(-GRID, 0))], "{:?}", part.kind);
        }
    }

    #[test]
    fn select_pins_stand_outside_the_body_in_every_configuration() {
        for kind in [Kind::Mux, Kind::Demux, Kind::Decoder] {
            for selector_bits in 1..=3 {
                for flip_selector in [false, true] {
                    let mut node = Node::new(kind, Point(0, 0), "");
                    node.selector_bits = selector_bits;
                    node.flip_selector = flip_selector;
                    let pins = node.pins();
                    let select = pins.iter().find(|pin| pin.name == "Select").unwrap();
                    let rows: Vec<_> = pins
                        .iter()
                        .filter(|pin| pin.name != "Select")
                        .map(|pin| pin.offset.1)
                        .collect();
                    let expected = if flip_selector {
                        rows.iter().min().unwrap() - GRID
                    } else {
                        node.last_channel_row() + GRID
                    };
                    assert_eq!(select.offset, Point(GRID, expected), "{kind:?} {selector_bits}");
                    assert!(rows.iter().all(|&row| (row - expected).abs() >= GRID));
                }
            }
        }
    }

    #[test]
    fn moved_select_pins_keep_what_was_attached_in_any_orientation() {
        for (rotation, mirrored) in [(0, false), (1, false), (2, true), (3, true)] {
            for flip_selector in [false, true] {
                let mut decoder = Node::new(Kind::Decoder, Point(100, 100), "");
                decoder.selector_bits = 2;
                decoder.flip_selector = flip_selector;
                decoder.rotation = rotation;
                decoder.mirrored = mirrored;
                let (old, new) = decoder.moved_selector().unwrap();
                let beyond = Point(2 * new.0 - old.0, 2 * new.1 - old.1) + (new - old);
                let aside = old + Point(new.1 - old.1, new.0 - old.0);

                // A wire that came in through the new position is cut back to it.
                let mut through = Circuit {
                    nodes: vec![decoder.clone()],
                    wires: vec![Wire(beyond, old)],
                    ..Default::default()
                };
                through.connect_moved_selectors();
                assert_eq!(through.wires, [Wire(beyond, new)], "{rotation} {flip_selector}");

                // A wire that came in from the side keeps its end and gains a link.
                let mut sideways = Circuit {
                    nodes: vec![decoder.clone()],
                    wires: vec![Wire(aside, old)],
                    ..Default::default()
                };
                sideways.connect_moved_selectors();
                assert_eq!(sideways.wires.len(), 2, "{rotation} {flip_selector}");
                assert!(sideways.wires.contains(&Wire(aside, old)));
                assert!(
                    sideways
                        .wires
                        .iter()
                        .any(|wire| wire.contains(old) && wire.contains(new))
                );

                // Nothing attached: nothing added.
                let mut alone = Circuit {
                    nodes: vec![decoder],
                    ..Default::default()
                };
                alone.connect_moved_selectors();
                assert!(alone.wires.is_empty());
            }
        }
        // A multiplexer with more than two channels keeps its select position.
        let mut mux = Node::new(Kind::Mux, Point(0, 0), "");
        mux.selector_bits = 2;
        assert_eq!(mux.moved_selector(), None);
    }

    #[test]
    fn moved_pins_are_wired_to_what_was_attached_in_any_orientation() {
        for (rotation, mirrored) in [(0, false), (1, false), (2, true), (3, true)] {
            let mut gate = Node::new(Kind::And, Point(100, 100), "");
            gate.async_invert = 0b11;
            gate.rotation = rotation;
            gate.mirrored = mirrored;
            let old: Vec<_> = gate
                .pins_in(true)
                .iter()
                .map(|pin| gate.transform(pin.offset))
                .collect();
            let new: Vec<_> = gate.positioned_pins().map(|(_, point)| point).collect();
            // A wire passes through the old position of input 0. Input 1 is free.
            let step = old[0] - new[0];
            let through = Wire(
                old[0] + Point(step.1, step.0),
                old[0] - Point(step.1, step.0),
            );
            let mut circuit = Circuit {
                nodes: vec![gate],
                wires: vec![through],
                ..Circuit::default()
            };
            circuit.connect_moved_pins();
            assert_eq!(circuit.wires.len(), 3, "the crossed wire is split");
            assert!(circuit.wires.contains(&Wire(old[0], new[0])));
            assert!(circuit.wires.iter().all(|wire| !wire.contains(new[1])));
            let wires = circuit.wires.clone();
            circuit.nodes[0].async_invert = 0;
            circuit.connect_moved_pins();
            assert_eq!(circuit.wires, wires);
        }
    }
}

#[cfg(test)]
mod contact_tests {
    use super::*;

    fn wire(a: (i32, i32), b: (i32, i32)) -> Wire {
        Wire(Point(a.0, a.1), Point(b.0, b.1))
    }

    #[test]
    fn a_wire_is_split_where_pins_and_wire_ends_lie_along_it() {
        let mut circuit = Circuit {
            // The output's pin is at its position.
            nodes: vec![Node::new(Kind::Output, Point(60, 0), "Y")],
            wires: vec![
                wire((100, 0), (0, 0)),
                wire((20, 0), (20, 40)),
                wire((80, -40), (80, 40)),
                wire((0, 100), (40, 140)),
                wire((20, 120), (20, 200)),
            ],
            ..Circuit::default()
        };
        assert!(circuit.join_contacts());
        assert_eq!(
            circuit.wires,
            [
                // Cut in the wire's own direction at the pin and the wire end.
                wire((100, 0), (60, 0)),
                wire((60, 0), (20, 0)),
                wire((20, 0), (0, 0)),
                wire((20, 0), (20, 40)),
                // A crossing without an end on it stays whole.
                wire((80, -40), (80, 40)),
                wire((0, 100), (20, 120)),
                wire((20, 120), (40, 140)),
                wire((20, 120), (20, 200)),
            ]
        );
        assert!(!circuit.join_contacts());
    }

    #[test]
    fn overlapping_wires_join_without_duplicate_pieces() {
        let mut circuit = Circuit {
            wires: vec![wire((0, 0), (100, 0)), wire((150, 0), (50, 0))],
            ..Circuit::default()
        };
        assert!(circuit.join_contacts());
        assert_eq!(
            circuit.wires,
            [
                wire((0, 0), (50, 0)),
                wire((50, 0), (100, 0)),
                wire((150, 0), (100, 0)),
            ]
        );
    }

    #[test]
    fn an_edit_joins_only_the_contacts_it_made() {
        // A wire end already rests on the first wire without a junction.
        let before = Circuit {
            wires: vec![wire((0, 0), (100, 0)), wire((40, 0), (40, 60))],
            ..Circuit::default()
        };
        let mut unchanged = before.clone();
        assert!(!unchanged.join_new_contacts(&before));

        let mut edited = before.clone();
        edited
            .nodes
            .push(Node::new(Kind::Output, Point(80, 0), "Y"));
        edited.wires.push(wire((40, 30), (90, 30)));
        assert!(edited.join_new_contacts(&before));
        assert_eq!(
            edited.wires,
            [
                wire((0, 0), (80, 0)),
                wire((80, 0), (100, 0)),
                wire((40, 0), (40, 30)),
                wire((40, 30), (40, 60)),
                wire((40, 30), (90, 30)),
            ]
        );
    }
}
