//! Digital component bodies and the overlays drawn on top of them.
use super::analog::analog_node;
use super::bounds::{
    bank_cell_x, button_face, keypad_key, local_bounds, matrix_screen_size, node_rect,
    port_display_capacity, terminal_rect,
};
use super::icons::{Icon, icon};
use super::{
    BG, BLUE, BORDER, DIM, MINT, MINT_BG, MUTED, ORANGE, SURFACE, TEXT, TOP, View, component_color,
    label, mono, one_line, schematic_segment, signal_color,
};
use crate::circuit::{ButtonMode, GRID, Kind, Node, NumberFormat, Pin, Point, Signal};
use crate::displays::BusSide;
use crate::keypad::{KEY_BITS, KEYS};
use crate::package::Package;
use crate::terminal::KeyboardMode;
use eframe::egui::{
    self, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2,
};

fn signal_card(
    painter: &Painter,
    bbox: Rect,
    node: &Node,
    signal: Signal,
    tint: Color32,
    zoom: f32,
) {
    if bbox.width() < 24.0 || bbox.height() < 14.0 {
        return;
    }
    let horizontal = node.rotation.is_multiple_of(2);
    let margin = (6.0 * zoom).clamp(2.0, 12.0);
    let font = FontId::monospace((11.0 * zoom).clamp(7.0, 28.0));
    let full = node.format_signal(signal);
    let available = (bbox.width() - 2.0 * margin).max(1.0);
    let badge_limit = if horizontal {
        (available - 39.0 * zoom).max(available * 0.60)
    } else {
        available
    };
    let reserved_width = port_display_capacity(node).map_or(0.0, |capacity| {
        let format = match node.number_format {
            NumberFormat::Automatic => NumberFormat::Hexadecimal,
            format => format,
        };
        let digit_width = painter.fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
        digit_width * format.max_digits(capacity) as f32
    });
    let value = one_line(painter, &full, font, tint, badge_limit - margin);
    let badge_width = (reserved_width + margin)
        .min(badge_limit)
        .max(value.size().x + margin);
    let badge_center = if horizontal {
        pos2(bbox.right() - margin - badge_width / 2.0, bbox.center().y)
    } else {
        bbox.center() + vec2(0.0, (bbox.height() * 0.17).min(17.0 * zoom))
    };
    let badge =
        Rect::from_center_size(badge_center, vec2(badge_width, value.size().y + 4.0 * zoom));
    painter.rect_filled(badge, 4.0, tint.gamma_multiply(0.19));
    let value_pos = if horizontal {
        Align2::RIGHT_CENTER
            .anchor_size(badge.right_center() - vec2(margin / 2.0, 0.0), value.size())
    } else {
        Align2::CENTER_CENTER.anchor_size(badge_center, value.size())
    };
    painter.galley(value_pos.min, value, tint);

    let name = one_line(
        painter,
        node.display_label(),
        FontId::proportional((11.5 * zoom).clamp(7.0, 28.0)),
        TEXT,
        if horizontal {
            badge.left() - bbox.left() - 2.0 * margin
        } else {
            available
        },
    );
    let (align, pos) = if horizontal {
        (Align2::LEFT_CENTER, bbox.left_center() + vec2(margin, 0.0))
    } else {
        (
            Align2::CENTER_BOTTOM,
            pos2(bbox.center().x, badge.top() - margin),
        )
    };
    let clip = if horizontal {
        Rect::from_min_max(bbox.min, pos2(badge.left() - margin / 2.0, bbox.bottom()))
    } else {
        Rect::from_min_max(bbox.min, pos2(bbox.right(), badge.top() - margin / 2.0))
    };
    painter
        .with_clip_rect(painter.clip_rect().intersect(clip))
        .galley(align.anchor_size(pos, name.size()).min, name, TEXT);
}

/// Lays `text` out on one line at most `width` wide, centred on `center`.
fn centered_line(
    painter: &Painter,
    center: Pos2,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) {
    let galley = one_line(painter, text, font, color, width);
    painter.galley(center - galley.size() / 2.0, galley, color);
}

pub(crate) fn terminal_content(
    painter: &Painter,
    view: &View,
    node: &Node,
    screen: &crate::terminal::Screen,
) {
    let rect = terminal_rect(view, node);
    let cell = rect.size() / vec2(screen.columns as f32, screen.rows as f32);
    let font_size = (cell.x / 0.61).min(cell.y * 0.91);
    if font_size < 3.0 {
        return;
    }
    let painter = painter.with_clip_rect(painter.clip_rect().intersect(rect));
    let font = FontId::monospace(font_size);
    for (row, cells) in screen.cells.chunks_exact(screen.columns).enumerate() {
        let mut start = 0;
        while start < cells.len() {
            let style = cells[start];
            let end = start
                + 1
                + cells[start + 1..]
                    .iter()
                    .take_while(|cell| cell.fg == style.fg && cell.bg == style.bg)
                    .count();
            let base = rect.min + vec2(start as f32 * cell.x, row as f32 * cell.y);
            if style.bg != 0 {
                painter.rect_filled(
                    Rect::from_min_size(base, vec2((end - start) as f32 * cell.x, cell.y)),
                    0.0,
                    terminal_color(style.bg, node.terminal.depth),
                );
            }
            for (col, glyph) in cells[start..end]
                .iter()
                .enumerate()
                .filter(|(_, glyph)| glyph.byte != b' ')
            {
                let ch = match glyph.byte {
                    234 => '┘',
                    235 => '┐',
                    236 => '┌',
                    237 => '└',
                    238 => '┼',
                    241 => '─',
                    244 => '├',
                    245 => '┤',
                    246 => '┴',
                    247 => '┬',
                    248 => '│',
                    byte => char::from(byte),
                };
                let mut utf8 = [0; 4];
                painter.text(
                    base + vec2((col as f32 + 0.5) * cell.x, cell.y / 2.0),
                    Align2::CENTER_CENTER,
                    ch.encode_utf8(&mut utf8),
                    font.clone(),
                    terminal_color(style.fg, node.terminal.depth),
                );
            }
            start = end;
        }
    }
    if screen.cursor {
        let position = rect.min
            + vec2(
                screen.column as f32 * cell.x,
                (screen.row + 1) as f32 * cell.y,
            );
        painter.rect_filled(
            Rect::from_min_size(position - vec2(0.0, 1.0), vec2(cell.x, 1.0)),
            0.0,
            MINT,
        );
    }
}

fn terminal_color(index: u8, depth: u8) -> Color32 {
    const PALETTE: [u32; 16] = [
        0x080c11, 0xdb5b63, 0x66d18f, 0xe8cb6a, 0x69a2fa, 0xc98be2, 0x64d8da, 0xc4d3df, 0x606a79,
        0xff7c85, 0x86f6ae, 0xffe783, 0x90bdff, 0xe8a7ff, 0x9bfcff, 0xf5faff,
    ];
    let rgb = if depth == 1 {
        PALETTE[if index == 0 { 0 } else { 7 }]
    } else if depth == 4 || index < 16 {
        PALETTE[usize::from(index % 16)]
    } else if index < 232 {
        let n = index - 16;
        let channel = |v: u8| if v == 0 { 0 } else { u32::from(v) * 40 + 55 };
        (channel(n / 36) << 16) | (channel(n / 6 % 6) << 8) | channel(n % 6)
    } else {
        u32::from((index - 232) * 10 + 8) * 0x010101
    };
    let [_, r, g, b] = rgb.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

pub(crate) fn matrix_screen(painter: &Painter, view: &View, node: &Node, texture: egui::TextureId) {
    let Point(width, height) = matrix_screen_size(node);
    let mut mesh = egui::Mesh::with_texture(texture);
    for (x, y, u, v) in [
        (52, -4, 0.0, 0.0),
        (52 + width, -4, 1.0, 0.0),
        (52 + width, height - 4, 1.0, 1.0),
        (52, height - 4, 0.0, 1.0),
    ] {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: view.at(node.transform(Point(x, y))),
            uv: pos2(u, v),
            color: Color32::WHITE,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(mesh));
}

pub(crate) fn register_badge(painter: &Painter, view: &View, node: &Node, value: &str) {
    let bbox = node_rect(view, node);
    let z = view.zoom;
    let y = match node.kind {
        Kind::RegisterBank => 51,
        Kind::Sram => 105,
        Kind::ShiftRegister => 28,
        _ => 30,
    };
    let anchor = if node.pin_layout_columns().is_some() {
        let (Point(left, _), Point(right, bottom)) = local_bounds(node);
        view.at(node.transform(Point((left + right) / 2, bottom - 10)))
    } else if node.rotation.is_multiple_of(2) {
        view.at(node.transform(Point(
            if node.kind == Kind::Sram {
                50
            } else if node.kind == Kind::RegisterBank {
                45
            } else {
                30
            },
            y,
        )))
    } else {
        bbox.center()
    };
    let galley = one_line(
        painter,
        value,
        FontId::monospace((8.0 * z).clamp(6.5, 13.0)),
        MINT,
        (bbox.width() - 10.0 * z).max(5.0),
    );
    let background = Rect::from_center_size(anchor, galley.size() + vec2(4.0, 2.0));
    painter.rect_filled(background, 3.0, BG);
    painter.galley(anchor - galley.size() / 2.0, galley, MINT);
}

pub(super) fn pull_symbol(
    painter: &Painter,
    kind: Kind,
    map: impl Fn(i32, i32) -> Pos2,
    stroke: Stroke,
) {
    let side = if kind == Kind::PullUp { -1 } else { 1 };
    let points = [
        (0, 0),
        (0, 10),
        (6, 14),
        (-6, 19),
        (6, 24),
        (-6, 29),
        (6, 34),
        (0, 38),
        (0, if kind == Kind::PullUp { 51 } else { 44 }),
    ];
    painter.add(Shape::line(
        points.map(|(x, y)| map(x, side * y)).to_vec(),
        stroke,
    ));
    if kind == Kind::PullUp {
        painter.add(Shape::line(
            vec![map(-7, -44), map(0, -51), map(7, -44)],
            stroke,
        ));
    } else {
        for (y, width) in [(44, 7), (48, 4), (52, 2)] {
            painter.line_segment([map(-width, y), map(width, y)], stroke);
        }
    }
}

/// Draws a component with its pin markers. Analog parts use their schematic
/// symbol with leads in the selection colour.
pub(crate) fn node(
    painter: &Painter,
    view: &View,
    node: &Node,
    signal: Signal,
    style: NodeStyle,
    pin_signal: impl Fn(Point) -> Signal,
) {
    let NodeStyle {
        selected,
        ghost,
        show_symbol_labels,
        center_pin_leads,
        bus_port_width,
    } = style;
    if matches!(node.kind, Kind::Analog(_)) {
        let lead_color = if selected { MINT } else { TEXT };
        analog_node(painter, view, node, selected, node.initial, None, |_, _| {
            (lead_color, None)
        });
        return;
    }
    let color = if ghost {
        MINT.gamma_multiply(0.65)
    } else if selected {
        MINT
    } else {
        MUTED
    };
    let component = Component {
        painter,
        view,
        node,
        signal,
        pin_signal: &pin_signal,
        selected,
        ghost,
        show_symbol_labels,
        center_pin_leads,
        bus_port_width,
        bbox: node_rect(view, node),
        color,
        outline: Stroke::new((1.45 * view.zoom).clamp(1.0, 2.7), color),
        fill: if selected { MINT_BG } else { SURFACE },
    };
    if selected && node.kind != Kind::Rectangle {
        painter.rect(
            component.bbox.expand(7.0),
            7.0,
            MINT.gamma_multiply(0.08),
            Stroke::new(1.0, MINT.gamma_multiply(0.5)),
            StrokeKind::Inside,
        );
    }
    component.body();
    component.pin_markers();
}

pub(crate) struct NodeStyle {
    pub(crate) selected: bool,
    pub(crate) ghost: bool,
    pub(crate) show_symbol_labels: bool,
    pub(crate) center_pin_leads: bool,
    pub(crate) bus_port_width: Option<f32>,
}

impl Default for NodeStyle {
    fn default() -> Self {
        Self {
            selected: false,
            ghost: false,
            show_symbol_labels: true,
            center_pin_leads: false,
            bus_port_width: None,
        }
    }
}

/// One digital component being painted, with the strokes and fills shared by
/// its parts.
struct Component<'a> {
    painter: &'a Painter,
    view: &'a View,
    node: &'a Node,
    signal: Signal,
    pin_signal: &'a dyn Fn(Point) -> Signal,
    selected: bool,
    ghost: bool,
    show_symbol_labels: bool,
    center_pin_leads: bool,
    bus_port_width: Option<f32>,
    bbox: Rect,
    color: Color32,
    outline: Stroke,
    fill: Color32,
}

