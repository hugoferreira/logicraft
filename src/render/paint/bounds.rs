//! Component bounds in local coordinates and the screen rectangles derived
//! from them.
use super::View;
use super::analog::{AmplifierSymbol, Span, line_body, switch_contacts};
use crate::analog::Part as AnalogPart;
use crate::circuit::{GRID, Kind, Node, Point};
use crate::keypad::{KEYS, key_cell};
use eframe::egui::{Pos2, Rect, Vec2, vec2};
use logicraft_schematic::geometry::digital_local_bounds;
pub(super) use logicraft_schematic::geometry::{matrix_screen_size, port_display_capacity};

pub(crate) fn local_bounds(node: &Node) -> (Point, Point) {
    match node.kind {
        Kind::Analog(part) => analog_body_bounds(node, part),
        _ => digital_local_bounds(node),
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
