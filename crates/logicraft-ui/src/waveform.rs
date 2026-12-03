//! Waveform viewport and painting over read-only sample projections.
use crate::theme::{BG, BLUE, ORANGE};
use egui::{Align2, FontId, Painter, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2, pos2, vec2};
use std::ops::Range;

const WHEEL_ZOOM_OCTAVE_POINTS: f32 = 120.0;
const MAX_WHEEL_ZOOM_OCTAVES: f32 = 2.0;
pub const MIN_VISIBLE_SAMPLES: usize = 4;

#[derive(Clone, Copy)]
struct Anchor {
    sample: usize,
    width: usize,
    before_percent: usize,
}

/// A view of samples indexed by acquisition order. The owner chooses whether
/// the default viewport follows the last sample or stays around an anchor.
#[derive(Clone, Copy)]
pub struct PlotWindow {
    length: usize,
    anchor: Option<Anchor>,
}

impl PlotWindow {
    pub fn trailing(length: usize) -> Self {
        Self {
            length,
            anchor: None,
        }
    }

    pub fn anchored(length: usize, sample: usize, width: usize, before_percent: usize) -> Self {
        Self {
            length,
            anchor: Some(Anchor {
                sample,
                width,
                before_percent: before_percent.min(100),
            }),
        }
    }
}

/// The gestures report when the caller should hold its sample buffer and when
/// the selected range is ready to inspect.
pub struct Interaction {
    pub response: Response,
    pub hold_capture: bool,
    pub finished_range: bool,
}

enum PlotDrag {
    Pan {
        origin_x: f32,
        end: usize,
        width: usize,
    },
    Measure {
        anchor: usize,
    },
}

/// UI state only. Samples and capture policy are owned by the caller.
#[derive(Default)]
pub struct Viewport {
    width: Option<usize>,
    end: Option<usize>,
    markers: [Option<usize>; 2],
    selecting: bool,
    drag: Option<PlotDrag>,
}

impl Viewport {
    pub fn range(&self, window: PlotWindow) -> Range<usize> {
        let width = self
            .width
            .unwrap_or_else(|| window.anchor.map_or(window.length, |anchor| anchor.width))
            .min(window.length);
        let end = self
            .end
            .unwrap_or_else(|| {
                window.anchor.map_or(window.length, |anchor| {
                    let before = width.saturating_mul(anchor.before_percent) / 100;
                    anchor.sample.saturating_add(width - before)
                })
            })
            .clamp(width, window.length);
        end - width..end
    }

    pub fn width_override(&self) -> Option<usize> {
        self.width
    }

    pub fn is_default_window(&self) -> bool {
        self.width.is_none() && self.end.is_none()
    }

    pub fn follow(&mut self) {
        self.end = None;
        self.markers = [None; 2];
        self.selecting = false;
        self.drag = None;
    }

    pub fn clear_width_override(&mut self) {
        self.width = None;
    }

    pub fn fit(&mut self, window: PlotWindow) {
        self.width = window.anchor.is_some().then_some(window.length);
        self.end = None;
    }

    pub fn pan(&mut self, window: PlotWindow, by: isize) -> bool {
        let range = self.range(window);
        let end = range
            .end
            .saturating_add_signed(by)
            .clamp(range.len(), window.length);
        if end == range.end {
            return false;
        }
        self.end = Some(end);
        true
    }

    pub fn zoom(&mut self, window: PlotWindow, frozen: bool, inward: bool) {
        let before = self.range(window);
        let width = if inward {
            before.len().div_ceil(2).max(MIN_VISIBLE_SAMPLES)
        } else {
            before.len().saturating_mul(2)
        }
        .min(window.length);
        if frozen {
            let anchor = self.markers[0]
                .filter(|marker| before.contains(marker))
                .unwrap_or(before.start + before.len() / 2);
            self.end = Some(
                anchor
                    .saturating_add(width.div_ceil(2))
                    .clamp(width, window.length),
            );
        }
        self.width = (window.anchor.is_some() || width < window.length).then_some(width);
    }

    fn zoom_at(&mut self, window: PlotWindow, anchor: usize, fraction: f32, factor: f32) -> bool {
        let length = window.length;
        let before = self.range(window);
        let width = ((before.len() as f32 / factor).round() as usize)
            .clamp(MIN_VISIBLE_SAMPLES.min(length), length);
        if width == before.len() {
            return false;
        }
        let offset = (fraction * width.saturating_sub(1) as f32).round() as usize;
        let start = anchor.saturating_sub(offset).min(length - width);
        self.end = Some(start + width);
        self.width = Some(width);
        true
    }

    pub fn markers(&self) -> [Option<usize>; 2] {
        self.markers
    }

    pub fn set_markers(&mut self, markers: [Option<usize>; 2]) {
        self.markers = markers;
    }

    pub fn selecting_range(&self) -> bool {
        self.selecting
    }

