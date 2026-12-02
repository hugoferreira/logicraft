use crate::circuit::{GRID, Kind, Node, Point, Signal};
use eframe::egui::{self, Align2, Color32, FontId, Painter, Pos2, Rect, Stroke, Vec2, pos2, vec2};

mod analog;
mod bounds;
mod digital;
mod icons;

pub(crate) use analog::{ELECTRON_SPACING, analog_node, captions_value, crt_screen, electron_dots};
pub(crate) use bounds::{button_face, dip_bit_at, keypad_digit_at, local_bounds, node_rect};
pub(crate) use digital::{NodeStyle, matrix_screen, node, register_badge, terminal_content};
pub(crate) use icons::{Icon, component_icon, icon};

pub(crate) const BG: Color32 = Color32::from_rgb(13, 19, 29);
pub(crate) const PANEL: Color32 = Color32::from_rgb(20, 28, 41);
pub(crate) const TOP: Color32 = Color32::from_rgb(18, 25, 37);
pub(crate) const SURFACE: Color32 = Color32::from_rgb(24, 35, 50);
pub(crate) const BORDER: Color32 = Color32::from_rgb(43, 57, 76);
pub(crate) const TEXT: Color32 = Color32::from_rgb(234, 240, 250);
pub(crate) const MUTED: Color32 = Color32::from_rgb(155, 173, 198);
pub(crate) const DIM: Color32 = Color32::from_rgb(111, 132, 161);
pub(crate) const MINT: Color32 = Color32::from_rgb(93, 229, 190);
pub(crate) const MINT_BG: Color32 = Color32::from_rgb(24, 59, 56);
pub(crate) const BLUE: Color32 = Color32::from_rgb(107, 153, 221);
pub(crate) const ORANGE: Color32 = Color32::from_rgb(244, 186, 107);
pub(crate) const RED: Color32 = Color32::from_rgb(243, 125, 140);

pub(crate) fn signal_color(signal: Signal) -> Color32 {
    match signal {
        Signal::Bits(0, _) => BLUE,
        Signal::Bits(_, _) => MINT,
        Signal::Z => DIM,
        Signal::Conflict => RED,
        Signal::Unknown | Signal::PartialBus { .. } => ORANGE,
    }
}

pub(crate) fn to_screen(origin: Pos2, zoom: f32, point: Point) -> Pos2 {
    origin + vec2(point.0 as f32, point.1 as f32) * zoom
}

pub(crate) fn label(p: &Painter, pos: Pos2, align: Align2, text: &str, size: f32, color: Color32) {
    p.text(pos, align, text, FontId::proportional(size), color);
}

pub(crate) fn mono(p: &Painter, pos: Pos2, align: Align2, text: &str, size: f32, color: Color32) {
    p.text(pos, align, text, FontId::monospace(size), color);
}

/// Draws a segment in O(1) time and space. An open path keeps the supplied
/// centerline, so adjoining strokes with different widths can't snap apart.
pub(crate) fn schematic_segment(painter: &Painter, points: [Pos2; 2], stroke: Stroke, centered: bool) {
    if centered {
        painter.line(points.to_vec(), stroke);
    } else {
        painter.line_segment(points, stroke);
    }
}

pub struct View {
    pub origin: Pos2,
    pub zoom: f32,
}

impl View {
    pub const WORLD: Self = Self {
        origin: Pos2::ZERO,
        zoom: 1.0,
    };

    fn component_rect(&self, node: &Node, first: Point, second: Point) -> Rect {
        Rect::from_two_pos(
            self.at(node.transform(first)),
            self.at(node.transform(second)),
        )
    }

    pub fn at(&self, point: Point) -> Pos2 {
        to_screen(self.origin, self.zoom, point)
    }
    pub fn world(&self, pos: Pos2) -> Pos2 {
        ((pos - self.origin) / self.zoom).to_pos2()
    }

    pub fn project_rect(&self, rect: Rect) -> Rect {
        Rect::from_min_max(
            self.origin + rect.min.to_vec2() * self.zoom,
            self.origin + rect.max.to_vec2() * self.zoom,
        )
    }