/// Shared drawing pieces.
impl Component<'_> {
    /// The screen position of a point in the component's local coordinates.
    fn at(&self, x: i32, y: i32) -> Pos2 {
        self.view.at(self.node.transform(Point(x, y)))
    }

    /// The screen position of a fractional point in local coordinates.
    fn at_exact(&self, x: f32, y: f32) -> Pos2 {
        let origin = self.at(0, 0);
        origin + (self.at(1, 0) - origin) * x + (self.at(0, 1) - origin) * y
    }

    /// A font size that follows the zoom within readable limits.
    fn font(&self, size: f32) -> f32 {
        (size * self.view.zoom).clamp(8.0, 30.0)
    }

    /// The signal at the pin with the given local offset.
    fn pin_value(&self, offset: Point) -> Signal {
        (self.pin_signal)(self.node.transform(offset))
    }

    fn line(&self, from: (i32, i32), to: (i32, i32), stroke: Stroke) {
        self.screen_line([self.at(from.0, from.1), self.at(to.0, to.1)], stroke);
    }

    fn screen_line(&self, points: [Pos2; 2], stroke: Stroke) {
        schematic_segment(self.painter, points, stroke, self.center_pin_leads);
    }

    fn points(&self, points: &[(i32, i32)]) -> Vec<Pos2> {
        points.iter().map(|&(x, y)| self.at(x, y)).collect()
    }

    fn polyline(&self, points: &[(i32, i32)], stroke: Stroke) {
        self.painter.add(Shape::line(self.points(points), stroke));
    }

    fn polygon(&self, points: &[(i32, i32)], fill: Color32, stroke: Stroke) {
        self.painter
            .add(Shape::convex_polygon(self.points(points), fill, stroke));
    }

    /// The body rectangle in the standard fill and outline.
    fn frame(&self, rounding: f32) {
        self.frame_with(rounding, self.outline);
    }

    /// The body rectangle in the standard fill with its own outline.
    fn frame_with(&self, rounding: f32, stroke: Stroke) {
        self.painter
            .rect(self.bbox, rounding, self.fill, stroke, StrokeKind::Inside);
    }

    /// An inversion bubble with a radius given at zoom 1.
    fn bubble(&self, x: f32, y: f32, radius: f32) {
        self.painter.circle(
            self.at_exact(x, y),
            radius * self.view.zoom,
            self.fill,
            self.outline,
        );
    }

    /// Text centred above the body, `gap` pixels clear of it.
    fn caption_above(&self, text: &str, gap: f32, size: f32, color: Color32) {
        label(
            self.painter,
            self.bbox.center_top() - vec2(0.0, gap),
            Align2::CENTER_BOTTOM,
            text,
            self.font(size),
            color,
        );
    }

    /// Names a distinctive symbol when automatic labels are enabled or it has a custom label.
    fn symbol_caption(&self, gap: f32, size: f32) {
        if self.show_symbol_labels || !self.node.label.is_empty() {
            self.caption_above(self.node.display_label(), gap, size, TEXT);
        }
    }

    /// The component's own label above the body, when it has one.
    fn label_above(&self, gap: f32, size: f32) {
        if !self.node.label.is_empty() {
            self.caption_above(&self.node.label, gap, size, TEXT);
        }
    }

    /// A short monospace legend in the middle of the body.
    fn legend(&self, text: &str, color: Color32) {
        mono(
            self.painter,
            self.bbox.center(),
            Align2::CENTER_CENTER,
            text,
            self.font(9.0),
            color,
        );
    }

    /// Text that starts `distance` along the component's axis and reads away
    /// from it in every rotation.
    fn outward_label(&self, distance: i32, text: &str, size: f32) {
        let anchor = self.at(distance, 0);
        let align = match self.node.rotation {
            1 => Align2::CENTER_BOTTOM,
            2 => Align2::RIGHT_CENTER,
            3 => Align2::CENTER_TOP,
            _ => Align2::LEFT_CENTER,
        };
        let text = one_line(
            self.painter,
            text,
            FontId::proportional(size),
            TEXT,
            (120.0 * self.view.zoom).max(32.0),
        );
        self.painter
            .galley(align.anchor_size(anchor, text.size()).min, text, TEXT);
    }

    /// Names the pin at `(x, y)` just inside the body column it attaches to.
    /// `columns` holds the left and right body edges.
    fn side_pin_caption(
        &self,
        Point(x, y): Point,
        (left, right): (i32, i32),
        caption: &str,
        font: FontId,
    ) {
        let node = self.node;
        let right_side = x > right;
        let anchor_x = if right_side { right - 4 } else { left + 4 };
        let anchor = self.at(anchor_x, y);
        let align = if (node.rotation >= 2) == right_side {
            Align2::LEFT_CENTER
        } else {
            Align2::RIGHT_CENTER
        };
        let available = ((right - left) as f32 * 0.5 - 5.0) * self.view.zoom;
        let galley = one_line(self.painter, caption, font, MUTED, available);
        let pos = align.anchor_size(anchor, galley.size()).min;
        let text = egui::epaint::TextShape::new(pos, galley, MUTED);
        if node.rotation.is_multiple_of(2) {
            self.painter.add(text);
        } else {
            self.painter
                .add(text.with_angle_and_anchor(-std::f32::consts::FRAC_PI_2, align));
        }
    }

    /// Joins every pin to the nearest body column. `caption` then names the
    /// pin when the zoom leaves room; it receives the body columns.
    fn side_pins(&self, caption: impl Fn(&Pin, (i32, i32))) {
        let (Point(left, _), Point(right, _)) = local_bounds(self.node);
        for pin in self.node.pins() {
            let Point(x, y) = pin.offset;
            self.line((x, y), (x.clamp(left, right), y), self.outline);
            if self.view.zoom >= 0.55 {
                caption(&pin, (left, right));
            }
        }
    }

    /// Connection markers: a small solid dot on every pin.
    fn pin_markers(&self) {
        let (painter, view, node) = (self.painter, self.view, self.node);
        let kind = node.kind;
        let z = view.zoom;
        for pin in node.pins() {
            let point = node.transform(pin.offset);
            let tint = if self.ghost {
                MINT
            } else {
                signal_color((self.pin_signal)(point))
            };
            let radius = (2.0 * z).min(3.5);
            let radius = if pin.inverted || pin.output && kind.inverted() {
                // Keep the connection marker clear of the inversion bubble when zoomed out.
                radius
            } else {
                radius.max(1.25)
            };
            painter.circle_filled(view.at(point), radius, tint);
        }
    }
}

/// Radius at zoom 1 of the bubble on an inverted input. The bubble spans most
/// of the 8 units between a pin column and the body edge.
const INPUT_BUBBLE: f32 = 2.5;

