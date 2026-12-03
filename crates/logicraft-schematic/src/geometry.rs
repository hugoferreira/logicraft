//! Digital component extents, independent of screen coordinates.

use logicraft_circuit::circuit::{ButtonMode, GRID, Kind, Node, NumberFormat, Point};
use logicraft_circuit::terminal::KeyboardMode;

pub fn port_display_capacity(node: &Node) -> Option<u8> {
    // Standard sizes keep neighboring ports aligned while leaving room for wide buses.
    matches!(node.kind, Kind::Input | Kind::Output)
        .then(|| node.bits.clamp(8, 64).next_power_of_two())
}

/// The bounds of a digital component in its own coordinate system.
/// For P pins and L label characters, takes O(P + L) time and O(P) space.
pub fn digital_local_bounds(node: &Node) -> (Point, Point) {
    let (min, max) = default_local_bounds(node);
    if let Some((left, right)) = node.pin_layout_columns() {
        let last_row = node
            .pins()
            .iter()
            .map(|pin| pin.offset.1)
            .max()
            .unwrap_or(0);
        let pin_margin = if node.kind.register_view() { 32 } else { 14 };
        return (
            Point(left + 8, min.1.min(-12)),
            Point(right - 8, max.1.max(last_row + pin_margin)),
        );
    }
    (min, max)
}