    pub fn snap(&self, pos: Pos2) -> Point {
        snap_offset(self.world(pos).to_vec2())
    }
}

pub(crate) fn snap_offset(offset: Vec2) -> Point {
    let round = |coordinate: f32| (coordinate / GRID as f32 + 0.5).floor() as i32 * GRID;
    Point(round(offset.x), round(offset.y))
}

pub(crate) fn component_color(node: &Node) -> Color32 {
    node.display.color.map_or(
        if node.kind == Kind::SixteenSegment {
            Color32::from_rgb(170, 139, 255)
        } else {
            RED
        },
        |[r, g, b]| Color32::from_rgb(r, g, b),
    )
}

pub(crate) fn one_line(
    painter: &Painter,
    value: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(value.to_owned(), font, color);
    job.wrap.max_width = width.max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    painter.layout_job(job)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum CanvasBackground {
    #[default]
    Dotted,
    Grid,
    None,
}

impl CanvasBackground {
    pub(crate) const OPTIONS: [(Self, &'static str); 3] = [
        (Self::Dotted, "Dotted"),
        (Self::Grid, "Grid"),
        (Self::None, "None"),
    ];
}

pub(crate) fn canvas_background(painter: &Painter, rect: Rect, view: &View, background: CanvasBackground) {
    painter.rect_filled(rect, 0.0, BG);
    if background == CanvasBackground::None {
        return;
    }
    let mut stride = GRID as f32 * view.zoom;
    while stride < 16.0 {
        stride *= 2.0;
    }
    let start = rect.min
        + vec2(
            (view.origin.x - rect.min.x).rem_euclid(stride),
            (view.origin.y - rect.min.y).rem_euclid(stride),
        );
    if background == CanvasBackground::Grid {
        let line = Stroke::new(1.0, Color32::from_rgb(28, 39, 54));
        let mut x = start.x;
        while x < rect.right() {
            painter.vline(x, rect.y_range(), line);
            x += stride;
        }
        let mut y = start.y;
        while y < rect.bottom() {
            painter.hline(rect.x_range(), y, line);
            y += stride;
        }
        return;
    }
    let dot = Color32::from_rgb(42, 55, 74);
    let mut y = start.y;
    while y < rect.bottom() {
        let mut x = start.x;
        while x < rect.right() {
            painter.circle_filled(pos2(x, y), 1.05, dot);
            x += stride;
        }
        y += stride;
    }
}

pub(crate) fn segment_fraction(point: Pos2, start: Pos2, axis: Vec2) -> f32 {
    let length_sq = axis.length_sq();
    if length_sq == 0.0 {
        0.0
    } else {
        ((point - start).dot(axis) / length_sq).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Shape;

    #[test]
    fn canvas_backgrounds_share_grid_alignment_and_none_stays_plain() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(70.0, 70.0));
        let view = View {
            origin: pos2(7.0, 11.0),
            zoom: 1.0,
        };
        let render = |background| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                canvas_background(ui.painter(), rect, &view, background);
            });
            output.textures_delta.clear();
            output
                .shapes
                .into_iter()
                .map(|shape| shape.shape)
                .collect::<Vec<_>>()
        };
        let plain = render(CanvasBackground::None);
        assert!(
            matches!(plain.as_slice(), [Shape::Rect(fill)] if fill.rect == rect && fill.fill == BG)
        );
        let dotted = render(CanvasBackground::Dotted);
        assert!(
            dotted
                .iter()
                .any(|shape| matches!(shape, Shape::Circle(dot) if dot.center == view.origin))
        );
        let grid = render(CanvasBackground::Grid);
        for points in [
            [pos2(7.0, 0.0), pos2(7.0, 70.0)],
            [pos2(0.0, 11.0), pos2(70.0, 11.0)],
        ] {
            assert!(grid.iter().any(|shape| matches!(shape, Shape::LineSegment { points: actual, .. } if *actual == points)));
        }
    }
}