    pub fn select_range(&mut self, selecting: bool) {
        self.selecting = selecting;
    }

    pub fn cursor_range(&self, length: usize) -> Option<Range<usize>> {
        if let [Some(a), Some(b)] = self.markers
            && a.max(b) < length
        {
            Some(a.min(b)..a.max(b) + 1)
        } else {
            None
        }
    }

    pub fn interact(
        &mut self,
        ui: &Ui,
        window: PlotWindow,
        rect: Rect,
        id: egui::Id,
        sample_at: impl Fn(Pos2) -> usize,
    ) -> Interaction {
        use egui::PointerButton::Primary;
        let response = ui.interact(rect, id, Sense::click_and_drag());
        let length = window.length;
        let range = self.range(window);
        let mut hold_capture = false;
        let mut finished_range = false;
        if range.is_empty() || rect.width() <= 0.0 {
            return Interaction {
                response,
                hold_capture,
                finished_range,
            };
        }
        if response.drag_started_by(Primary) {
            let (shift, origin) =
                ui.input(|input| (input.modifiers.shift, input.pointer.press_origin()));
            let origin = origin.or(response.interact_pointer_pos());
            self.drag = Some(if std::mem::take(&mut self.selecting) || shift {
                let anchor = origin.map_or(range.start, &sample_at);
                hold_capture = true;
                self.markers = [Some(anchor), Some(anchor)];
                PlotDrag::Measure { anchor }
            } else {
                PlotDrag::Pan {
                    origin_x: origin.map_or(rect.center().x, |pos| pos.x),
                    end: range.end,
                    width: range.len(),
                }
            });
        }
        if response.dragged_by(Primary) || response.drag_stopped_by(Primary) {
            match self.drag {
                Some(PlotDrag::Pan {
                    origin_x,
                    end,
                    width,
                }) => {
                    if let Some(pos) = response.interact_pointer_pos() {
                        let shift =
                            ((origin_x - pos.x) * width as f32 / rect.width()).round() as isize;
                        let target = end.saturating_add_signed(shift).clamp(width, length);
                        if target != range.end {
                            hold_capture = true;
                            self.end = Some(target);
                        }
                    }
                }
                Some(PlotDrag::Measure { anchor }) => {
                    if let Some(pos) = response.interact_pointer_pos() {
                        hold_capture = true;
                        self.markers = [Some(anchor), Some(sample_at(pos))];
                    }
                    if response.drag_stopped_by(Primary) {
                        finished_range = true;
                    }
                }
                None => {}
            }
            if response.drag_stopped_by(Primary) {
                self.drag = None;
            }
            ui.ctx().request_repaint();
        }
        if self.selecting || matches!(self.drag, Some(PlotDrag::Measure { .. })) {
            if response.hovered() || response.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
        } else if response.dragged_by(Primary) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if response.hovered()
            && !response.dragged()
            && let Some(pos) = response.hover_pos()
        {
            let (scroll, pinch, pan) = ui.input(|input| {
                (
                    input.smooth_scroll_delta,
                    input.zoom_delta(),
                    input.modifiers.shift,
                )
            });
            if pinch != 1.0 || scroll != Vec2::ZERO {
                let fraction = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                if pinch != 1.0 {
                    hold_capture |= self.zoom_at(window, sample_at(pos), fraction, pinch);
                } else if scroll.x.abs() > scroll.y.abs() || pan {
                    let delta = if scroll.x.abs() > scroll.y.abs() {
                        scroll.x
                    } else {
                        scroll.y
                    };
                    let shift = (-delta * range.len() as f32 / rect.width()).round() as isize;
                    hold_capture |= self.pan(window, shift);
                } else {
                    hold_capture |= self.zoom_at(
                        window,
                        sample_at(pos),
                        fraction,
                        (scroll.y / WHEEL_ZOOM_OCTAVE_POINTS)
                            .clamp(-MAX_WHEEL_ZOOM_OCTAVES, MAX_WHEEL_ZOOM_OCTAVES)
                            .exp2(),
                    );
                }
                ui.input_mut(|input| input.smooth_scroll_delta = Vec2::ZERO);
                ui.ctx().request_repaint();
            }
        }
        if response.double_clicked_by(Primary) {
            self.fit(window);
            ui.ctx().request_repaint();
            return Interaction {
                response,
                hold_capture,
                finished_range,
            };
        }
        if let Some(pos) = response
            .interact_pointer_pos()
            .filter(|_| response.clicked())
        {
            let marker = usize::from(ui.input(|input| input.modifiers.shift));
            hold_capture = true;
            self.markers[marker] = Some(sample_at(pos));
            ui.ctx().request_repaint();
        }
        Interaction {
            response,
            hold_capture,
            finished_range,
        }
    }
}