fn default_local_bounds(node: &Node) -> (Point, Point) {
    if let Some(package) = node.package() {
        return package.body();
    }
    if node.kind == Kind::Clock {
        return (Point(-36, -14), Point(-6, 14));
    }
    if node.kind.button() {
        return (
            Point(-52, -17),
            Point(
                -8,
                if node.button.mode == ButtonMode::Clocked {
                    32
                } else {
                    17
                },
            ),
        );
    }
    let span = if node.kind.fan_in() {
        (3 + i32::from(node.wide)) * GRID
    } else if node.kind == Kind::Not {
        (2 + i32::from(node.wide)) * GRID
    } else {
        3 * GRID
    };
    if node.kind.display() {
        return node.display.body();
    }
    if node.kind == Kind::BusTransceiver {
        return (
            Point(4, -8),
            Point(
                16,
                (i32::from(node.bits) - 1) * i32::from(node.bus_spacing) * GRID + GRID,
            ),
        );
    }
    if node.kind == Kind::PowerCheck {
        return (Point(8, -9), Point(47, 29));
    }
    if node.kind == Kind::Tunnel {
        let depth = if node.rotation.is_multiple_of(2) {
            node.label.chars().count().clamp(6, 18) as i32 * 7 + 22
        } else {
            37
        };
        return (Point(0, -10), Point(depth, 10));
    }
    if node.kind == Kind::DipSwitch {
        return (Point(-12 - GRID * i32::from(node.bits), -22), Point(-8, 22));
    }
    if node.kind == Kind::LedArray {
        return (Point(8, -18), Point(12 + GRID * i32::from(node.bits), 18));
    }
    if node.kind == Kind::MatrixDisplay {
        let Point(width, height) = matrix_screen_size(node);
        return (Point(8, -12), Point(60 + width, (height + 4).max(72)));
    }
    if matches!(node.kind, Kind::Terminal | Kind::ParallelTerminal) {
        return (Point(8, -12), node.terminal_box_size());
    }
    if node.kind == Kind::DigitKeypad {
        return (Point(8, -64), Point(132, 64));
    }
    if node.kind == Kind::Keyboard {
        let bottom = if node.terminal.keyboard_mode == KeyboardMode::Matrix {
            54
        } else {
            44
        };
        return (Point(8, -16), Point(132, bottom));
    }
    if node.kind.pull() {
        return if node.kind == Kind::PullUp {
            (Point(-10, -52), Point(10, -8))
        } else {
            (Point(-10, 8), Point(10, 52))
        };
    }
    if node.kind == Kind::Buffer {
        return (Point(6, -16), Point(31, 16));
    }
    if node.kind == Kind::DelayedBuffer {
        return (Point(8, -12), Point(52, 32));
    }
    if node.kind == Kind::RegisterBank {
        return (Point(8, -12), Point(72, 112));
    }
    if node.kind == Kind::ShiftRegister {
        return (Point(8, -12), Point(52, 72));
    }
    if node.kind == Kind::Speaker {
        return (Point(8, -21), Point(69, 21));
    }
    match node.kind {
        Kind::RgbLed => return (Point(8, -25), Point(43, 25)),
        Kind::LightBulb => return (Point(8, 4), Point(42, 36)),
        Kind::PolarityLed => return (Point(8, 11), Point(43, 69)),
        Kind::DigitalDivide => return (Point(8, -12), Point(52, 32)),
        Kind::PinPriorityEncoder => {
            return (
                Point(8, -12),
                Point(72, (node.channel_count() - 1) * GRID + 12),
            );
        }
        Kind::StartupReset => return (Point(-42, -13), Point(-7, 13)),
        Kind::NoConnect => return (Point(-9, -9), Point(9, 9)),
        Kind::DiodeForward => return (Point(-9, 3), Point(9, 17)),
        Kind::DiodeBackward => return (Point(-9, -17), Point(9, -3)),
        Kind::Fuse => return (Point(3, -6), Point(17, 6)),
        Kind::PropagationDelay => return (Point(7, -13), Point(33, 13)),
        kind if kind.imported_ram()
            || matches!(
                kind,
                Kind::Prng | Kind::JkAsync | Kind::SrFlipFlop | Kind::RomDual | Kind::LookupTable
            ) =>
        {
            let bottom = node
                .schematic_pins()
                .iter()
                .map(|pin| pin.offset.1)
                .max()
                .unwrap_or(0);
            return (Point(8, -12), Point(52, bottom + 12));
        }
        _ => {}
    }
    if node.kind == Kind::Led {
        return (Point(7, -14), Point(41, 14));
    }
    if matches!(node.kind, Kind::Power | Kind::Ground) {
        return (Point(-25, -9), Point(-4, 9));
    }
    if node.kind == Kind::Subcircuit {
        // Computing the bounds takes O(P) time and space for P schematic pins.
        let pins = node.schematic_pins();
        let min_pin_span = 55;
        let x = pins
            .iter()
            .map(|pin| pin.offset.0)
            .max()
            .unwrap_or(70)
            .max(min_pin_span);
        let y = pins.iter().map(|pin| pin.offset.1).max().unwrap_or(24);
        // A block with outputs only still needs a body to the left of the pins.
        let left = pins
            .iter()
            .map(|pin| pin.offset.0)
            .min()
            .unwrap_or(0)
            .min(x - min_pin_span);
        let top = pins.iter().map(|pin| pin.offset.1).min().unwrap_or(0);
        return (
            Point(left + 5, top - 11),
            Point(x - 5, (y + 11).max(top + 34)),
        );
    }
    let port_capacity = port_display_capacity(node);
    let layout_bits = port_capacity.unwrap_or(node.bits);
    let bus_space = match layout_bits {
        2..=12 => 26,
        13.. => 42,
        _ => 0,
    };
    let layout_format = if port_capacity.is_some() {
        NumberFormat::Binary
    } else {
        node.number_format
    };
    // Reserve the widest value so changing the number format cannot resize a port.
    let badge_width = layout_format.max_digits(layout_bits) as i32 * 7;
    let bus_space = bus_space.max((badge_width + 48 - 63).max(0));
    let half_height = if !node.rotation.is_multiple_of(2) && layout_bits > 1 {
        25
    } else {
        17
    };
    let half_height = if !node.rotation.is_multiple_of(2) {
        half_height.max((badge_width + 16) / 2)
    } else {
        half_height
    };
    if node.kind.source() {
        (
            Point(
                if node.rotation.is_multiple_of(2) {
                    -72 - bus_space
                } else {
                    -72
                },
                -half_height,
            ),
            Point(-9, half_height),
        )
    } else if node.kind.sink() {
        (
            Point(9, -half_height),
            Point(
                if node.rotation.is_multiple_of(2) {
                    89 + bus_space
                } else {
                    89
                },
                half_height,
            ),
        )
    } else if node.kind == Kind::Not {
        (Point(5, -18), Point(span - 16, 18))
    } else if node.kind.fan_in() {
        let high = (i32::from(node.inputs) - 1 + i32::from(node.inputs.is_multiple_of(2))) * GRID;
        (Point(8, -10), Point(span - 8, high + 10))
    } else if let Some(splitter) = &node.splitter {
        let rows = splitter
            .ports
            .as_ref()
            .map_or(1, |ports| ports.inputs.len().max(ports.outputs.len()));
        (
            Point(4, -8),
            Point(
                16,
                (rows as i32 - 1) * i32::from(splitter.spacing) * GRID + 8,
            ),
        )
    } else if node.kind == Kind::BitSelect {
        (Point(7, -10), Point(33, 10))
    } else if matches!(node.kind, Kind::Negate | Kind::BitCount | Kind::BitExtend) {
        (Point(8, -12), Point(52, 12))
    } else if node.kind.has_selector() {
        (Point(5, -9), Point(35, node.last_channel_row() + 9))
    } else if node.kind == Kind::Driver {
        (Point(-13, -12), Point(15, 12))
    } else if node.kind == Kind::DffAsync {
        (Point(8, -12), Point(52, 71))
    } else if node.kind == Kind::CounterPreset {
        (Point(8, -12), Point(52, 111))
    } else if matches!(node.kind, Kind::PriorityEncoder | Kind::Divide) {
        (Point(8, -12), Point(92, 52))
    } else if node.kind == Kind::Sram {
        (Point(8, -12), Point(92, 114))
    } else if node.kind == Kind::SdCard {
        (Point(8, -22), Point(92, 56))
    } else if node.kind == Kind::Mos6502 {
        (Point(8, -12), Point(152, 132))
    } else if matches!(
        node.kind,
        Kind::Dff
            | Kind::Register
            | Kind::JkFlipFlop
            | Kind::TFlipFlop
            | Kind::SrLatch
            | Kind::DLatch
            | Kind::Add
            | Kind::Subtract
            | Kind::Multiply
            | Kind::Compare
            | Kind::Shift
            | Kind::Counter
            | Kind::Rom
    ) {
        (Point(8, -12), Point(52, 51))
    } else if node.kind == Kind::Rectangle {
        (
            Point(0, 0),
            Point(node.dimensions.0 * GRID, node.dimensions.1 * GRID),
        )
    } else {
        let width = node.display_label().chars().count().clamp(5, 33) as i32 * 8 + 16;
        (Point(0, -14), Point(width, 14))
    }
}

pub fn matrix_screen_size(node: &Node) -> Point {
    let (width, height) = node.matrix.screen_size();
    Point(width, height)
}
