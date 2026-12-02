use crate::bus::Splitter;
use crate::circuit::{Circuit, GRID, Kind, Node, NumberFormat, Point, ShiftMode};
use crate::keypad::{KEY_BITS, KeypadMode};
use crate::rom::RomImage;
use crate::{chips, subcircuit};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Example {
    HalfAdder,
    BusAdder,
    Router,
    Register,
    Counter,
    AutomaticCounter,
    BusSwap,
    TunnelDisplay,
    ClockedRom,
    Mos6502System,
    PriorityEncoder,
    Divider,
    SerialLatch,
    Nand,
    Equality,
    Inverter,
    Subtractor,
    Multiplier,
    SignedCompare,
    Negate,
    CountOnes,
    SignExtend,
    LogicalShift,
    ArithmeticShift,
    RotateBits,
    BitSelector,
    Decoder,
    TriState,
    FlipFlop,
    SetClear,
    PresetCounter,
    InverterChip,
    SwitchLights,
    PwmTone,
    TelephoneKeypad,
    ClockedDelay,
    PulledBus,
    LiveRegisterBank,
    PixelPainter,
    TerminalKeyboard,
}

impl Example {
    pub const GROUPS: &[(&str, &[Self])] = &[
        (
            "Logic basics",
            &[Self::HalfAdder, Self::Nand, Self::Equality, Self::Inverter],
        ),
        (
            "Arithmetic & bits",
            &[
                Self::BusAdder,
                Self::Subtractor,
                Self::Multiplier,
                Self::Divider,
                Self::SignedCompare,
                Self::Negate,
                Self::CountOnes,
                Self::SignExtend,
                Self::LogicalShift,
                Self::ArithmeticShift,
                Self::RotateBits,
            ],
        ),
        (
            "Buses & routing",
            &[
                Self::Router,
                Self::BusSwap,
                Self::BitSelector,
                Self::Decoder,
                Self::PriorityEncoder,
                Self::TriState,
                Self::PulledBus,
            ],
        ),
        (
            "Memory & clocks",
            &[
                Self::FlipFlop,
                Self::SetClear,
                Self::Register,
                Self::Counter,
                Self::AutomaticCounter,
                Self::PresetCounter,
                Self::PwmTone,
                Self::TelephoneKeypad,
                Self::ClockedDelay,
                Self::LiveRegisterBank,
            ],
        ),
        (
            "Displays",
            &[
                Self::TunnelDisplay,
                Self::ClockedRom,
                Self::SwitchLights,
                Self::PixelPainter,
                Self::TerminalKeyboard,
            ],
        ),
        ("Chips", &[Self::InverterChip, Self::SerialLatch]),
        ("Processors", &[Self::Mos6502System]),
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::HalfAdder => "Half-adder",
            Self::PwmTone => "PWM tone oscillator",
            Self::TelephoneKeypad => "Telephone keypad tones",
            Self::PixelPainter => "LCD pixel painter",
            Self::TerminalKeyboard => "UART keyboard and terminal",
            Self::ClockedDelay => "Clocked buffer delay",
            Self::PulledBus => "Tri-state bus with pull-up",
            Self::LiveRegisterBank => "Two-port register bank",
            Self::SwitchLights => "DIP switches and LED array",
            Self::BusAdder => "4-bit adder",
            Self::Router => "Signal router",
            Self::Register => "Enabled register",
            Self::Counter => "4-bit counter",
            Self::AutomaticCounter => "Automatic counter",
            Self::BusSwap => "Bus splitter and joiner",
            Self::TunnelDisplay => "Hex display through a tunnel",
            Self::ClockedRom => "Clocked ROM display",
            Self::PriorityEncoder => "Priority encoder",
            Self::Divider => "Quotient and remainder",
            Self::SerialLatch => "74HC595 serial-to-parallel register",
            Self::Mos6502System => "MOS 6502 with RAM and ROM",
            Self::Nand => "NAND gate",
            Self::InverterChip => "7404 inverter chip",
            Self::Equality => "XNOR equality",
            Self::Inverter => "Inverter",
            Self::Subtractor => "4-bit subtractor",
            Self::Multiplier => "4-bit multiplier",
            Self::SignedCompare => "Signed comparison",
            Self::Negate => "Two’s-complement negation",
            Self::CountOnes => "Count set bits",
            Self::SignExtend => "Sign extension",
            Self::LogicalShift => "Logical shift",
            Self::ArithmeticShift => "Arithmetic shift",
            Self::RotateBits => "Rotate bits",
            Self::BitSelector => "Bit selector",
            Self::Decoder => "2-to-4 decoder",
            Self::TriState => "Tri-state buffer",
            Self::FlipFlop => "D flip-flop",
            Self::SetClear => "Flip-flop with set and clear",
            Self::PresetCounter => "Preset up/down counter",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::HalfAdder => "Toggle A or B to see the sum and carry.",
            Self::PulledBus => "Toggle EN to switch between DATA and the pull-up’s default.",
            Self::LiveRegisterBank => {
                "Set DATA and WRITE, then pulse CLK. Select the bank to see every word."
            }
            Self::PwmTone => {
                "A digital clock drives the speaker. Change frequency or high time in Clocks."
            }
            Self::TelephoneKeypad => {
                "Press a keypad button to hear its telephone tone through the speaker."
            }
            Self::PixelPainter => {
                "Set X, Y and COLOR, then raise CLK to paint a pixel. Lower CLK before painting the next pixel."
            }
            Self::TerminalKeyboard => {
                "Click the keyboard and type to send characters to the terminal. Press Shift+Esc to release."
            }
            Self::ClockedDelay => {
                "Set DATA and pulse CLK. The sample appears two rising edges later."
            }
            Self::SwitchLights => {
                "Click any switch to change its light and see the value in each number format."
            }
            Self::BusAdder => "Set A and B, then toggle CIN to see the sum and carry.",
            Self::Router => "Toggle PICK to choose an input and SEND to choose its destination.",
            Self::Register => "Set DATA, enable EN, then click CLK to store the value.",
            Self::Counter => "Click CLK twice per count. Q wraps from 15 back to 0.",
            Self::AutomaticCounter => "Watch Q count. Open Clocks to change the speed.",
            Self::BusSwap => "Change DATA to see the two four-bit groups trade places.",
            Self::TunnelDisplay => "Set HEX to send a digit through the two DIGIT tunnels.",
            Self::ClockedRom => {
                "Click CLK twice per digit. Select ROM to edit the four stored digits."
            }
            Self::PriorityEncoder => {
                "Change DATA to see the index of its highest set bit. VALID goes low when disabled."
            }
            Self::Divider => "Set the dividend and divisor. A zero divisor raises DIV 0.",
            Self::SerialLatch => {
                "Set SER, pulse SRCLK to shift, then pulse RCLK to update the parallel outputs."
            }
            Self::Mos6502System => {
                "Run the clock and browse RAM at $0200. Press RESET to restart the firmware."
            }
            Self::InverterChip => {
                "Toggle IN to test the gate. Double-click the chip to see all six inverters."
            }
            Self::Nand => "Toggle both inputs to see the NAND output go low.",
            Self::Equality => "Toggle A and B. Equal inputs give a high output.",
            Self::Inverter => "Toggle IN to see the complemented output.",
            Self::Subtractor => "Change A, B or BORROW. Check DIFF and the borrow output.",
            Self::Multiplier => "Change either input. PRODUCT is wide enough for the whole result.",
            Self::SignedCompare => {
                "A starts at 15 (−1 in four-bit two’s complement). Compare it with B."
            }
            Self::Negate => "Set IN to see its two’s-complement negative.",
            Self::CountOnes => "Change DATA and check how many ones are in the byte.",
            Self::SignExtend => {
                "DATA starts at 9 (−7 in four bits). The byte output preserves the sign."
            }
            Self::LogicalShift => {
                "Change DATA or AMOUNT. Bits shift left and zeros fill the low end."
            }
            Self::ArithmeticShift => {
                "Shift right to see the sign bit copied into the vacated positions."
            }
            Self::RotateBits => "Shift right and watch bits wrap around to the other end.",
            Self::BitSelector => {
                "Change INDEX to read a single bit from DATA. Index 0 is the low bit."
            }
            Self::Decoder => "Set INDEX to choose which of the four outputs goes high.",
            Self::TriState => "Toggle EN to connect DATA or leave the output floating.",
            Self::FlipFlop => "Change DATA, then click CLK to store it on a rising edge.",
            Self::SetClear => "Release CLEAR, then toggle SET or pulse CLK to change Q.",
            Self::PresetCounter => {
                "Set DATA and turn on LOAD, then pulse CLK. DOWN reverses the count."
            }
        }
    }

    /// The example with a no-connect marker on every pin it leaves unused,
    /// so that an open pin reads as intended.
    pub fn circuit(self) -> Circuit {
        let mut circuit = self.layout();
        mark_unused_pins(&mut circuit);
        circuit
    }

    fn layout(self) -> Circuit {
        match self {
            Self::HalfAdder => Circuit::half_adder(),
            Self::PulledBus => pulled_bus(),
            Self::LiveRegisterBank => demo(
                Kind::RegisterBank,
                8,
                &[
                    ("DATA", 0x25),
                    ("WE", 1),
                    ("WRITE", 1),
                    ("CLK", 0),
                    ("READ A", 1),
                    ("READ B", 0),
                ],
                &["OUT A", "OUT B"],
                |_| {},
            ),
            Self::PwmTone => pwm_tone(),
            Self::TelephoneKeypad => {
                let mut circuit = Circuit::default();
                let mut keypad = part(Kind::DigitKeypad, "", 0, 0, KEY_BITS, 0);
                keypad.keypad_mode = KeypadMode::Tone;
                let mut speaker = part(Kind::Speaker, "", 240, 0, 1, 0);
                speaker.volume = 35;
                circuit.nodes = vec![keypad, speaker];
                connect(&mut circuit, &[(140, 0), (240, 0)]);
                circuit
            }
            Self::PixelPainter => demo(
                Kind::MatrixDisplay,
                1,
                &[("X", 3), ("Y", 2), ("COLOR", 0x1c), ("CLK", 0)],
                &[],
                |node| {
                    node.matrix.width = 8;
                    node.matrix.height = 6;
                },
            ),
            Self::TerminalKeyboard => {
                let mut circuit = Circuit {
                    nodes: vec![
                        part(Kind::Keyboard, "", 0, 0, 1, 0),
                        part(Kind::Terminal, "", 280, 0, 1, 0),
                    ],
                    ..Circuit::default()
                };
                connect(&mut circuit, &[(140, 0), (280, 0)]);
                circuit
            }
            Self::ClockedDelay => demo(
                Kind::DelayedBuffer,
                4,
                &[("DATA", 9), ("CLK", 0)],
                &["OUT"],
                |node| node.delay_cycles = 2,
            ),
            Self::SwitchLights => switch_lights(),
            Self::BusAdder => bus_adder(),
            Self::Router => router(),
            Self::Register => register(),
            Self::Counter => counter(false),
            Self::AutomaticCounter => counter(true),
            Self::BusSwap => bus_swap(),
            Self::TunnelDisplay => tunnel_display(),
            Self::ClockedRom => clocked_rom(),
            Self::PriorityEncoder => demo(
                Kind::PriorityEncoder,
                8,
                &[("DATA", 0x43), ("EN", 1)],
                &["INDEX", "VALID"],
                |_| {},
            ),
            Self::Divider => demo(
                Kind::Divide,
                8,
                &[("DIVIDEND", 35), ("DIVISOR", 6)],
                &["QUOTIENT", "REMAINDER", "DIV 0"],
                |_| {},
            ),
            Self::SerialLatch => serial_latch_demo(),
            Self::Mos6502System => mos6502_system(),
            Self::InverterChip => inverter_chip(),
            Self::Nand => logic_demo(Kind::Nand),
            Self::Equality => logic_demo(Kind::Xnor),
            Self::Inverter => demo(Kind::Not, 1, &[("IN", 1)], &["OUT"], |_| {}),
            Self::Subtractor => demo(
                Kind::Subtract,
                4,
                &[("A", 3), ("B", 5), ("BORROW", 0)],
                &["DIFF", "BOUT"],
                |_| {},
            ),
            Self::Multiplier => demo(
                Kind::Multiply,
                4,
                &[("A", 9), ("B", 7)],
                &["PRODUCT"],
                |_| {},
            ),
            Self::SignedCompare => demo(
                Kind::Compare,
                4,
                &[("A", 15), ("B", 2)],
                &["GREATER", "EQUAL", "LESS"],
                |n| n.signed = true,
            ),
            Self::Negate => demo(Kind::Negate, 8, &[("IN", 5)], &["OUT"], |_| {}),
            Self::CountOnes => demo(Kind::BitCount, 8, &[("DATA", 0xB5)], &["ONES"], |_| {}),
            Self::SignExtend => demo(Kind::BitExtend, 4, &[("DATA", 9)], &["OUT"], |n| {
                n.output_bits = 8
            }),
            Self::LogicalShift => shift_demo(ShiftMode::Logical),
            Self::ArithmeticShift => shift_demo(ShiftMode::Arithmetic),
            Self::RotateBits => shift_demo(ShiftMode::Rotate),
            Self::BitSelector => demo(
                Kind::BitSelect,
                1,
                &[("DATA", 0xA6), ("INDEX", 1)],
                &["BIT"],
                |n| n.selector_bits = 3,
            ),
            Self::Decoder => demo(
                Kind::Decoder,
                1,
                &[("INDEX", 2)],
                &["Y0", "Y1", "Y2", "Y3"],
                |n| n.selector_bits = 2,
            ),
            Self::TriState => demo(
                Kind::Driver,
                4,
                &[("DATA", 10), ("EN", 1)],
                &["BUS"],
                |_| {},
            ),
            Self::FlipFlop => demo(
                Kind::Dff,
                1,
                &[("DATA", 1), ("CLK", 0)],
                &["Q", "NOT Q"],
                |_| {},
            ),
            Self::SetClear => demo(
                Kind::DffAsync,
                1,
                &[("SET", 0), ("DATA", 1), ("CLK", 0), ("CLEAR", 1)],
                &["Q", "NOT Q"],
                |_| {},
            ),
            Self::PresetCounter => demo(
                Kind::CounterPreset,
                4,
                &[
                    ("EN", 1),
                    ("CLK", 0),
                    ("DOWN", 0),
                    ("DATA", 5),
                    ("LOAD", 1),
                    ("CLEAR", 0),
                ],
                &["COUNT", "WRAP"],
                |n| n.count_max = 9,
            ),
        }
    }
}

