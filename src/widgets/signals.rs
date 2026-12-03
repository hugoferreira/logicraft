//! Shared signal rows and measurement tables.

use crate::analog::quantity_parts;
use crate::render::paint::{DIM, MUTED, SURFACE, TEXT, one_line};
use eframe::egui::emath::GuiRounding;
use eframe::egui::{
    Color32, CursorIcon, FontId, Galley, Painter, Rect, Response, Sense, Ui, pos2, vec2,
};
use logicraft_ui::{CONTROL_RADIUS, focus_outline};
use std::sync::Arc;

/// Height of one row in every signal list and measurement table.
pub(crate) const SIGNAL_ROW_HEIGHT: f32 = 25.0;
/// Vertical gap between the sections of a signal list.
pub(crate) const SIGNAL_SECTION_GAP: f32 = 8.0;
const SIGNAL_ROW_GAP: f32 = 2.0;
const SIGNAL_MARKER_WIDTH: f32 = 16.0;
const SIGNAL_ACTION_WIDTH: f32 = 24.0;
const SIGNAL_NAME_SIZE: f32 = 12.5;
const SIGNAL_VALUE_SIZE: f32 = 12.0;
/// Width of the unit column. Fits a prefixed unit such as `kHz`.
const UNIT_WIDTH: f32 = 24.0;
const UNIT_GAP: f32 = 5.0;

/// Lay out signal rows, section headers and measurement tables with the
/// shared row spacing.
pub(crate) fn signal_list<T>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> T) -> T {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = SIGNAL_ROW_GAP;
        contents(ui)
    })
    .inner
}

/// The leading state slot of a signal row.
#[derive(Clone, Copy)]
pub(crate) enum SignalMarker {
    None,
    /// Dot in the colour of a digital level.
    Level(Color32),
    /// Swatch in the colour of a plotted trace.
    Trace(Color32),
}

/// The value column of a signal row.
pub(crate) enum SignalValue<'a> {
    /// A digital value in a tinted badge.
    Level(&'a str, Color32),
    /// An analog reading in the given base unit. `None` shows a dash.
    Quantity(Option<f64>, &'a str),
}

/// One live signal: state marker, name, value and a trailing action slot.
/// Every signal list uses this row, so columns line up between lists.
pub(crate) struct SignalRow<'a> {
    pub name: &'a str,
    pub marker: SignalMarker,
    pub value: SignalValue<'a>,
    /// `Sense::click()` makes the row a button with a hover fill and a focus
    /// outline.
    pub sense: Sense,
}

pub(crate) struct SignalRowResponse {
    pub response: Response,
    /// The trailing action slot. Rows without an action leave it empty.
    pub action: Rect,
}

/// Column positions of a signal row.
pub(crate) struct SignalColumns {
    /// Left edge of the name.
    pub name_left: f32,
    /// Left edge of the unit column. Numbers end `UNIT_GAP` before it.
    pub unit_left: f32,
    /// Right edge of the unit column and of a digital badge.
    pub value_right: f32,
    /// The trailing action slot.
    pub action: Rect,
}

impl SignalColumns {
    pub(crate) fn of(row: Rect) -> Self {
        let action = Rect::from_min_max(
            pos2(row.right() - SIGNAL_ACTION_WIDTH, row.top() + 1.0),
            pos2(row.right(), row.bottom() - 1.0),
        );
        let value_right = action.left() - 6.0;
        Self {
            name_left: row.left() + SIGNAL_MARKER_WIDTH,
            unit_left: value_right - UNIT_WIDTH,
            value_right,
            action,
        }
    }
}