/// Component bodies, one method per family.
impl Component<'_> {
    /// Draws the body for the component's kind. A chip package replaces the
    /// schematic body of any kind.
    fn body(&self) {
        let node = self.node;
        if let Some(package) = node.package() {
            return self.chip_package(package);
        }
        match node.kind {
            kind if kind.display() => self.segment_display(),
            Kind::PowerCheck => self.power_check(),
            Kind::BusTransceiver => self.bus_transceiver(),
            Kind::Tunnel => self.tunnel(),
            Kind::DipSwitch | Kind::LedArray => self.bit_bank(),
            Kind::DigitKeypad => self.keypad(),
            Kind::Terminal | Kind::ParallelTerminal | Kind::Keyboard => self.terminal(),
            Kind::MatrixDisplay => self.matrix_display(),
            Kind::Speaker => self.speaker(),
            Kind::RgbLed | Kind::LightBulb | Kind::PolarityLed => self.lamp(),
            Kind::DiodeForward | Kind::DiodeBackward => self.diode(),
            Kind::Fuse => self.fuse(),
            Kind::NoConnect => self.no_connect(),
            Kind::StartupReset => self.startup_reset(),
            Kind::Led => self.led(),
            Kind::Subcircuit => self.subcircuit(),
            Kind::Power | Kind::Ground => self.supply(),
            Kind::PullUp | Kind::PullDown => self.pull(),
            Kind::Clock => self.clock(),
            Kind::Button | Kind::ResetButton => self.button(),
            kind if kind.source() || kind.sink() => self.port(),
            Kind::Not => self.gate(),
            kind if kind.fan_in() => self.gate(),
            _ if node.splitter.is_some() => self.splitter(),
            Kind::Buffer => self.buffer(),
            Kind::Driver => self.driver(),
            kind if Kind::ADVANCED.contains(&kind) => self.advanced(),
            Kind::Rectangle => self.rectangle(),
            _ => self.plain_box(),
        }
    }

    /// A dual in-line package with numbered corner pins and a notch.
    fn chip_package(&self, package: Package) {
        let (painter, node, bbox, selected) = (self.painter, self.node, self.bbox, self.selected);
        let z = self.view.zoom;
        let (Point(left, top), Point(right, _)) = package.body();
        let edge = if selected {
            MINT
        } else {
            BLUE.gamma_multiply(0.81)
        };
        let fill = if selected {
            MINT_BG
        } else {
            Color32::from_rgb(33, 44, 62)
        };
        let chip_outline = Stroke::new((1.35 * z).clamp(1.0, 2.5), edge);
        let pins: std::collections::HashSet<_> =
            node.pins().into_iter().map(|pin| pin.offset).collect();
        for number in 1..=package.count {
            let offset @ Point(x, y) = package.offset(number);
            let connected = pins.contains(&offset);
            let inner = if x == 0 { left + 2 } else { right - 2 };
            let outer = if x == 0 { x + 3 } else { x - 3 };
            let lead = Rect::from_two_pos(self.at(outer, y - 5), self.at(inner, y + 5));
            let lead_color = if connected { DIM } else { BORDER };
            painter.rect(
                lead,
                1.2,
                lead_color,
                Stroke::new(1.0, BG),
                StrokeKind::Inside,
            );
        }
        painter.rect(
            bbox,
            (5.0 * z).clamp(2.0, 12.0),
            fill,
            chip_outline,
            StrokeKind::Inside,
        );
        let mid = (left + right) / 2;
        let notch = self.at(mid, top);
        let radius = 8.0 * z;
        let inward = (self.at(mid, top + 1) - notch).normalized();
        let tangent = vec2(inward.y, -inward.x);
        painter.circle_filled(notch, radius, BG);
        let arc = (0..=14)
            .map(|i| {
                let angle = std::f32::consts::PI * (i as f32 / 14.0);
                notch + (tangent * angle.cos() + inward * angle.sin()) * radius
            })
            .collect();
        painter.add(Shape::line(arc, chip_outline));
        let text_width = (bbox.width() - 14.0 * z).max(10.0);
        let title_pos = if node.label.is_empty() {
            bbox.center()
        } else {
            bbox.center() - vec2(0.0, 5.5 * z)
        };
        centered_line(
            painter,
            title_pos,
            node.name(),
            FontId::monospace(self.font(13.0)),
            TEXT,
            text_width,
        );
        if !node.label.is_empty() && z >= 0.55 {
            centered_line(
                painter,
                bbox.center() + vec2(0.0, 8.0 * z),
                &node.label,
                FontId::proportional(self.font(10.0)),
                MUTED,
                text_width,
            );
        }
        if z >= 0.64 && package.count >= 8 {
            let caption = |number: u16| {
                node.module
                    .as_ref()
                    .and_then(|m| m.ports.iter().find(|p| p.number == number))
                    .filter(|p| matches!(p.name.as_str(), "VCC" | "GND"))
                    .map_or_else(|| number.to_string(), |p| p.name.clone())
            };
            let corners = [1, package.count / 2, package.count / 2 + 1, package.count];
            for number in corners {
                self.side_pin_caption(
                    package.offset(number),
                    (left, right),
                    &caption(number),
                    FontId::monospace(self.font(6.6)),
                );
            }
        }
    }

    fn segment_display(&self) {
        let (painter, node, bbox) = (self.painter, self.node, self.bbox);
        let pins = node.pins();
        let (bits, dot) = node
            .display
            .lit(node.kind, |i| self.pin_value(pins[i].offset));
        painter.rect(bbox, 4.0, BG, Stroke::new(1.2, BORDER), StrokeKind::Inside);
        segment_art(painter, node, self.view, bits, dot, component_color(node));
        let (Point(left, top), Point(right, bottom)) = local_bounds(node);
        for (index, pin) in pins.into_iter().enumerate() {
            let Point(x, y) = pin.offset;
            let side = if index == 0 {
                node.display.bus_side
            } else {
                None
            };
            let target = match side {
                Some(BusSide::Left) => (left, y),
                Some(BusSide::Right) => (right, y),
                Some(BusSide::Top) => (x, top),
                Some(BusSide::Bottom) => (x, bottom),
                None => (x.clamp(left, right), if y == 0 { top } else { bottom }),
            };
            self.line((x, y), target, self.outline);
        }
    }

    fn power_check(&self) {
        let powered = (self.pin_signal)(self.node.pos) == Signal::Bits(1, 1)
            && self.pin_value(Point(0, GRID)) == Signal::Bits(0, 1);
        let tint = if powered { MINT } else { ORANGE };
        self.frame_with(4.0, Stroke::new(self.outline.width, tint));
        for y in [0, GRID] {
            self.line((0, y), (8, y), self.outline);
        }
        self.legend("PWR", tint);
    }

    fn bus_transceiver(&self) {
        self.frame(3.0);
        for pin in self.node.pins() {
            let Point(x, y) = pin.offset;
            self.line((x, y), (x.clamp(4, 16), y), self.outline);
        }
    }

    fn tunnel(&self) {
        let node = self.node;
        let tint = signal_color(self.signal);
        self.line((0, 0), (4, 0), Stroke::new(1.5, tint));
        self.polygon(
            &[(4, 0), (15, -7), (15, 7)],
            tint.gamma_multiply(0.23),
            Stroke::new(1.5, tint),
        );
        let caption = if node.label.trim().is_empty() {
            "Name tunnel"
        } else {
            &node.label
        };
        self.outward_label(20, caption, self.font(11.0));
    }

    /// A DIP switch or an LED array: one cell per bit.
    fn bit_bank(&self) {
        let (painter, node, signal, bbox, outline) = (
            self.painter,
            self.node,
            self.signal,
            self.bbox,
            self.outline,
        );
        let switches = node.kind == Kind::DipSwitch;
        let pin_tint = signal_color(signal);
        let lamp = component_color(node);
        let link = if switches { -8 } else { 8 };
        self.line(
            (0, 0),
            (link, 0),
            Stroke::new(2.0 * self.view.zoom, pin_tint),
        );
        painter.rect(bbox, 5.0, BG, outline, StrokeKind::Inside);
        let cell = |x, y, w, h| Rect::from_two_pos(self.at(x - w, y - h), self.at(x + w, y + h));
        for bit in 0..node.bits {
            let x = bank_cell_x(node, bit);
            let high = matches!(signal, Signal::Bits(value, _) if value & (1 << bit) != 0);
            if switches {
                painter.rect_filled(cell(x, 0, 7, 15), 3.0, BORDER);
                let y = if high { -7 } else { 7 };
                painter.rect_filled(cell(x, y, 6, 6), 2.0, if high { MINT } else { MUTED });
            } else {
                let tint = match signal {
                    Signal::Bits(_, _) if high => lamp,
                    Signal::Conflict | Signal::Unknown => pin_tint.gamma_multiply(0.75),
                    _ => BORDER,
                };
                painter.rect(
                    cell(x, 0, 7, 11),
                    2.0,
                    if high { lamp } else { SURFACE },
                    Stroke::new(1.0, tint),
                    StrokeKind::Inside,
                );
            }
        }
        if !node.label.is_empty() {
            let caption = one_line(
                painter,
                &node.label,
                FontId::proportional(self.font(11.0)),
                TEXT,
                bbox.width().max(25.0),
            );
            painter.galley(
                pos2(
                    bbox.center().x - caption.size().x / 2.0,
                    bbox.top() - caption.size().y - 4.0,
                ),
                caption,
                TEXT,
            );
        }
    }

    fn keypad(&self) {
        let (painter, view, node) = (self.painter, self.view, self.node);
        let z = view.zoom;
        let active = match self.signal {
            Signal::Bits(value, KEY_BITS) => value,
            _ => 0,
        };
        self.frame(7.0);
        for (digit, name) in KEYS.into_iter().enumerate() {
            let key = keypad_key(view, node, digit);
            let on = active & (1 << digit) != 0;
            if !on {
                painter.rect_filled(key.translate(vec2(0.0, (1.6 * z).min(3.0))), 4.0, BG);
            }
            painter.rect(
                key,
                (4.0 * z).clamp(2.0, 6.0),
                if on {
                    MINT_BG
                } else {
                    Color32::from_rgb(33, 48, 68)
                },
                Stroke::new(
                    (z * 1.1).clamp(0.75, 1.5),
                    if on { MINT } else { DIM.gamma_multiply(0.62) },
                ),
                StrokeKind::Inside,
            );
            if z >= 0.55 {
                mono(
                    painter,
                    key.center(),
                    Align2::CENTER_CENTER,
                    name,
                    self.font(11.0),
                    if on { MINT } else { TEXT },
                );
            }
        }
        self.side_pins(|pin, columns| {
            let font = FontId::proportional(self.font(7.5));
            self.side_pin_caption(pin.offset, columns, pin.name, font);
        });
        self.caption_above(node.display_label(), 5.0, 11.0, TEXT);
    }

    /// A terminal with its screen area, or a keyboard naming its mode.
    fn terminal(&self) {
        let (painter, view, node) = (self.painter, self.view, self.node);
        let z = view.zoom;
        self.frame(5.0);
        if matches!(node.kind, Kind::Terminal | Kind::ParallelTerminal) {
            painter.rect_filled(
                terminal_rect(view, node),
                2.0,
                terminal_color(0, node.terminal.depth),
            );
        } else if z >= 0.55 {
            let area = Rect::from_two_pos(self.at(14, -10), self.at(80, 36));
            let mode = node.terminal.keyboard_mode;
            centered_line(
                painter,
                area.center(),
                if mode == KeyboardMode::Matrix {
                    "Matrix"
                } else {
                    mode.name()
                },
                FontId::proportional(self.font(10.0)),
                TEXT,
                area.width(),
            );
        }
        self.side_pins(|pin, columns| {
            let font = FontId::proportional((7.5 * z).clamp(6.0, 14.0));
            self.side_pin_caption(pin.offset, columns, pin.name, font);
        });
        self.caption_above(node.display_label(), 5.0, 11.0, TEXT);
    }

    fn matrix_display(&self) {
        let (painter, node) = (self.painter, self.node);
        let z = self.view.zoom;
        self.frame(5.0);
        let Point(width, height) = matrix_screen_size(node);
        painter.rect_filled(
            Rect::from_two_pos(self.at(52, -4), self.at(52 + width, height - 4)),
            0.0,
            Color32::BLACK,
        );
        let configured = node.pin_layout_columns().is_some();
        self.side_pins(|pin, columns| {
            let size = (8.5 * z).clamp(6.0, 15.0);
            if configured {
                self.side_pin_caption(pin.offset, columns, pin.name, FontId::proportional(size));
            } else {
                label(
                    painter,
                    self.at(29, pin.offset.1),
                    Align2::CENTER_CENTER,
                    pin.name,
                    size,
                    MUTED,
                );
            }
        });
        self.caption_above(node.display_label(), 5.0, 11.0, TEXT);
    }

    fn speaker(&self) {
        let node = self.node;
        let z = self.view.zoom;
        self.frame(5.0);
        self.line((0, 0), (8, 0), Stroke::new(1.7, signal_color(self.signal)));
        icon(
            self.painter,
            self.bbox.center(),
            (27.0 * z).clamp(8.0, 35.0),
            if node.volume == 0 { DIM } else { MINT },
            Icon::Speaker,
        );
        if z >= 0.45 {
            self.symbol_caption(3.0, 10.5);
        }
    }

    /// An RGB LED, a light bulb or a polarity-aware LED, lit from its pins.
    fn lamp(&self) {
        let (painter, node, outline) = (self.painter, self.node, self.outline);
        let kind = node.kind;
        let z = self.view.zoom;
        let bulb = kind == Kind::LightBulb;
        let center_y = match kind {
            Kind::LightBulb => 20,
            Kind::PolarityLed => 40,
            _ => 0,
        };
        let pins = node.pins();
        let value_at = |index: usize| self.pin_value(pins[index].offset);
        let tint = if kind == Kind::PolarityLed {
            (value_at(0) == Signal::Bits(1, 1) && value_at(1) == Signal::Bits(0, 1))
                .then(|| component_color(node))
        } else if bulb {
            match (value_at(0), value_at(1)) {
                (Signal::Bits(a, 1), Signal::Bits(b, 1)) if a != b => Some(component_color(node)),
                _ => None,
            }
        } else {
            let rgb = [0, 1, 2].map(|index| {
                if value_at(index) == Signal::Bits(1, 1) {
                    255
                } else {
                    0
                }
            });
            (rgb != [0, 0, 0]).then(|| Color32::from_rgb(rgb[0], rgb[1], rgb[2]))
        };
        for (index, pin) in pins.iter().enumerate() {
            let Point(x, y) = pin.offset;
            let stroke = Stroke::new(outline.width, signal_color(value_at(index)));
            self.line((x, y), (12, y), stroke);
            self.line((12, y), (19, center_y), stroke);
        }
        let center = self.at(25, center_y);
        let radius = (12.0 * z).max(3.0);
        if let Some(tint) = tint {
            painter.circle_filled(center, radius + 4.0 * z, tint.gamma_multiply(0.18));
        }
        painter.circle(center, radius, tint.unwrap_or(SURFACE), outline);
        if bulb {
            self.line((20, 15), (30, 25), outline);
            self.line((20, 25), (30, 15), outline);
        }
        if !node.label.is_empty() {
            self.outward_label(45, &node.label, self.font(11.0));
        }
    }

    fn diode(&self) {
        let outline = self.outline;
        let y = if self.node.kind == Kind::DiodeForward {
            1
        } else {
            -1
        };
        self.line((0, 0), (0, 5 * y), outline);
        self.polygon(&[(-6, 5 * y), (6, 5 * y), (0, 14 * y)], self.fill, outline);
        self.line((-6, 14 * y), (6, 14 * y), outline);
        self.line((0, 14 * y), (0, GRID * y), outline);
        if self.node.initial != 0 {
            self.line((-7, 16 * y), (7, 3 * y), Stroke::new(outline.width, ORANGE));
        }
    }

    fn fuse(&self) {
        let outline = self.outline;
        self.line((0, 0), (5, 0), outline);
        self.line((15, 0), (GRID, 0), outline);
        self.frame(2.0);
        if self.node.initial == 0 {
            self.line((4, 0), (16, 0), outline);
        } else {
            self.line((6, 3), (14, -3), Stroke::new(outline.width, ORANGE));
        }
    }

    fn no_connect(&self) {
        self.line((-6, -6), (6, 6), self.outline);
        self.line((-6, 6), (6, -6), self.outline);
    }

    fn startup_reset(&self) {
        self.frame(4.0);
        self.line((-7, 0), (0, 0), self.outline);
        self.legend("RST", TEXT);
        self.label_above(4.0, 11.0);
    }

    fn led(&self) {
        let (painter, node, signal) = (self.painter, self.node, self.signal);
        let z = self.view.zoom;
        let lamp = component_color(node);
        let active = matches!(signal, Signal::Bits(value, _) if value != 0);
        let center = self.at(24, 0);
        let radius = (12.0 * z).max(3.0);
        let pin_tint = signal_color(signal);
        self.line((0, 0), (11, 0), Stroke::new(1.7, pin_tint));
        if active {
            painter.circle_filled(center, radius + 4.0 * z, lamp.gamma_multiply(0.15));
        }
        painter.circle(
            center,
            radius,
            if active { lamp } else { SURFACE },
            Stroke::new(1.4, if active { lamp } else { MUTED }),
        );
        if active {
            painter.circle_filled(
                center - vec2(radius * 0.22, radius * 0.24),
                radius * 0.28,
                Color32::WHITE.gamma_multiply(0.40),
            );
        }
        if !node.label.is_empty() {
            self.outward_label(43, &node.label, self.font(11.0));
        }
    }

    fn subcircuit(&self) {
        let node = self.node;
        let tint = if node.module_usable() { BLUE } else { ORANGE };
        self.frame_with(5.0, Stroke::new(1.4, tint));
        self.caption_above(node.display_label(), 5.0, 11.0, TEXT);
        let (Point(left, top), Point(right, bottom)) = local_bounds(node);
        for pin in node.pins() {
            let Point(x, y) = pin.offset;
            self.line(
                (x, y),
                (x.clamp(left, right), y.clamp(top, bottom)),
                Stroke::new(1.25, tint),
            );
            if self.view.zoom > 0.75 && (x < left || x > right) {
                self.side_pin_caption(
                    pin.offset,
                    (left, right),
                    &node.pin_name(&pin),
                    FontId::proportional(self.font(8.0)),
                );
            }
        }
    }

    /// A power arrow or a ground symbol.
    fn supply(&self) {
        let tint = if self.ghost {
            MINT
        } else {
            signal_color(self.signal)
        };
        let line = Stroke::new((1.35 * self.view.zoom).clamp(1.0, 2.2), tint);
        self.line((0, 0), (-12, 0), line);
        if self.node.kind == Kind::Ground {
            for (x, span) in [(-12, 7), (-17, 5), (-22, 2)] {
                self.line((x, -span), (x, span), line);
            }
        } else {
            self.polyline(&[(-12, -6), (-22, 0), (-12, 6)], line);
        }
        // A symbol turned to point down or up has its wire where the label
        // would stand above it. The label goes past the tip of the symbol.
        let tip = self.at(-25, 0);
        let along = tip - self.at(0, 0);
        let y = along.y;
        if self.node.label.is_empty() || y.abs() <= along.x.abs() {
            self.label_above(5.0, 10.0);
        } else {
            let (offset, align) = if y > 0.0 {
                (vec2(0.0, 3.0), Align2::CENTER_TOP)
            } else {
                (vec2(0.0, -3.0), Align2::CENTER_BOTTOM)
            };
            label(
                self.painter,
                tip + offset,
                align,
                &self.node.label,
                self.font(10.0),
                TEXT,
            );
        }
    }

    fn pull(&self) {
        let (painter, node, bbox) = (self.painter, self.node, self.bbox);
        pull_symbol(painter, node.kind, |x, y| self.at(x, y), self.outline);
        if !node.label.is_empty() {
            let (anchor, align) = if node.rotation.is_multiple_of(2) {
                (bbox.right_center() + vec2(5.0, 0.0), Align2::LEFT_CENTER)
            } else {
                (bbox.center_top() - vec2(0.0, 4.0), Align2::CENTER_BOTTOM)
            };
            label(painter, anchor, align, &node.label, self.font(10.5), TEXT);
        }
    }

    fn clock(&self) {
        let outline = self.outline;
        self.line(
            (-6, 0),
            (0, 0),
            Stroke::new(
                outline.width,
                if self.ghost {
                    MINT
                } else {
                    signal_color(self.signal)
                },
            ),
        );
        self.frame(4.0);
        let wave = [
            (-31, 5),
            (-26, 5),
            (-26, -5),
            (-21, -5),
            (-21, 5),
            (-16, 5),
            (-16, -5),
            (-11, -5),
        ];
        self.polyline(&wave, outline);
        self.symbol_caption(4.0, 10.5);
    }

    fn button(&self) {
        let (painter, node, outline) = (self.painter, self.node, self.outline);
        let active = self
            .signal
            .logic_level()
            .is_some_and(|level| level ^ node.button.active_low);
        let face = button_face(self.view, node);
        self.frame(5.0);
        self.line((-8, 0), (0, 0), outline);
        painter.rect(
            face,
            4.0,
            if active { MINT_BG } else { TOP },
            Stroke::new(1.3, if active { MINT } else { BORDER }),
            StrokeKind::Inside,
        );
        mono(
            painter,
            face.center(),
            Align2::CENTER_CENTER,
            if active {
                if node.button.active_low { "0" } else { "1" }
            } else if node.kind == Kind::ResetButton {
                "RST"
            } else {
                "PUSH"
            },
            self.font(8.0),
            if active { MINT } else { TEXT },
        );
        if node.button.mode == ButtonMode::Clocked {
            self.line((-3 * GRID, GRID), (-52, GRID), outline);
            label(
                painter,
                self.at(-30, 22),
                Align2::CENTER_CENTER,
                "CLK",
                self.font(8.0),
                MUTED,
            );
        }
        self.caption_above(node.display_label(), 5.0, 11.0, TEXT);
    }

    /// A source or sink shown as a card with its name and value.
    fn port(&self) {
        let z = self.view.zoom;
        let tint = signal_color(self.signal);
        let border = if self.selected {
            MINT
        } else {
            tint.gamma_multiply(0.65)
        };
        self.frame_with(6.0, Stroke::new(1.30, border));
        let link = if self.node.kind.source() { -9 } else { 9 };
        let width = self.bus_port_width.unwrap_or(2.0 * z);
        self.line((0, 0), (link, 0), Stroke::new(width, tint));
        signal_card(self.painter, self.bbox, self.node, self.signal, tint, z);
    }

    /// A logic gate in its distinctive shape, with bubbles on inverted pins.
    fn gate(&self) {
        let (painter, view, node, outline, fill) =
            (self.painter, self.view, self.node, self.outline, self.fill);
        let kind = node.kind;
        let z = view.zoom;
        let (Point(x1, y1), Point(x2, y2)) = local_bounds(node);
        let w = (x2 - x1) as f32;
        let center_y = (y1 + y2) as f32 / 2.0;
        let half = (y2 - y1) as f32 / 2.0;
        // `x` runs from 0 at the back of the body to 1 at its tip, `y` from −1 to 1.
        let coords = |x: f32, y: f32| {
            let x = x1 as f32 + x * w;
            let y = (center_y + half * y) * if node.mirrored { -1.0 } else { 1.0 };
            let offset = match node.rotation {
                1 => vec2(y, -x),
                2 => vec2(-x, -y),
                3 => vec2(-y, x),
                _ => vec2(x, y),
            };
            view.at(node.pos) + offset * z
        };
        let and_shape = matches!(kind, Kind::And | Kind::Nand);
        let tip = coords(if and_shape { 0.93 } else { 1.0 }, 0.0);
        let bubble_radius = 4.2 * z;
        let mut bubble = None;
        let mut points = gate_outline(kind, coords);
        if matches!(kind, Kind::Xor | Kind::Xnor) {
            let wing = (0..=20)
                .map(|i| {
                    let t = 1.0 - i as f32 / 10.0;
                    coords(0.23 * (1.0 - t * t) - 0.15, t)
                })
                .collect();
            painter.add(Shape::line(wing, outline));
        }
        for pin in node.pins() {
            let Point(x, y) = pin.offset;
            if pin.output {
                let terminal = self.at(x, y);
                let start = if kind.inverted() {
                    let direction = (terminal - tip).normalized();
                    bubble = Some(tip + direction * bubble_radius);
                    tip + direction * (2.0 * bubble_radius)
                } else {
                    tip
                };
                self.screen_line([start, terminal], outline);
                continue;
            }
            // The back of the body on this pin's row.
            let back = if and_shape || kind == Kind::Not {
                x1 as f32
            } else {
                let normalized = (y as f32 - center_y) / half;
                x1 as f32 + (1.0 - normalized * normalized) * w * 0.23
            };
            let row = y as f32;
            let end = if pin.inverted {
                self.bubble(back - INPUT_BUBBLE, row, INPUT_BUBBLE);
                back - 2.0 * INPUT_BUBBLE
            } else {
                back
            };
            self.screen_line([self.at(x, y), self.at_exact(end, row)], outline);
        }
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(coords(0.43, 0.0), fill);
        for point in &points {
            mesh.colored_vertex(*point, fill);
        }
        for i in 0..points.len() as u32 {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % points.len() as u32);
        }
        painter.add(Shape::mesh(mesh));
        points.push(points[0]);
        painter.add(Shape::line(points, outline));
        if let Some(bubble) = bubble {
            painter.circle(
                bubble,
                bubble_radius,
                BG,
                Stroke::new(outline.width.min(1.45 * z), outline.color),
            );
        }
        self.symbol_caption(8.0 * z, 11.0);
    }

    fn splitter(&self) {
        let node = self.node;
        let Some(splitter) = &node.splitter else {
            return;
        };
        let tint = if splitter.ports.is_ok() {
            self.color
        } else {
            ORANGE
        };
        self.frame_with(3.0, Stroke::new(1.5, tint));
        let caption = if node.label.is_empty() {
            "BUS"
        } else {
            &node.label
        };
        self.caption_above(caption, 5.0, 11.0, tint);
        for pin in node.pins() {
            let Point(x, y) = pin.offset;
            self.line((x, y), (if pin.output { 15 } else { 5 }, y), self.outline);
        }
    }

    fn buffer(&self) {
        self.line((0, 0), (6, 0), self.outline);
        self.line((31, 0), (40, 0), self.outline);
        self.polygon(&[(6, -16), (31, 0), (6, 16)], self.fill, self.outline);
        self.label_above(4.0, 11.0);
    }

    /// A three-state driver with its select stem.
    fn driver(&self) {
        let node = self.node;
        let outline = self.outline;
        let pins = node.pins();
        let select_y = pins[1].offset.1;
        let side = select_y.signum() as f32;
        let output = self.at(pins[2].offset.0, 0);
        self.line((-GRID, 0), (-12, 0), outline);
        // The stem and the output lead stop at the outer edge of a bubble.
        let (select_bubble, output_bubble) = (2.6, 3.2);
        // The slanted edge crosses the stem 5 from the axis. A circle on the
        // stem touches that edge when its centre is 26/24 radii further out.
        let select_center = 5.0 + select_bubble * 26.0 / 24.0;
        let stem_end = if node.active_low_driver() {
            select_center + select_bubble
        } else {
            6.0
        };
        let lead_start = if node.invert_output {
            12.0 + 2.0 * output_bubble
        } else {
            12.0
        };
        self.screen_line(
            [self.at(0, select_y), self.at_exact(0.0, side * stem_end)],
            outline,
        );
        self.screen_line([self.at_exact(lead_start, 0.0), output], outline);
        self.polygon(&[(-12, -10), (12, 0), (-12, 10)], self.fill, outline);
        if node.active_low_driver() {
            self.bubble(0.0, side * select_center, select_bubble);
        }
        if node.invert_output {
            self.bubble(12.0 + output_bubble, 0.0, output_bubble);
        }
        self.label_above(5.0, 11.0);
    }

    /// An advanced component with abbreviated pin names. For P pins and L
    /// caption characters, drawing takes O(P + L) time and space.
    fn advanced(&self) {
        let (painter, node, bbox, outline) = (self.painter, self.node, self.bbox, self.outline);
        let kind = node.kind;
        let z = self.view.zoom;
        let (Point(left, top), Point(right, bottom)) = local_bounds(node);
        let configured = node.pin_layout_columns().is_some();
        // Taper the single-data-pin side, leaving the body envelope and
        // every grid contact in place.
        let (left_inset, right_inset) = match (kind, configured) {
            (Kind::Mux, false) => (0, 14),
            (Kind::Demux, false) => (14, 0),
            _ => (0, 0),
        };
        if left_inset + right_inset > 0 {
            self.polygon(
                &[
                    (left, top + left_inset),
                    (right, top + right_inset),
                    (right, bottom - right_inset),
                    (left, bottom - left_inset),
                ],
                self.fill,
                outline,
            );
        } else if kind == Kind::SdCard {
            self.polygon(
                &[
                    (left + 3, top),
                    (right - 15, top),
                    (right, top + 15),
                    (right, bottom - 3),
                    (right - 3, bottom),
                    (left + 3, bottom),
                    (left, bottom - 3),
                    (left, top + 3),
                ],
                self.fill,
                outline,
            );
            if z >= 0.55 {
                let contact =
                    Stroke::new((1.4 * z).clamp(1.0, 3.5), Color32::from_rgb(168, 143, 98));
                for x in [35, 43, 51, 59, 67] {
                    self.line((x, top + 5), (x, top + 11), contact);
                }
            }
        } else {
            self.frame(4.0);
        }
        let display_name = if node.label.is_empty() {
            advanced_caption(node)
        } else {
            &node.label
        };
        let (caption_pos, caption_align) = if kind == Kind::Decoder && !configured {
            let align = match node.rotation {
                1 => Align2::CENTER_TOP,
                2 => Align2::LEFT_CENTER,
                3 => Align2::CENTER_BOTTOM,
                _ => Align2::RIGHT_CENTER,
            };
            (self.at(0, (node.channel_count() - 1) * GRID / 2), align)
        } else {
            (bbox.center_top() - vec2(0.0, 5.0), Align2::CENTER_BOTTOM)
        };
        label(
            painter,
            caption_pos,
            caption_align,
            display_name,
            self.font(11.0),
            TEXT,
        );
        for pin in node.pins() {
            let Point(x, y) = pin.offset;
            if !configured && kind.has_selector() && pin.name == "Select" {
                // Select is centered between the columns, so its vertical
                // lead meets the midpoint of the top or bottom edge.
                let inset = (left_inset + right_inset) / 2;
                let (edge, inward) = if y < top {
                    (top + inset, 6)
                } else {
                    (bottom - inset, -6)
                };
                self.line((x, y), (x, edge), outline);
                if z >= 0.7 {
                    painter.text(
                        self.at(x, edge + inward),
                        Align2::CENTER_CENTER,
                        "S",
                        FontId::monospace(self.font(7.0)),
                        MUTED,
                    );
                }
                continue;
            }
            if !configured && kind == Kind::BitSelect && pin.name == "Select" {
                self.line((x, y), (x, y.signum() * 10), outline);
                continue;
            }
            let inner_x = x.clamp(left, right);
            if pin.inverted {
                let outward = (x - inner_x).signum() as f32;
                let edge = inner_x as f32;
                self.bubble(edge + outward * INPUT_BUBBLE, y as f32, INPUT_BUBBLE);
                self.screen_line(
                    [
                        self.at(x, y),
                        self.at_exact(edge + outward * 2.0 * INPUT_BUBBLE, y as f32),
                    ],
                    outline,
                );
            } else {
                self.line((x, y), (inner_x, y), outline);
            }
            if z >= 0.7 && (configured || !kind.has_selector() || pin.channel.is_some()) {
                let caption = pin.channel.map_or_else(
                    || pin_abbreviation(&pin).to_owned(),
                    |channel| channel.to_string(),
                );
                self.side_pin_caption(
                    pin.offset,
                    (left, right),
                    &caption,
                    FontId::monospace(self.font(7.0)),
                );
            }
        }
    }

    fn rectangle(&self) {
        let node = self.node;
        let rgba = |[r, g, b, a]: [u8; 4]| Color32::from_rgba_unmultiplied(r, g, b, a);
        self.painter.rect(
            self.bbox,
            5.0,
            rgba(node.rectangle.fill),
            Stroke::new(
                f32::from(node.rectangle.stroke_width) * self.view.zoom,
                node.rectangle.stroke.map_or(BORDER, rgba),
            ),
            StrokeKind::Inside,
        );
        if !node.label.is_empty() && node.label != "-" {
            label(
                self.painter,
                self.bbox.left_top() + vec2(9.0, -4.0),
                Align2::LEFT_BOTTOM,
                &node.label,
                self.font(11.0),
                MUTED,
            );
        }
    }

    /// A labelled box for notes, tests and unsupported parts. A note has no
    /// border.
    fn plain_box(&self) {
        let node = self.node;
        let tint = if node.kind == Kind::Other {
            ORANGE
        } else {
            MUTED
        };
        if node.kind != Kind::Note {
            self.frame_with(5.0, Stroke::new(1.0, tint.gamma_multiply(0.6)));
        }
        label(
            self.painter,
            self.bbox.left_center() + vec2(7.0, 0.0),
            Align2::LEFT_CENTER,
            node.display_label(),
            self.font(11.0),
            tint,
        );
    }
}