fn part(kind: Kind, label: &str, x: i32, y: i32, width: u8, initial: u64) -> Node {
    let mut node = Node::new(kind, Point(x, y), label);
    node.bits = width;
    node.initial = initial;
    node
}

/// Put a no-connect marker on each pin that no wire and no other pin touches.
/// The supply pins of a chip package are drawn for reference and stay bare.
fn mark_unused_pins(circuit: &mut Circuit) {
    let mut attached = std::collections::HashMap::<Point, usize>::new();
    for node in &circuit.nodes {
        for (_, at) in node.positioned_pins() {
            *attached.entry(at).or_default() += 1;
        }
    }
    for wire in &circuit.wires {
        for end in [wire.0, wire.1] {
            *attached.entry(end).or_default() += 2;
        }
    }
    let unused: Vec<_> = circuit
        .nodes
        .iter()
        .filter(|node| !matches!(node.kind, Kind::NoConnect | Kind::Tunnel))
        .flat_map(|node| {
            let package = node.module.as_ref().is_some_and(|module| module.built_in);
            node.positioned_pins()
                .filter(move |(pin, _)| !(package && matches!(pin.name, "VCC" | "GND")))
                .map(|(pin, at)| (at, pin.bits.unwrap_or(1)))
                .collect::<Vec<_>>()
        })
        .filter(|(at, _)| attached[at] == 1)
        .collect();
    for (at, bits) in unused {
        let mut marker = Node::new(Kind::NoConnect, at, "");
        marker.bits = bits;
        circuit.nodes.push(marker);
    }
}

