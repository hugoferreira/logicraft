//! Component bounds in local coordinates and the screen rectangles derived
//! from them.
use super::View;
use super::analog::{AmplifierSymbol, Span, line_body, switch_contacts};
use crate::analog::Part as AnalogPart;
use crate::circuit::{ButtonMode, GRID, Kind, Node, NumberFormat, Point};
use crate::keypad::{KEYS, key_cell};
use eframe::egui::{Pos2, Rect, Vec2, vec2};

pub(super) fn port_display_capacity(node: &Node) -> Option<u8> {
    // Standard sizes keep neighboring ports aligned while leaving room for wide buses.
    matches!(node.kind, Kind::Input | Kind::Output)
        .then(|| node.bits.clamp(8, 64).next_power_of_two())
}

pub(crate) fn local_bounds(node: &Node) -> (Point, Point) {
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
    if let Kind::Analog(part) = node.kind {
        return analog_body_bounds(node, part);
    }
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
        let bottom = if node.terminal.keyboard_mode == crate::terminal::KeyboardMode::Matrix {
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

fn analog_body_bounds(node: &Node, part: AnalogPart) -> (Point, Point) {
    if part == AnalogPart::CrtDisplay {
        return (Point(28, 0), Point(340, 220));
    }
    if part.terminals() == 1 {
        return (Point(-17, 0), Point(17, 30));
    }
    let pins = node
        .pins()
        .iter()
        .map(|pin| vec2(pin.offset.0 as f32, pin.offset.1 as f32))
        .collect::<Vec<_>>();
    if matches!(
        part,
        AnalogPart::TransmissionLine | AnalogPart::Cable | AnalogPart::DistributedCable
    )
        && let [a, b, c, d] = pins.as_slice()
        && let Some(bounds) = line_body(&[a.to_pos2(), b.to_pos2(), c.to_pos2(), d.to_pos2()])
    {
        return (
            Point(bounds.min.x.floor() as i32, bounds.min.y.floor() as i32),
            Point(bounds.max.x.ceil() as i32, bounds.max.y.ceil() as i32),
        );
    }
    let [a, b] = [pins[0], pins[1]];
    let midpoint = (a + b) * 0.5;
    if matches!(
        part,
        AnalogPart::OpAmp | AnalogPart::ConfigurableOpAmp | AnalogPart::Comparator
    ) {
        let symbol = AmplifierSymbol::new([a.to_pos2(), b.to_pos2(), pins[2].to_pos2()], 1.0);
        let bounds = Rect::from_points(&symbol.triangle).expand(2.0);
        return (
            Point(bounds.min.x.floor() as i32, bounds.min.y.floor() as i32),
            Point(bounds.max.x.ceil() as i32, bounds.max.y.ceil() as i32),
        );
    }
    let (min, max) = if part.terminals() == 2 || part == AnalogPart::Potentiometer {
        let span = Span::between(a.to_pos2(), b.to_pos2());
        let scale = (span.length / 80.0).min(1.0);
        let height = if matches!(part, AnalogPart::Led | AnalogPart::Photoresistor) {
            21.0
        } else {
            16.0
        };
        let half = (span.along.abs() * 18.0 + span.across.abs() * height) * scale;
        let half = half.max(vec2(8.0, 8.0));
        (midpoint - half, midpoint + half)
    } else if matches!(
        part,
        AnalogPart::Spdt | AnalogPart::AnalogSwitchSpdt | AnalogPart::MakeBeforeBreak
    ) {
        let last = if part == AnalogPart::AnalogSwitchSpdt {
            3
        } else {
            pins.len()
        };
        let (pivot, contact) = switch_contacts(a.to_pos2(), b.to_pos2(), pins[last - 1].to_pos2());
        let (min, max) = pins[1..last]
            .iter()
            .map(|&pin| contact(pin.to_pos2()))
            .fold((pivot, pivot), |(min, max), point| {
                (min.min(point), max.max(point))
            });
        let margin = vec2(4.0, 4.0);
        (min.to_vec2() - margin, max.to_vec2() + margin)
    } else if part.is_chip() {
        pins.iter()
            .fold((a, a), |(min, max), pin| (min.min(*pin), max.max(*pin)))
    } else {
        let center = if part.has_transistor_layout() {
            a + ((b + pins[2]) * 0.5 - a) * 0.52
        } else {
            pins.iter().fold(Vec2::ZERO, |sum, pin| sum + *pin) / pins.len() as f32
        };
        let half = Vec2::splat(20.0);
        (center - half, center + half)
    };
    (
        Point(min.x.floor() as i32, min.y.floor() as i32),
        Point(max.x.ceil() as i32, max.y.ceil() as i32),
    )
}

pub(crate) fn node_rect(view: &View, node: &Node) -> Rect {
    let (first, second) = local_bounds(node);
    view.component_rect(node, first, second)
}

pub(crate) fn button_face(view: &View, node: &Node) -> Rect {
    view.component_rect(node, Point(-46, -11), Point(-14, 11))
}

pub(super) fn keypad_key(view: &View, node: &Node, digit: usize) -> Rect {
    let (row, column) = key_cell(digit);
    let x = 26 + column as i32 * 28;
    let y = -42 + row as i32 * 28;
    let radius = 12;
    view.component_rect(
        node,
        Point(x - radius, y - radius),
        Point(x + radius, y + radius),
    )
}

pub(crate) fn keypad_digit_at(view: &View, node: &Node, pointer: Pos2) -> Option<u8> {
    (0..KEYS.len())
        .find(|&digit| keypad_key(view, node, digit).contains(pointer))
        .map(|digit| digit as u8)
}

pub(super) fn terminal_rect(view: &View, node: &Node) -> Rect {
    let Point(right, bottom) = node.terminal_box_size();
    view.component_rect(node, Point(38, -5), Point(right - 7, bottom - 7))
}

pub(super) fn matrix_screen_size(node: &Node) -> Point {
    let (width, height) = node.matrix.screen_size();
    Point(width, height)
}

pub(super) fn bank_cell_x(node: &Node, bit: u8) -> i32 {
    if node.kind == Kind::DipSwitch {
        -GRID * (i32::from(bit) + 1)
    } else {
        GRID * i32::from(node.bits - bit)
    }
}

pub(crate) fn dip_bit_at(view: &View, node: &Node, pointer: Pos2) -> Option<u8> {
    (0..node.bits).find(|&bit| {
        let x = bank_cell_x(node, bit);
        view.component_rect(node, Point(x - 10, -18), Point(x + 10, 18))
            .contains(pointer)
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn analog_minimap_uses_symbol_body_while_scene_fit_includes_its_wires() {
        let example = crate::analog::examples::Example::GROUPS
            .iter()
            .flat_map(|(_, group)| *group)
            .find(|example| example.id == "powerfactor1")
            .unwrap();
        let circuit = example.circuit().unwrap();
        let scene = crate::scene::Scene::new(&circuit);
        assert_eq!(scene.parts.len(), 4);
        assert!(scene.wires.len() > 2);
        assert!(scene.bounds.width() > 300.0);
        for (index, part) in scene.parts.iter().enumerate() {
            assert!(part.body.width() <= 40.0);
            assert!(part.body.height() <= 40.0);
            assert!(part.extent.contains_rect(part.body));
            assert!(
                scene
                    .pins(index)
                    .iter()
                    .all(|&(_, point)| part.extent.contains(crate::scene::world_pos(point)))
            );
        }
    }
}