pub fn paint_cursors(
    painter: &Painter,
    plot: Rect,
    range: &Range<usize>,
    markers: [Option<usize>; 2],
    x: impl Fn(usize) -> f32,
    badges: bool,
) {
    if let [Some(a), Some(b)] = markers
        && !range.is_empty()
        && a.min(b) < range.end
        && a.max(b) >= range.start
    {
        let left = if a.min(b) < range.start {
            plot.left()
        } else {
            x(a.min(b))
        };
        let right = if a.max(b) >= range.end {
            plot.right()
        } else {
            x(a.max(b))
        };
        painter.rect_filled(
            Rect::from_min_max(pos2(left, plot.top()), pos2(right, plot.bottom())).intersect(plot),
            0.0,
            BLUE.gamma_multiply(0.13),
        );
    }
    for ((name, color), marker) in [("A", ORANGE), ("B", BLUE)].into_iter().zip(markers) {
        if let Some(marker) = marker.filter(|marker| range.contains(marker)) {
            let x = x(marker);
            if badges {
                let badge = Rect::from_center_size(pos2(x, plot.center().y), vec2(14.0, 15.0));
                painter.rect_filled(badge, 3.0, color);
                painter.text(
                    badge.center(),
                    Align2::CENTER_CENTER,
                    name,
                    FontId::monospace(10.0),
                    BG,
                );
            } else {
                painter.vline(x, plot.y_range(), Stroke::new(1.25, color));
            }
        }
    }
}

/// Draw held values from samples with a boundary coordinate for each step.
/// For N samples, costs O(N) time and O(1) scratch beyond emitted shapes.
pub fn paint_steps<T: Copy + PartialEq>(
    painter: &Painter,
    range: Range<usize>,
    x_at: impl Fn(usize) -> f32,
    value: impl Fn(usize) -> T,
    style: impl Fn(T) -> (f32, Stroke),
) {
    if range.is_empty() {
        return;
    }
    let mut previous = None;
    let mut start = range.start;
    for end in range.start + 1..=range.end {
        let sample = value(start);
        if end < range.end && value(end) == sample {
            continue;
        }
        let x = x_at(start);
        let (y, stroke) = style(sample);
        if let Some(old_y) = previous {
            painter.line_segment([pos2(x, old_y), pos2(x, y)], stroke);
        }
        painter.hline(x..=x_at(end), y, stroke);
        previous = Some(y);
        start = end;
    }
}

/// Draw samples as polylines, starting a new segment after a missing sample.
/// For N samples and maximum uninterrupted run L, costs O(N) time and O(L)
/// scratch beyond the shapes transferred to the painter.
pub fn paint_samples(
    painter: &Painter,
    samples: impl IntoIterator<Item = Option<Pos2>>,
    stroke: Stroke,
) {
    let paint = |line: Vec<Pos2>| match line.as_slice() {
        [] => {}
        [point] => {
            painter.circle_filled(*point, 2.0, stroke.color);
        }
        _ => {
            painter.add(egui::Shape::line(line, stroke));
        }
    };
    let mut line = Vec::new();
    for sample in samples {
        if let Some(at) = sample {
            line.push(at);
        } else if !line.is_empty() {
            paint(std::mem::take(&mut line));
        }
    }
    paint(line);
}

#[cfg(test)]
mod tests {
    use super::{PlotWindow, Viewport, paint_samples};
    use egui::{Color32, Context, RawInput, Shape, Stroke, pos2};

    #[test]
    fn a_viewport_can_zoom_a_saved_trace_and_follow_its_anchor_again() {
        let mut viewport = Viewport::default();
        let window = PlotWindow::anchored(20, 9, 8, 25);
        assert_eq!(viewport.range(window), 7..15);
        assert!(viewport.pan(window, -4));
        assert_eq!(viewport.range(window), 3..11);
        viewport.set_markers([Some(7), Some(3)]);
        assert_eq!(viewport.cursor_range(20), Some(3..8));
        viewport.zoom(window, true, true);
        assert_eq!(viewport.range(window), 5..9);
        viewport.follow();
        viewport.clear_width_override();
        assert_eq!(viewport.range(window), 7..15);
        assert_eq!(viewport.markers(), [None; 2]);
    }

    #[test]
    fn a_missing_sample_breaks_the_polyline() {
        let context = Context::default();
        let mut output = context.run_ui(RawInput::default(), |ui| {
            paint_samples(
                ui.painter(),
                [
                    Some(pos2(10.0, 10.0)),
                    None,
                    Some(pos2(20.0, 20.0)),
                    Some(pos2(30.0, 20.0)),
                ],
                Stroke::new(1.0, Color32::WHITE),
            );
        });
        output.textures_delta.clear();
        assert!(output.shapes.iter().any(|shape| matches!(
            shape.shape, Shape::Circle(circle) if circle.center == pos2(10.0, 10.0)
        )));
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape, Shape::Path(path) if path.points == [pos2(20.0, 20.0), pos2(30.0, 20.0)]
        )));
    }
}