fn connect(circuit: &mut Circuit, path: &[(i32, i32)]) {
    let points: Vec<_> = path.iter().map(|&(x, y)| Point(x, y)).collect();
    circuit.wire_path(&points);
}

fn bus_adder() -> Circuit {
    let mut circuit = Circuit {
        nodes: vec![
            part(Kind::Input, "A", 0, -60, 4, 9),
            part(Kind::Input, "B", 0, 20, 4, 7),
            part(Kind::Input, "CIN", 0, 100, 1, 0),
            part(Kind::Add, "ADD", 160, 0, 4, 0),
            part(Kind::Output, "SUM", 380, 0, 4, 0),
            part(Kind::Output, "CARRY", 380, 80, 1, 0),
        ],
        ..Circuit::default()
    };
    connect(&mut circuit, &[(0, -60), (80, -60), (80, 0), (160, 0)]);
    connect(&mut circuit, &[(0, 20), (160, 20)]);
    connect(&mut circuit, &[(0, 100), (120, 100), (120, 40), (160, 40)]);
    connect(&mut circuit, &[(220, 0), (380, 0)]);
    connect(&mut circuit, &[(220, 20), (300, 20), (300, 80), (380, 80)]);
    circuit
}

fn router() -> Circuit {
    // Each terminal is level with a channel pin where the pitch allows. The
    // two select inputs share a row below the channels.
    let mut circuit = Circuit {
        nodes: vec![
            part(Kind::Input, "A", 0, 0, 4, 3),
            part(Kind::Input, "B", 0, 80, 4, 12),
            part(Kind::Input, "PICK", 0, 160, 1, 1),
            part(Kind::Mux, "", 160, 0, 4, 0),
            part(Kind::Input, "SEND", 340, 160, 1, 0),
            part(Kind::Demux, "", 340, 0, 4, 0),
            part(Kind::Output, "LEFT", 500, 0, 4, 0),
            part(Kind::Output, "RIGHT", 500, 80, 4, 0),
        ],
        ..Circuit::default()
    };
    connect(&mut circuit, &[(0, 0), (160, 0)]);
    connect(&mut circuit, &[(0, 80), (100, 80), (100, 40), (160, 40)]);
    connect(&mut circuit, &[(0, 160), (180, 160), (180, 60)]);
    connect(&mut circuit, &[(200, 20), (340, 20)]);
    connect(&mut circuit, &[(340, 160), (360, 160), (360, 60)]);
    connect(&mut circuit, &[(380, 0), (500, 0)]);
    connect(&mut circuit, &[(380, 40), (440, 40), (440, 80), (500, 80)]);
    circuit
}