impl SignalRow<'_> {
    pub(crate) fn show(self, ui: &mut Ui) -> SignalRowResponse {
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), SIGNAL_ROW_HEIGHT), self.sense);
        let SignalColumns {
            name_left: left,
            unit_left,
            value_right,
            action,
        } = SignalColumns::of(rect);
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let center = rect.center().y;
        let baseline = row_baseline(&painter, center);
        if self.sense.senses_click() && response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            painter.rect_filled(rect, CONTROL_RADIUS, SURFACE);
        }
        let marker = pos2(rect.left() + 6.0, center);
        match self.marker {
            SignalMarker::None => {}
            SignalMarker::Level(tint) => {
                painter.circle_filled(marker, 3.0, tint);
            }
            SignalMarker::Trace(tint) => {
                painter.rect_filled(Rect::from_center_size(marker, vec2(3.0, 11.0)), 1.0, tint);
            }
        }
        let value_left = match self.value {
            SignalValue::Level(value, tint) => level_badge(
                &painter,
                value_right,
                center,
                baseline,
                value,
                tint,
                rect.width() * 0.6,
            ),
            SignalValue::Quantity(value, unit) => {
                let reading = value.and_then(|value| quantity_parts(value, unit));
                paint_reading(&painter, unit_left, baseline, reading.as_ref())
            }
        };
        paint_name(
            &painter,
            left,
            baseline,
            self.name,
            MUTED,
            value_left - 8.0 - left,
        );
        focus_outline(&painter, rect, &response);
        SignalRowResponse { response, action }
    }
}

fn baseline_offset(galley: &Galley) -> f32 {
    galley.rows.first().map_or(0.0, |row| {
        row.glyphs
            .first()
            .map_or(row.pos.y, |glyph| row.pos.y + glyph.pos.y)
    })
}

/// Center a line in the name font and snap its shared baseline to a physical pixel.
fn row_baseline(painter: &Painter, center: f32) -> f32 {
    let reference = painter.layout_no_wrap(
        "H".into(),
        FontId::proportional(SIGNAL_NAME_SIZE),
        Color32::PLACEHOLDER,
    );
    (center - reference.size().y / 2.0 + baseline_offset(&reference))
        .round_to_pixels(painter.pixels_per_point())
}

fn paint_on_baseline(
    painter: &Painter,
    left: f32,
    baseline: f32,
    galley: Arc<Galley>,
    color: Color32,
) {
    painter.galley(
        pos2(left, baseline - baseline_offset(&galley)),
        galley,
        color,
    );
}

fn paint_name(painter: &Painter, left: f32, baseline: f32, name: &str, color: Color32, width: f32) {
    let galley = one_line(
        painter,
        name,
        FontId::proportional(SIGNAL_NAME_SIZE),
        color,
        width,
    );
    paint_on_baseline(painter, left, baseline, galley, color);
}

/// Paint a digital value badge ending at `right` and return its left edge.
fn level_badge(
    painter: &Painter,
    right: f32,
    center: f32,
    baseline: f32,
    value: &str,
    tint: Color32,
    max_width: f32,
) -> f32 {
    let galley = one_line(
        painter,
        value,
        FontId::monospace(11.5),
        tint,
        max_width - 12.0,
    );
    let width = (galley.size().x + 12.0).max(21.0);
    let rect = Rect::from_min_max(pos2(right - width, center - 9.5), pos2(right, center + 9.5));
    painter.rect_filled(rect, 4.0, tint.gamma_multiply(0.16));
    let left = rect.center().x - galley.size().x / 2.0;
    paint_on_baseline(painter, left, baseline, galley, tint);
    rect.left()
}

/// Paint a number ending `UNIT_GAP` before `unit_left` and its unit starting
/// at `unit_left`. Returns the left edge of the painted text.
fn paint_reading(
    painter: &Painter,
    unit_left: f32,
    baseline: f32,
    reading: Option<&(String, String)>,
) -> f32 {
    let font = FontId::monospace(SIGNAL_VALUE_SIZE);
    let (value, color) = if let Some((number, unit)) = reading {
        let unit = painter.layout_no_wrap(unit.clone(), font.clone(), MUTED);
        paint_on_baseline(painter, unit_left, baseline, unit, MUTED);
        (number.as_str(), TEXT)
    } else {
        ("—", DIM)
    };
    let value = painter.layout_no_wrap(value.into(), font, color);
    let left = unit_left - UNIT_GAP - value.size().x;
    paint_on_baseline(painter, left, baseline, value, color);
    left
}