/// The closed outline of a gate body. `coords` maps the unit gate, with `x`
/// from 0 to 1 and `y` from −1 to 1, to the screen.
fn gate_outline(kind: Kind, coords: impl Fn(f32, f32) -> Pos2) -> Vec<Pos2> {
    if kind == Kind::Not {
        vec![coords(0.0, -0.85), coords(1.0, 0.0), coords(0.0, 0.85)]
    } else if matches!(kind, Kind::And | Kind::Nand) {
        let mut path = vec![coords(0.0, -1.0), coords(0.47, -1.0)];
        for i in 1..=20 {
            let a = std::f32::consts::PI * (i as f32 / 20.0 - 0.5);
            path.push(coords(0.47 + 0.46 * a.cos(), a.sin()));
        }
        path.push(coords(0.0, 1.0));
        path
    } else {
        let mut path = Vec::new();
        for i in 0..=20 {
            let t = i as f32 / 20.0;
            path.push(coords(t, -1.0 + t.powf(2.25)));
        }
        for i in (0..20).rev() {
            let t = i as f32 / 20.0;
            path.push(coords(t, 1.0 - t.powf(2.25)));
        }
        for i in 1..20 {
            let t = 1.0 - i as f32 / 10.0;
            path.push(coords(0.23 * (1.0 - t * t), t));
        }
        path
    }
}