fn register() -> Circuit {
    let mut circuit = Circuit {
        nodes: vec![
            part(Kind::Input, "DATA", 0, -60, 4, 5),
            part(Kind::Clock, "CLK", 0, 20, 1, 0),
            part(Kind::Input, "EN", 0, 100, 1, 1),
            part(Kind::Register, "", 180, 0, 4, 0),
            part(Kind::Output, "Q", 360, 20, 4, 0),
        ],
        ..Circuit::default()
    };
    connect(&mut circuit, &[(0, -60), (100, -60), (100, 0), (180, 0)]);
    connect(&mut circuit, &[(0, 20), (180, 20)]);
    connect(&mut circuit, &[(0, 100), (100, 100), (100, 40), (180, 40)]);
    connect(&mut circuit, &[(240, 20), (360, 20)]);
    circuit
}

fn counter(automatic: bool) -> Circuit {
    let mut circuit = Circuit {
        nodes: vec![
            part(Kind::Constant, "+1", -20, 20, 4, 1),
            // Ground points down, beside the carry input it holds low.
            Node {
                rotation: 1,
                ..part(Kind::Ground, "GND", 80, 60, 1, 0)
            },
            part(Kind::Add, "", 100, 0, 4, 0),
            part(Kind::Register, "", 220, 0, 4, 0),
            part(Kind::Clock, "CLK", -20, 120, 1, 0),
            part(Kind::Constant, "EN", -20, 180, 1, 1),
            part(Kind::Output, "Q", 420, 20, 4, 0),
        ],
        ..Circuit::default()
    };
    circuit.nodes[4].realtime = automatic;
    connect(&mut circuit, &[(-20, 20), (100, 20)]);
    connect(&mut circuit, &[(100, 40), (80, 40), (80, 60)]);
    connect(&mut circuit, &[(160, 0), (220, 0)]);
    connect(
        &mut circuit,
        &[(-20, 120), (180, 120), (180, 20), (220, 20)],
    );
    connect(
        &mut circuit,
        &[(-20, 180), (200, 180), (200, 40), (220, 40)],
    );
    connect(&mut circuit, &[(280, 20), (420, 20)]);
    connect(
        &mut circuit,
        &[(320, 20), (320, -80), (60, -80), (60, 0), (100, 0)],
    );
    circuit
}