/// Title of one signal's block in a measurement table.
pub(crate) fn reading_title(ui: &mut Ui, title: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), SIGNAL_ROW_HEIGHT),
        Sense::hover(),
    );
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    paint_name(
        &painter,
        rect.left(),
        row_baseline(&painter, rect.center().y),
        title,
        TEXT,
        rect.width(),
    );
    response
}

/// One measurement table row holding two named readings. Each reading is a
/// number and a unit, or `None` for a dash. Names, numbers and units follow
/// the column rules of [`SignalRow`].
pub(crate) fn reading_row(ui: &mut Ui, readings: [(&str, Option<(String, String)>); 2]) {
    const GAP: f32 = 12.0;
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), SIGNAL_ROW_HEIGHT),
        Sense::hover(),
    );
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let width = (rect.width() - GAP) / 2.0;
    let baseline = row_baseline(&painter, rect.center().y);
    for (index, (name, reading)) in readings.iter().enumerate() {
        let left = rect.left() + (width + GAP) * index as f32;
        let unit_left = left + width - UNIT_WIDTH;
        let value_left = paint_reading(&painter, unit_left, baseline, reading.as_ref());
        paint_name(
            &painter,
            left,
            baseline,
            name,
            MUTED,
            value_left - 6.0 - left,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{SignalMarker, SignalRow, SignalValue, reading_row};
    use eframe::egui::{self, Color32, Context, Pos2, RawInput, Rect, Sense, ViewportId, vec2};

    #[test]
    fn readings_and_badges_share_their_labels_baseline_at_each_scale() {
        for scale in [1.0, 1.25, 2.0] {
            let ctx = Context::default();
            let mut raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(420.0, 200.0))),
                ..Default::default()
            };
            raw.viewports
                .get_mut(&ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(scale);
            let mut output = ctx.run_ui(raw, |ui| {
                reading_row(
                    ui,
                    [
                        ("Frequency", Some(("1.25".into(), "kHz".into()))),
                        ("Period", None),
                    ],
                );
                SignalRow {
                    name: "Voltage",
                    marker: SignalMarker::None,
                    value: SignalValue::Quantity(Some(0.012), "V"),
                    sense: Sense::hover(),
                }
                .show(ui);
                SignalRow {
                    name: "High",
                    marker: SignalMarker::None,
                    value: SignalValue::Level("1", Color32::GREEN),
                    sense: Sense::hover(),
                }
                .show(ui);
            });
            output.textures_delta.clear();
            assert_eq!(output.pixels_per_point, scale);

            let baseline = |label| {
                output
                    .shapes
                    .iter()
                    .find_map(|entry| {
                        let egui::Shape::Text(text) = &entry.shape else {
                            return None;
                        };
                        if text.galley.text() != label {
                            return None;
                        }
                        let row = &text.galley.rows[0];
                        // Epaint snaps the galley origin to a physical pixel.
                        let origin = (text.pos.y * scale).round() / scale;
                        Some(origin + row.pos.y + row.glyphs[0].pos.y)
                    })
                    .unwrap_or_else(|| panic!("missing {label} at {scale}"))
            };
            for labels in [
                &["Frequency", "1.25", "kHz", "Period", "—"][..],
                &["Voltage", "12.00", "mV"],
                &["High", "1"],
            ] {
                let first = baseline(labels[0]);
                for &label in &labels[1..] {
                    assert!(
                        (first - baseline(label)).abs() < 0.001,
                        "{label} at {scale}"
                    );
                }
            }
        }
    }
}