/// The default caption above an advanced component.
fn advanced_caption(node: &Node) -> &'static str {
    match node.kind {
        Kind::Mux => "MUX",
        Kind::Demux => "DEMUX",
        Kind::Decoder => "DECODE",
        Kind::Add => "ADD",
        Kind::Negate => "NEG",
        Kind::BitCount => "BIT COUNT",
        Kind::BitExtend => "SIGN EXTEND",
        Kind::BitSelect => "BIT SELECT",
        Kind::Shift => "SHIFT",
        Kind::Subtract => "SUB",
        Kind::Multiply => {
            if node.signed {
                "SIGNED ×"
            } else {
                "MULTIPLY"
            }
        }
        Kind::Compare => {
            if node.signed {
                "SIGNED CMP"
            } else {
                "COMPARE"
            }
        }
        Kind::Counter => "COUNTER",
        Kind::CounterPreset => "PRESET COUNTER",
        Kind::Rom => "ROM",
        Kind::RomDual => "DUAL ROM",
        Kind::LookupTable => "LUT",
        Kind::RamBlock => "BLOCK RAM",
        Kind::Eeprom => "EEPROM",
        Kind::RamAsync => "ASYNC RAM",
        Kind::RamDualAccess => "DUAL READ RAM",
        Kind::RamDual | Kind::RamSingle | Kind::RamSelected => "RAM",
        Kind::Prng => "PRNG",
        Kind::PropagationDelay => "DELAY",
        Kind::SrFlipFlop => "SR FF",
        Kind::JkAsync => "JK FF · S/R",
        Kind::PriorityEncoder | Kind::PinPriorityEncoder => "PRIORITY ENCODER",
        Kind::Divide | Kind::DigitalDivide => "DIVIDER",
        Kind::SdCard => "SD CARD",
        Kind::Mos6502 => "MOS 6502",
        Kind::Register => "REG",
        Kind::DelayedBuffer => "DELAY",
        Kind::ShiftRegister => "SHIFT REG",
        Kind::RegisterBank => "REGISTER BANK",
        Kind::Sram => "SRAM",
        Kind::DLatch => "D LATCH",
        Kind::SrLatch => "SR LATCH",
        Kind::JkFlipFlop => "JK FF",
        Kind::TFlipFlop => "T FF",
        _ => "D FF",
    }
}