fn bus_swap() -> Circuit {
    let mut circuit = Circuit::default();
    let mut split = Node::new(Kind::Splitter, Point(120, 0), "SPLIT");
    split.splitter = Some(Box::new(Splitter::new("8".into(), "4,4".into(), 4)));
    let mut join = Node::new(Kind::Splitter, Point(280, 0), "JOIN");
    join.splitter = Some(Box::new(Splitter::new("4-7,0-3".into(), "8".into(), 4)));
    circuit.nodes = vec![
        part(Kind::Input, "DATA", 0, 0, 8, 0xA3),
        split,
        join,
        part(Kind::Output, "OUT", 420, 0, 8, 0),
    ];
    connect(&mut circuit, &[(0, 0), (120, 0)]);
    connect(&mut circuit, &[(140, 0), (280, 0)]);
    connect(&mut circuit, &[(140, 80), (280, 80)]);
    connect(&mut circuit, &[(300, 0), (420, 0)]);
    circuit
}

fn tunnel_display() -> Circuit {
    let mut circuit = Circuit::default();
    let mut display = Node::new(Kind::HexDisplay, Point(300, -100), "");
    display.display.size = 2;
    circuit.nodes = vec![
        part(Kind::Input, "HEX", 0, 40, 4, 10),
        Node::new(Kind::Tunnel, Point(100, 40), "DIGIT"),
        // The wire comes down from the display, so this tunnel hangs below it
        // and keeps its label clear of the DOT wire.
        Node {
            rotation: 3,
            ..Node::new(Kind::Tunnel, Point(340, 100), "DIGIT")
        },
        part(Kind::Input, "DOT", 180, 180, 1, 1),
        display,
    ];
    connect(&mut circuit, &[(0, 40), (100, 40)]);
    connect(&mut circuit, &[(340, 100), (340, 40)]);
    connect(&mut circuit, &[(180, 180), (400, 180), (400, 80), (360, 80), (360, 40)]);
    circuit
}

fn clocked_rom() -> Circuit {
    let mut circuit = Circuit::default();
    let mut rom = part(Kind::Rom, "", 280, 0, 4, 0);
    rom.rom = Some(Arc::new(RomImage::from_text("C,A,F,E").unwrap()));
    // The display stands above the row of the ROM output, so both of its
    // pins, on the bottom edge, are reached from below.
    let mut display = part(Kind::HexDisplay, "", 500, -180, 1, 0);
    display.display.size = 2;
    // Ground points down, next to the pin it holds low.
    let mut ground = part(Kind::Ground, "", 560, 20, 1, 0);
    ground.rotation = 1;
    circuit.nodes = vec![
        part(Kind::Input, "COUNT", 0, -40, 1, 1),
        part(Kind::Clock, "CLK", 0, 20, 1, 0),
        part(Kind::Input, "CLEAR", 0, 80, 1, 0),
        part(Kind::Counter, "", 140, 0, 2, 0),
        part(Kind::Input, "READ", 0, 140, 1, 1),
        rom,
        ground,
        display,
    ];
    connect(&mut circuit, &[(0, -40), (80, -40), (80, 0), (140, 0)]);
    connect(&mut circuit, &[(0, 20), (140, 20)]);
    connect(&mut circuit, &[(0, 80), (80, 80), (80, 40), (140, 40)]);
    connect(&mut circuit, &[(200, 0), (280, 0)]);
    connect(&mut circuit, &[(0, 140), (240, 140), (240, 40), (280, 40)]);
    connect(&mut circuit, &[(340, 20), (540, 20), (540, -40)]);
    connect(&mut circuit, &[(560, -40), (560, 20)]);
    circuit
}

fn mos6502_system() -> Circuit {
    // Facing tunnels need room for both labels between the parts.
    let mut clock = part(Kind::Clock, "CLK", -40, 40, 1, 0);
    clock.realtime = true;
    clock.frequency = 1_000_000;
    let mut split = part(Kind::Splitter, "", 760, 40, 1, 0);
    split.splitter = Some(Box::new(Splitter::new("16".into(), "15,1".into(), 1)));
    let mut rom = part(Kind::Rom, "Firmware ROM", 760, 180, 8, 0);
    rom.address_bits = 15;
    // LDX #$FF; TXS; loop: JSR $8009; JMP loop; INC $0200; LDA $0200; RTS.
    rom.rom = Some(Arc::new(
        RomImage::from_text("a2,ff,9a,20,09,80,4c,03,80,ee,00,02,ad,00,02,60,32748*0,00,80")
            .unwrap(),
    ));
    let mut ram = part(Kind::Sram, "32 KiB RAM", 760, 340, 8, 0);
    ram.address_bits = 15;

    let mut circuit = Circuit::default();
    let parts: &[(Node, &[&str])] = &[
        (clock, &["PHI2"]),
        (part(Kind::ResetButton, "RESET", -40, 120, 1, 0), &["RESET#"]),
        (
            part(Kind::Mos6502, "", 280, 40, 1, 0),
            &[
                "PHI2", "RESET#", "", "", "", "", "DATA", "ADDR", "R/W", "", "DATA",
            ],
        ),
        (split, &["ADDR", "A0–14", "A15"]),
        (rom, &["A0–14", "ROM READ", "DATA"]),
        (ram, &["A0–14", "DATA", "A15", "WRITE", "WE#", "DATA"]),
        (
            part(Kind::Not, "Write cycle", 280, 230, 1, 0),
            &["R/W", "WRITE"],
        ),
        (
            part(Kind::Nand, "Write strobe", 280, 310, 1, 0),
            &["PHI2", "WRITE", "WE#"],
        ),
        (
            part(Kind::And, "", 280, 410, 1, 0),
            &["A15", "R/W", "ROM READ"],
        ),
    ];
    for (node, nets) in parts {
        circuit.nodes.push(node.clone());
        for (pin, &net) in node
            .pins()
            .iter()
            .zip(*nets)
            .filter(|(_, net)| !net.is_empty())
        {
            let point = node.transform(pin.offset);
            let (end, rotation) = if pin.output {
                (Point(point.0 + 60, point.1), 0)
            } else {
                (Point(point.0 - 60, point.1), 2)
            };
            let mut tunnel = Node::new(Kind::Tunnel, end, net);
            tunnel.rotation = rotation;
            circuit.nodes.push(tunnel);
            circuit.wire_path(&[point, end]);
        }
    }

    circuit
}