/// The short name shown beside a pin inside an advanced component.
fn pin_abbreviation(pin: &Pin) -> &'static str {
    match pin.name {
        "Data in" => "D",
        "Write enable" => "WE",
        "Write address" => "W",
        "Read address A" => "A",
        "Read address B" => "B",
        "Data A" => "DA",
        "Data B" => "DB",
        "Serial in" => "In",
        "Carry in" => "Ci",
        "Carry out" => "Co",
        "Borrow in" => "Bi",
        "Borrow out" => "Bo",
        "Difference" => "D",
        "Sum" => "S",
        "Clock" | "C" => ">",
        "Enable" => "En",
        "Overflow" => "Ov",
        "Clear" => "Clr",
        "Set" => "S",
        "Count" => "Q",
        "Product" => "P",
        "Address" => "A",
        "Select" => "Sel",
        "Data" if pin.output => "D",
        name => name,
    }
}

/// Segment strips of a seven-segment digit in a unit square, from a to g.
const SEVEN_SEGMENTS: [((f32, f32), (f32, f32)); 7] = [
    ((0.23, 0.11), (0.73, 0.11)),
    ((0.79, 0.15), (0.79, 0.46)),
    ((0.79, 0.54), (0.79, 0.86)),
    ((0.23, 0.90), (0.73, 0.90)),
    ((0.17, 0.54), (0.17, 0.86)),
    ((0.17, 0.15), (0.17, 0.46)),
    ((0.23, 0.50), (0.73, 0.50)),
];