fn logic_demo(kind: Kind) -> Circuit {
    demo(kind, 1, &[("A", 1), ("B", 0)], &["OUT"], |_| {})
}

fn shift_demo(mode: ShiftMode) -> Circuit {
    demo(
        Kind::Shift,
        8,
        &[("DATA", 0x91), ("AMOUNT", 2)],
        &["OUT"],
        |node| {
            node.shift_mode = mode;
            node.shift_right = mode != ShiftMode::Logical;
        },
    )
}

fn demo(
    kind: Kind,
    bits: u8,
    inputs: &[(&str, u64)],
    outputs: &[&str],
    configure: impl FnOnce(&mut Node),
) -> Circuit {
    let mut circuit = Circuit::default();
    let mut component = part(kind, "", 220, 0, bits, 0);
    configure(&mut component);
    let pins = component.pins();
    circuit.nodes.push(component.clone());
    let is_selector = |pin: &crate::circuit::Pin| {
        matches!(kind, Kind::BitSelect | Kind::Decoder | Kind::Driver) && pin.name == "Select"
    };
    // Terminals stand three grid steps apart, each level with its pin when
    // the one above leaves room. A terminal that cannot be level steps at
    // least two grid steps, so its wire has no one-step jog.
    let rows = |output: bool| -> Vec<i32> {
        let mut next = i32::MIN;
        pins.iter()
            .filter(|pin| pin.output == output && !is_selector(pin))
            .map(|pin| {
                let y = component.transform(pin.offset).1;
                let mut row = y.max(next);
                if row - y == GRID {
                    row += GRID;
                }
                next = row + 3 * GRID;
                row
            })
            .collect()
    };
    let (input_rows, output_rows) = (rows(false), rows(true));
    let mut input_row = input_rows.iter();
    for (i, (pin, &(label, value))) in pins
        .iter()
        .filter(|pin| !pin.output)
        .zip(inputs)
        .enumerate()
    {
        let Point(x, y) = component.transform(pin.offset);
        // A selector is drawn above or below the body. Approach it from
        // outside the body so the wire remains visible at either position.
        let selector = is_selector(pin);
        let row = if selector {
            if y < 0 { -100 } else { 220 }
        } else {
            *input_row.next().unwrap()
        };
        let bend = if selector {
            x
        } else if row <= y {
            140 - i as i32 * 20
        } else {
            60 + i as i32 * 20
        };
        let start_x = if selector { x } else { 0 };
        let source = if label == "CLK" {
            Kind::Clock
        } else {
            Kind::Input
        };
        circuit.nodes.push(part(
            source,
            label,
            start_x,
            row,
            pin.bits.unwrap_or(1),
            value,
        ));
        connect(
            &mut circuit,
            &[(start_x, row), (bend, row), (bend, y), (x, y)],
        );
    }
    for (i, (pin, &label)) in pins
        .iter()
        .filter(|pin| pin.output)
        .zip(outputs)
        .enumerate()
    {
        let Point(x, y) = component.transform(pin.offset);
        let row = output_rows[i];
        let bend = if row <= y {
            340 + i as i32 * 20
        } else {
            400 - i as i32 * 20
        };
        circuit.nodes.push(part(
            Kind::Output,
            label,
            460,
            row,
            pin.bits.unwrap_or(1),
            0,
        ));
        connect(&mut circuit, &[(x, y), (bend, y), (bend, row), (460, row)]);
    }
    circuit
}

fn serial_latch_demo() -> Circuit {
    let definition =
        chips::definition(chips::find("74HC595.dig").expect("74HC595 in chip catalog"));
    let mut device = subcircuit::component(definition.clone(), Point(200, 0));
    device.rotation = 0;
    let pins = device.pins();
    let pin = |number| {
        let index = definition
            .ports
            .iter()
            .position(|port| port.number == number)
            .unwrap();
        device.transform(pins[index].offset)
    };
    let mut circuit = Circuit::default();
    for (number, name, kind, initial) in [
        (14, "SER", Kind::Input, 1),
        (11, "SRCLK", Kind::Clock, 0),
        (12, "RCLK", Kind::Clock, 0),
        (10, "SRCLR#", Kind::Input, 1),
        (13, "OE#", Kind::Input, 0),
        (15, "QA", Kind::Output, 0),
        (7, "QH", Kind::Output, 0),
        (9, "QH′", Kind::Output, 0),
    ] {
        let point = pin(number);
        let left = point.0 == device.pos.0;
        let mut port = part(kind, name, if left { 40 } else { 480 }, point.1, 1, initial);
        if left == (kind == Kind::Output) {
            port.rotation = 2;
        }
        circuit.wire_path(&[point, port.pos]);
        circuit.nodes.push(port);
    }
    circuit.nodes.push(device);
    circuit
}

fn inverter_chip() -> Circuit {
    let definition = chips::definition(chips::find("7404.dig").expect("7404 in chip catalog"));
    let device = subcircuit::component(definition, Point(220, 0));
    let ports = &device.module.as_ref().unwrap().ports;
    let pins = device.pins();
    let pin = |number| {
        let index = ports.iter().position(|port| port.number == number).unwrap();
        device.transform(pins[index].offset)
    };
    let input = pin(1);
    let output = pin(2);
    // Both pins face down in the default chip orientation.
    let row = input.1.max(output.1) + 80;
    let mut circuit = Circuit {
        nodes: vec![
            part(Kind::Input, "IN", 0, row, 1, 0),
            part(Kind::Output, "OUT", 460, row, 1, 0),
            device,
        ],
        ..Circuit::default()
    };
    connect(
        &mut circuit,
        &[(0, row), (input.0, row), (input.0, input.1)],
    );
    connect(
        &mut circuit,
        &[(output.0, output.1), (output.0, row), (460, row)],
    );
    circuit
}

fn switch_lights() -> Circuit {
    let mut circuit = Circuit::default();
    let bits = 10;
    circuit.nodes = vec![
        part(Kind::DipSwitch, "SWITCHES", 0, 0, bits, 0x259),
        part(Kind::LedArray, "LIGHTS", 200, 0, bits, 0),
    ];
    for (row, (label, format)) in [
        ("DEC", NumberFormat::Decimal),
        ("BIN", NumberFormat::Binary),
        ("HEX", NumberFormat::Hexadecimal),
        ("OCT", NumberFormat::Octal),
    ]
    .into_iter()
    .enumerate()
    {
        let y = (row as i32 + 1) * 60;
        let mut output = part(Kind::Output, label, 200, y, bits, 0);
        output.set_number_format(format);
        circuit.nodes.push(output);
        connect(&mut circuit, &[(100, y - 60), (100, y), (200, y)]);
    }
    connect(&mut circuit, &[(0, 0), (100, 0), (200, 0)]);
    circuit
}

fn pwm_tone() -> Circuit {
    let mut circuit = Circuit::default();
    let mut clock = part(Kind::Clock, "PWM", 0, 0, 1, 0);
    clock.realtime = true;
    clock.frequency = 440;
    clock.duty = 35;
    let mut speaker = part(Kind::Speaker, "SPEAKER", 200, 0, 1, 0);
    speaker.volume = 25;
    speaker.speaker_buffer_ms = 80;
    circuit.nodes = vec![clock, speaker];
    connect(&mut circuit, &[(0, 0), (200, 0)]);
    circuit
}

fn pulled_bus() -> Circuit {
    let mut circuit = Circuit {
        nodes: vec![
            part(Kind::Input, "DATA", 0, 0, 4, 5),
            part(Kind::Input, "EN", 0, -80, 1, 0),
            part(Kind::Driver, "", 160, 0, 4, 0),
            part(Kind::PullUp, "", 260, 0, 4, 0),
            part(Kind::Buffer, "", 320, 0, 4, 0),
            part(Kind::Output, "OUT", 480, 0, 4, 0),
        ],
        ..Circuit::default()
    };
    connect(&mut circuit, &[(0, 0), (140, 0)]);
    connect(&mut circuit, &[(0, -80), (160, -80), (160, -20)]);
    connect(&mut circuit, &[(180, 0), (260, 0), (320, 0)]);
    connect(&mut circuit, &[(360, 0), (480, 0)]);
    circuit
}