fn segment_art(painter: &Painter, node: &Node, view: &View, bits: u16, dot: bool, on: Color32) {
    let (Point(left, top), Point(right, bottom)) = local_bounds(node);
    let scale = node.display.scale();
    let off = Color32::from_rgb(29, 35, 49);
    let project = |p: Pos2| {
        view.at(node.transform(Point(
            (left as f32 + p.x * (right - left) as f32).round() as i32,
            (top as f32 + p.y * (bottom - top) as f32).round() as i32,
        )))
    };
    let seven = SEVEN_SEGMENTS;
    let sixteen = [
        ((0.22, 0.10), (0.45, 0.10)),
        ((0.53, 0.10), (0.76, 0.10)),
        ((0.82, 0.14), (0.82, 0.46)),
        ((0.82, 0.54), (0.82, 0.86)),
        ((0.53, 0.90), (0.76, 0.90)),
        ((0.22, 0.90), (0.45, 0.90)),
        ((0.16, 0.54), (0.16, 0.86)),
        ((0.16, 0.14), (0.16, 0.46)),
        ((0.22, 0.50), (0.45, 0.50)),
        ((0.53, 0.50), (0.76, 0.50)),
        ((0.26, 0.17), (0.40, 0.44)),
        ((0.49, 0.14), (0.49, 0.46)),
        ((0.72, 0.17), (0.58, 0.44)),
        ((0.58, 0.56), (0.72, 0.83)),
        ((0.49, 0.54), (0.49, 0.86)),
        ((0.40, 0.56), (0.26, 0.83)),
    ];
    let strips = if node.kind == Kind::SixteenSegment {
        sixteen.as_slice()
    } else {
        seven.as_slice()
    };
    for (i, &((x0, y0), (x1, y1))) in strips.iter().enumerate() {
        let a = project(pos2(x0, y0));
        let b = project(pos2(x1, y1));
        let along = (b - a).normalized() * (3.0 * scale * view.zoom).max(1.0);
        let across = vec2(-along.y, along.x);
        let fill = if bits & (1 << i) != 0 { on } else { off };
        let polygon = vec![
            a,
            a + along + across,
            b - along + across,
            b,
            b - along - across,
            a + along - across,
        ];
        painter.add(Shape::convex_polygon(polygon, fill, Stroke::NONE));
    }
    if node.kind != Kind::SevenSegment || node.display.decimal_point {
        painter.circle_filled(
            project(pos2(0.91, 0.90)),
            (3.1 * scale * view.zoom).max(1.0),
            if dot { on } else { off },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plexer_trapezoids_join_every_grid_pin_to_the_outline() {
        let ctx = egui::Context::default();
        let view = View {
            origin: pos2(160.0, 160.0),
            zoom: 0.5,
        };
        for kind in [Kind::Mux, Kind::Demux] {
            let mut component = Node::new(kind, Point(120, 180), "");
            for selector_bits in [1, 2, crate::circuit::MAX_SELECTOR_BITS] {
                component.selector_bits = selector_bits;
                let (Point(left, _), Point(right, _)) = local_bounds(&component);
                for rotation in 0..4 {
                    component.rotation = rotation;
                    for (mirrored, flipped) in
                        [(false, false), (false, true), (true, false), (true, true)]
                    {
                        component.mirrored = mirrored;
                        component.flip_selector = flipped;
                        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
                            node(
                                ui.painter(),
                                &view,
                                &component,
                                Signal::Z,
                                NodeStyle::default(),
                                |_| Signal::Z,
                            );
                        });
                        frame.textures_delta.clear();
                        let outline = frame
                            .shapes
                            .iter()
                            .find_map(|shape| match &shape.shape {
                                Shape::Path(path) if path.closed && path.points.len() == 4 => {
                                    Some(&path.points)
                                }
                                _ => None,
                            })
                            .expect("the body is a filled four-sided path");
                        let [tl, tr, br, bl] = outline[..] else {
                            unreachable!()
                        };
                        let long_side = if kind == Kind::Mux {
                            (tl, bl)
                        } else {
                            (tr, br)
                        };
                        let short_side = if kind == Kind::Mux {
                            (tr, br)
                        } else {
                            (tl, bl)
                        };
                        assert!(
                            long_side.0.distance(long_side.1) > short_side.0.distance(short_side.1)
                        );
                        for (pin, contact) in component.positioned_pins() {
                            assert_eq!((contact.0 % GRID, contact.1 % GRID), (0, 0));
                            let join = if pin.name == "Select" {
                                let (a, b) = if flipped { (tl, tr) } else { (bl, br) };
                                a.lerp(b, 0.5)
                            } else {
                                let Point(x, y) = pin.offset;
                                view.at(component.transform(Point(x.clamp(left, right), y)))
                            };
                            let lead = [view.at(contact), join];
                            assert!(frame.shapes.iter().any(|shape| {
                                matches!(&shape.shape, Shape::LineSegment { points, .. } if *points == lead)
                            }), "{kind:?} {selector_bits} bits, rotation {rotation}, mirrored {mirrored}, flipped {flipped}: {pin:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn keyboard_pin_captions_fit_inside_the_body_without_overlaps() {
        use crate::terminal::KeyboardMode;
        let ctx = egui::Context::default();
        for mode in [KeyboardMode::Matrix, KeyboardMode::Ps2, KeyboardMode::Uart] {
            let mut keyboard = Node::new(Kind::Keyboard, Point(0, 0), "");
            keyboard.terminal.keyboard_mode = mode;
            for rotation in 0..4 {
                keyboard.rotation = rotation;
                for zoom in [0.55, 1.0, 2.5] {
                    let view = View {
                        origin: pos2(250.0, 250.0),
                        zoom,
                    };
                    let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
                        node(
                            ui.painter(),
                            &view,
                            &keyboard,
                            Signal::Bits(255, 8),
                            NodeStyle::default(),
                            |_| Signal::Bits(255, 8),
                        );
                    });
                    frame.textures_delta.clear();
                    let labels: Vec<_> = frame
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            Shape::Text(text) if text.galley.text() != "Full keyboard" => {
                                Some(text.visual_bounding_rect())
                            }
                            _ => None,
                        })
                        .collect();
                    assert_eq!(labels.len(), keyboard.pins().len() + 1);
                    let body = node_rect(&view, &keyboard);
                    for (index, rect) in labels.iter().copied().enumerate() {
                        assert!(
                            body.contains_rect(rect),
                            "{mode:?} rotation {rotation} zoom {zoom}"
                        );
                        assert!(
                            labels[..index].iter().all(|label| !rect.intersects(*label)),
                            "{mode:?} rotation {rotation} zoom {zoom} {labels:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn side_pin_captions_stay_inside_the_body_and_follow_their_pin_rows() {
        use crate::circuit::PinLayout;

        let ctx = egui::Context::default();
        for (kind, layout) in [
            (Kind::Mos6502, PinLayout::Default),
            (Kind::Mos6502, PinLayout::AllRight),
            (Kind::SdCard, PinLayout::Default),
            (Kind::SdCard, PinLayout::Split),
            (Kind::SdCard, PinLayout::AllLeft),
            (Kind::SdCard, PinLayout::AllRight),
            (Kind::RegisterBank, PinLayout::Default),
            (Kind::RegisterBank, PinLayout::AllLeft),
            (Kind::CounterPreset, PinLayout::Default),
            (Kind::Mux, PinLayout::AllLeft),
            (Kind::Terminal, PinLayout::AllRight),
            (Kind::MatrixDisplay, PinLayout::AllRight),
        ] {
            let mut component = Node::new(kind, Point(0, 0), "");
            component.pin_layout = layout;
            let pins = component.pins();
            for rotation in 0..4 {
                component.rotation = rotation;
                for zoom in [0.7, 1.0, 6.0] {
                    let view = View {
                        origin: pos2(100.0, 100.0),
                        zoom,
                    };
                    let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
                        node(
                            ui.painter(),
                            &view,
                            &component,
                            Signal::Z,
                            NodeStyle::default(),
                            |_| Signal::Z,
                        );
                    });
                    frame.textures_delta.clear();
                    let captions: Vec<_> = frame
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            Shape::Text(text) if text.fallback_color == MUTED => {
                                Some(text.visual_bounding_rect())
                            }
                            _ => None,
                        })
                        .collect();
                    assert_eq!(captions.len(), pins.len(), "{kind:?}");
                    let body = node_rect(&view, &component);
                    for (index, (rect, pin)) in captions.iter().zip(&pins).enumerate() {
                        assert!(
                            body.shrink(1.0).contains_rect(*rect),
                            "{kind:?} rotation {rotation} zoom {zoom} pin {}",
                            pin.name
                        );
                        let pin_pos = view.at(component.transform(pin.offset));
                        let offset = rect.center() - pin_pos;
                        let row_error = if rotation % 2 == 0 {
                            offset.y
                        } else {
                            offset.x
                        };
                        assert!(
                            row_error.abs() < 2.0 * zoom + 1.0,
                            "{kind:?} pin {} offset {offset:?}",
                            pin.name
                        );
                        assert!(
                            captions[..index]
                                .iter()
                                .all(|other| !rect.intersects(*other)),
                            "{kind:?} rotation {rotation} zoom {zoom} pin {}",
                            pin.name
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn hiding_automatic_symbol_labels_keeps_custom_labels_and_port_names() {
        let ctx = egui::Context::default();
        let view = View {
            origin: pos2(100.0, 100.0),
            zoom: 1.0,
        };
        let gate = Node::new(Kind::Xor, Point(0, 0), "");
        let labelled_gate = Node::new(Kind::And, Point(0, 80), "Carry");
        let port = Node::new(Kind::Output, Point(0, 160), "COUT");
        for show_symbol_labels in [true, false] {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                for component in [&gate, &labelled_gate, &port] {
                    node(
                        ui.painter(),
                        &view,
                        component,
                        Signal::Bits(0, 1),
                        NodeStyle {
                            show_symbol_labels,
                            ..NodeStyle::default()
                        },
                        |_| Signal::Bits(0, 1),
                    );
                }
            });
            output.textures_delta.clear();
            let captions: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    Shape::Text(text) => Some(text.galley.text()),
                    _ => None,
                })
                .collect();
            assert_eq!(captions.contains(&"XOR"), show_symbol_labels);
            assert!(captions.contains(&"Carry"));
            assert!(captions.contains(&"COUT"));
        }
    }

    #[test]
    fn inverted_gate_bubbles_clear_the_output_connection_marker() {
        let ctx = egui::Context::default();
        for kind in [Kind::Nand, Kind::Nor, Kind::Xnor, Kind::Not] {
            let mut gate = Node::new(kind, Point(0, 0), "");
            for (rotation, zoom) in [(0, 2.5), (1, 0.2), (2, 1.0), (3, 0.5)] {
                gate.rotation = rotation;
                let view = View {
                    origin: pos2(250.0, 250.0),
                    zoom,
                };
                let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
                    node(
                        ui.painter(),
                        &view,
                        &gate,
                        Signal::Bits(1, 1),
                        NodeStyle::default(),
                        |_| Signal::Bits(1, 1),
                    );
                });
                frame.textures_delta.clear();
                let output = gate.pins().into_iter().find(|pin| pin.output).unwrap();
                let terminal = view.at(gate.transform(output.offset));
                let circles: Vec<_> = frame
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        Shape::Circle(circle) => Some(circle),
                        _ => None,
                    })
                    .collect();
                let bubble = circles[0];
                let pin = circles.last().unwrap();
                assert_eq!(pin.center, terminal);
                assert_eq!(pin.stroke, Stroke::NONE);
                assert!(pin.radius < bubble.radius);
                assert!(
                    bubble.center.distance(pin.center)
                        > bubble.radius
                            + pin.radius
                            + (bubble.stroke.width + pin.stroke.width) / 2.0,
                    "{kind:?} at {zoom}×",
                );
            }
        }
    }

    /// The shapes of one component drawn alone.
    fn drawn(ctx: &egui::Context, view: &View, component: &Node) -> Vec<Shape> {
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            node(
                ui.painter(),
                view,
                component,
                Signal::Z,
                NodeStyle::default(),
                |_| Signal::Z,
            );
        });
        frame.textures_delta.clear();
        frame.shapes.into_iter().map(|shape| shape.shape).collect()
    }

    /// Centre and radius of each inversion bubble on an input. Bubbles take
    /// the body fill; connection markers and output bubbles do not.
    fn input_bubbles(shapes: &[Shape]) -> Vec<(Pos2, f32)> {
        shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Circle(circle) if circle.fill == SURFACE => {
                    Some((circle.center, circle.radius))
                }
                _ => None,
            })
            .collect()
    }

    /// Whether a lead runs between the two points.
    fn has_lead(shapes: &[Shape], from: Pos2, to: Pos2) -> bool {
        shapes.iter().any(|shape| match shape {
            Shape::LineSegment { points, .. } => {
                points[0].distance(from) < 0.01 && points[1].distance(to) < 0.01
            }
            _ => false,
        })
    }

    #[test]
    fn input_bubbles_touch_the_back_of_each_gate_shape() {
        let ctx = egui::Context::default();
        for kind in [Kind::And, Kind::Nand, Kind::Or, Kind::Xor] {
            for (inputs, zoom) in [(2, 1.0), (3, 2.0), (5, 0.6)] {
                let view = View {
                    origin: pos2(250.0, 250.0),
                    zoom,
                };
                let mut gate = Node::new(kind, Point(0, 0), "");
                gate.inputs = inputs;
                gate.async_invert = (1 << inputs) - 1;
                let shapes = drawn(&ctx, &view, &gate);
                let outline = shapes
                    .iter()
                    .filter_map(|shape| match shape {
                        Shape::Path(path) => Some(&path.points),
                        _ => None,
                    })
                    .max_by_key(|points| points.len())
                    .unwrap();
                let bubbles = input_bubbles(&shapes);
                assert_eq!(bubbles.len(), usize::from(inputs), "{kind:?}");
                let pins = gate.pins();
                for (&(centre, radius), pin) in bubbles.iter().zip(&pins) {
                    assert!((radius - INPUT_BUBBLE * zoom).abs() < 1e-3);
                    let terminal = view.at(gate.transform(pin.offset));
                    assert!((centre.y - terminal.y).abs() < 1e-3);
                    // The first crossing of the pin's row is the back of the body.
                    let back = outline
                        .windows(2)
                        .filter(|edge| (edge[0].y - centre.y) * (edge[1].y - centre.y) <= 0.0)
                        .filter(|edge| edge[0].y != edge[1].y)
                        .map(|edge| {
                            let t = (centre.y - edge[0].y) / (edge[1].y - edge[0].y);
                            edge[0].x + (edge[1].x - edge[0].x) * t
                        })
                        .fold(f32::INFINITY, f32::min);
                    // The outline approximates the curved back with chords.
                    assert!(
                        (back - centre.x - radius).abs() < 0.1 * zoom,
                        "{kind:?} with {inputs} inputs: body at {back}, bubble at {centre:?}"
                    );
                    assert!(has_lead(
                        &shapes,
                        terminal,
                        pos2(centre.x - radius, centre.y)
                    ));
                }
            }
        }
    }

    #[test]
    fn input_bubbles_touch_the_edge_of_a_box_body() {
        use crate::circuit::PinLayout;
        let ctx = egui::Context::default();
        let view = View {
            origin: pos2(250.0, 250.0),
            zoom: 1.5,
        };
        for (kind, layout) in [
            (Kind::Dff, PinLayout::Default),
            (Kind::DffAsync, PinLayout::Default),
            (Kind::JkFlipFlop, PinLayout::Default),
            (Kind::Eeprom, PinLayout::Default),
            (Kind::CounterPreset, PinLayout::AllRight),
        ] {
            let mut part = Node::new(kind, Point(0, 0), "");
            part.async_invert = 0b10;
            part.pin_layout = layout;
            for rotation in 0..4 {
                part.rotation = rotation;
                let shapes = drawn(&ctx, &view, &part);
                let body = node_rect(&view, &part);
                let pin = part.pins().into_iter().find(|pin| pin.inverted).unwrap();
                let terminal = view.at(part.transform(pin.offset));
                let bubbles = input_bubbles(&shapes);
                assert_eq!(bubbles.len(), 1, "{kind:?}");
                let (centre, radius) = bubbles[0];
                assert!((radius - INPUT_BUBBLE * view.zoom).abs() < 1e-3);
                // The centre lies one radius outside the body on the pin's row.
                let nearest = body.clamp(centre);
                assert!(
                    (nearest.distance(centre) - radius).abs() < 1e-3,
                    "{kind:?} rotation {rotation}"
                );
                let outward = (terminal - nearest).normalized();
                assert!((nearest + outward * radius).distance(centre) < 1e-3);
                assert!(has_lead(&shapes, terminal, centre + outward * radius));
            }
        }
    }

    #[test]
    fn driver_bubbles_touch_the_triangle() {
        let ctx = egui::Context::default();
        let view = View {
            origin: pos2(250.0, 250.0),
            zoom: 2.0,
        };
        for flip in [false, true] {
            let mut driver = Node::new(Kind::Driver, Point(0, 0), "");
            driver.select_active_low = true;
            driver.invert_output = true;
            driver.flip_selector = flip;
            let shapes = drawn(&ctx, &view, &driver);
            let bubbles = input_bubbles(&shapes);
            let [(select, select_radius), (output, output_radius)] = bubbles[..] else {
                panic!("a driver draws two bubbles");
            };
            let tip = view.at(Point(12, 0));
            assert!((output.x - tip.x - output_radius).abs() < 1e-3);
            assert_eq!(output.y, tip.y);
            // Distance from the select bubble to the slanted edge it sits on.
            let side = if flip { 1.0 } else { -1.0 };
            let corner = view.at(Point(-12, 0)) + vec2(0.0, side * 10.0 * view.zoom);
            let edge = (tip - corner).normalized();
            let offset = select - corner;
            let distance = (offset.x * edge.y - offset.y * edge.x).abs();
            assert!((distance - select_radius).abs() < 1e-3, "{distance}");
            let pins = driver.pins();
            assert!(has_lead(
                &shapes,
                view.at(pins[1].offset),
                pos2(select.x, select.y + side * select_radius)
            ));
            assert!(has_lead(
                &shapes,
                pos2(output.x + output_radius, output.y),
                view.at(pins[2].offset)
            ));
        }
    }

    #[test]
    fn pull_resistors_draw_their_schematic_instead_of_a_signal_card() {
        let ctx = egui::Context::default();
        let view = View {
            origin: pos2(80.0, 80.0),
            zoom: 1.0,
        };
        for (kind, terminal) in [(Kind::PullUp, -51), (Kind::PullDown, 44)] {
            let mut resistor = Node::new(kind, Point(0, 0), "");
            for rotation in 0..4 {
                resistor.rotation = rotation;
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    node(
                        ui.painter(),
                        &view,
                        &resistor,
                        Signal::Bits(0, 1),
                        NodeStyle::default(),
                        |_| Signal::Bits(0, 1),
                    );
                });
                output.textures_delta.clear();
                let pin = view.at(resistor.pos);
                let end = view.at(resistor.transform(Point(0, terminal)));
                assert!(output.shapes.iter().any(|shape| matches!(
                    &shape.shape, Shape::Path(path)
                    if path.points.len() == 9 && path.points[0] == pin && path.points[8] == end
                )));
                assert!(
                    !output
                        .shapes
                        .iter()
                        .any(|shape| matches!(&shape.shape, Shape::Rect(_)))
                );
            }
        }
    }

    #[test]
    fn signal_cards_keep_their_geometry_and_align_mixed_formats() {
        for kind in [Kind::Input, Kind::Output] {
            let mut node = Node::new(kind, Point(0, 0), "");
            for rotation in 0..4 {
                node.rotation = rotation;
                let mut narrower = None;
                for (min, max) in [(1, 8), (9, 16), (17, 32), (33, 64)] {
                    node.bits = max;
                    let expected = local_bounds(&node);
                    assert_ne!(narrower, Some(expected));
                    narrower = Some(expected);
                    for bits in min..=max {
                        node.bits = bits;
                        for format in NumberFormat::ALL {
                            node.number_format = format;
                            assert_eq!(local_bounds(&node), expected);
                            assert_eq!(node.pins()[0].offset, Point(0, 0));
                        }
                    }
                }
            }
        }

        let rows = [
            ("DEC", NumberFormat::Decimal, 50, 8),
            ("BIN", NumberFormat::Binary, 12, 4),
            ("HEX", NumberFormat::Hexadecimal, 50, 8),
            ("A", NumberFormat::Hexadecimal, 7, 4),
            ("OCT", NumberFormat::Octal, 50, 8),
        ];
        for (width, zoom) in [(940.0, 0.75), (1352.0, 1.17)] {
            let ctx = egui::Context::default();
            let mut frame = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 450.0))),
                    ..Default::default()
                },
                |ui| {
                    let view = View {
                        origin: pos2(100.0, 100.0),
                        zoom,
                    };
                    for (row, (label, format, value, bits)) in rows.into_iter().enumerate() {
                        let signal = Signal::Bits(value, bits);
                        let mut output = Node::new(Kind::Output, Point(0, row as i32 * 60), label);
                        output.bits = bits;
                        output.number_format = format;
                        node(
                            ui.painter(),
                            &view,
                            &output,
                            signal,
                            NodeStyle::default(),
                            |_| signal,
                        );
                    }
                },
            );
            frame.textures_delta.clear();
            let letters = frame
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    Shape::Text(text) => Some(text),
                    _ => None,
                })
                .collect::<Vec<_>>();
            let mut right = None;
            for (_, format, value, bits) in rows {
                let value = Signal::Bits(value, bits).display_as(format);
                let text = letters
                    .iter()
                    .find(|text| text.galley.text() == value)
                    .unwrap();
                let edge = text.pos.x + text.galley.size().x;
                let reference = *right.get_or_insert(edge);
                assert!((edge - reference).abs() < 0.75);
            }
            let badges: Vec<_> = frame
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    Shape::Rect(rect) if rect.fill == MINT.gamma_multiply(0.19) => Some(rect.rect),
                    _ => None,
                })
                .collect();
            assert_eq!(badges.len(), rows.len());
            assert!((badges[2].width() - badges[3].width()).abs() < 0.75);
        }
    }
}
