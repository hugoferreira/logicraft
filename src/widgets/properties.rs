//! Shared inspector and settings fields.

use super::{CONTROL_RADIUS, text};
use crate::analog::{SI_PREFIXES, format_quantity};
use crate::render::paint::{BORDER, DIM, MINT, MINT_BG, MUTED, SURFACE, TEXT, one_line};
use eframe::egui::emath::GuiRounding;
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Margin, Painter, Rect, Response, RichText, Sense,
    Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

fn si_unit(unit: &str) -> Option<(f64, &str)> {
    Some(match unit {
        "mA" => (1e-3, "A"),
        "µF" => (1e-6, "F"),
        "pF" => (1e-12, "F"),
        "mH" => (1e-3, "H"),
        "ms" => (1e-3, "s"),
        "µs" => (1e-6, "s"),
        "nm" => (1e-9, "m"),
        "V/µs" => (1e6, "V/s"),
        "V/ns" => (1e9, "V/s"),
        "lux" => (1.0, "lx"),
        "A" | "V" | "Ω" | "F" | "H" | "Hz" | "W" | "s" | "Ah" | "A/V" | "A/V²" | "V/V" => {
            (1.0, unit)
        }
        _ => return None,
    })
}

fn property_value(value: f64, unit: &str, editing: bool) -> String {
    if editing {
        // Editing uses the field's original unit and round-trippable precision.
        let number = if value != 0.0 && !(0.0001..1e6).contains(&value.abs()) {
            format!("{value:e}")
        } else {
            value.to_string()
        };
        return if unit.is_empty() {
            number
        } else {
            format!("{number} {unit}")
        };
    }
    if let Some((scale, base)) = si_unit(unit) {
        return format_quantity(value * scale, base);
    }
    let value = if value == 0.0 { 0.0 } else { value };
    let formatted = if value != 0.0 && value.abs() < 0.005 {
        format!("{value:.2e}")
    } else {
        format!("{value:.2}")
    };
    if unit.is_empty() {
        formatted
    } else {
        format!("{formatted} {unit}")
    }
}

fn parse_property_value(text: &str, unit: &str) -> Option<f64> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if c == '−' { '-' } else { c })
        .collect();
    let parse = |number: &str| number.parse::<f64>().ok().filter(|value| value.is_finite());
    if let Some(value) = parse(text.strip_suffix(unit).unwrap_or(&text)) {
        return Some(value);
    }
    let (scale, base) = si_unit(unit)?;
    let number = text.strip_suffix(base)?;
    SI_PREFIXES.into_iter().find_map(|(factor, prefix)| {
        let value = parse(number.strip_suffix(prefix)?)? * (factor / scale);
        value.is_finite().then_some(value)
    })
}

/// Height of every property control.
const CONTROL_HEIGHT: f32 = 26.0;
/// Space between a control's left or right border and its content.
pub(crate) const CONTROL_PADDING: f32 = 7.0;
/// Size of text and choices inside a control.
const CONTROL_TEXT: f32 = 12.5;
/// Size of the monospace numbers inside a control.
pub(crate) const CONTROL_NUMBER: f32 = 11.5;
/// Space between the control frame and a segment drawn inside it.
const SEGMENT_INSET: u8 = 3;
const SEGMENT_RADIUS: u8 = CONTROL_RADIUS.saturating_sub(SEGMENT_INSET);
const SEGMENT_TEXT_SIZE: f32 = 11.5;

fn control_stroke(hovered: bool, focused: bool) -> Stroke {
    let color = if focused {
        MINT.gamma_multiply(0.5)
    } else if hovered {
        DIM
    } else {
        BORDER
    };
    Stroke::new(1.0, color)
}

/// The frame shared by every property control.
pub(crate) fn control_frame_shape(rect: Rect, hovered: bool, focused: bool) -> egui::Shape {
    egui::epaint::RectShape::new(
        rect,
        CONTROL_RADIUS,
        SURFACE,
        control_stroke(hovered, focused),
        StrokeKind::Inside,
    )
    .into()
}

fn control_frame(painter: &Painter, rect: Rect, hovered: bool, focused: bool) {
    painter.add(control_frame_shape(rect, hovered, focused));
}

/// Give the egui widgets added to `ui` the control frame, size, padding and
/// fonts. Text fields, combo boxes, drag fields and buttons then draw the
/// same frame as [`control_frame`].
fn control_style(ui: &mut Ui, size: Vec2) {
    let spacing = ui.spacing_mut();
    spacing.interact_size = size;
    spacing.button_padding = vec2(CONTROL_PADDING, 0.0);
    spacing.item_spacing.x = 4.0;
    let style = ui.style_mut();
    style.drag_value_text_style = egui::TextStyle::Monospace;
    style.text_styles.insert(
        egui::TextStyle::Monospace,
        FontId::monospace(CONTROL_NUMBER),
    );
    style
        .text_styles
        .insert(egui::TextStyle::Button, FontId::proportional(CONTROL_TEXT));
    let visuals = &mut style.visuals;
    visuals.text_edit_bg_color = Some(SURFACE);
    visuals.selection.stroke = control_stroke(false, true);
    let widgets = &mut visuals.widgets;
    for (state, hovered, focused) in [
        (&mut widgets.noninteractive, false, false),
        (&mut widgets.inactive, false, false),
        (&mut widgets.hovered, true, false),
        (&mut widgets.active, false, true),
        (&mut widgets.open, false, true),
    ] {
        state.bg_fill = SURFACE;
        state.weak_bg_fill = SURFACE;
        state.bg_stroke = control_stroke(hovered, focused);
        state.corner_radius = CONTROL_RADIUS.into();
        state.expansion = 0.0;
    }
}

/// Where a property row puts its control.
#[derive(Clone, Copy)]
pub(crate) enum Form {
    /// The control takes 45 % of the row at its right edge.
    Inspector,
    /// The title takes a fixed column and the control fills the rest.
    Settings,
}

/// One row of a property form: a title on the left and a control on the
/// right. Every control has the same height, frame and padding, so the rows
/// of a form line up.
#[derive(Clone, Copy)]
pub(crate) struct Property<'a> {
    title: &'a str,
    form: Form,
    hover: &'a str,
    disabled_hover: &'a str,
    enabled: bool,
    placeholder: &'a str,
    clamp: bool,
    step: f64,
}

impl<'a> Property<'a> {
    pub(crate) fn new(form: Form, title: &'a str) -> Self {
        Self {
            title,
            form,
            hover: "",
            disabled_hover: "",
            enabled: true,
            placeholder: "",
            clamp: true,
            step: 1.0,
        }
    }

    pub(crate) fn inspector(title: &'a str) -> Self {
        Self::new(Form::Inspector, title)
    }

    pub(crate) fn settings(title: &'a str) -> Self {
        Self::new(Form::Settings, title)
    }

    /// Text shown when the pointer rests on the control. A quantity control
    /// uses it as the name in its own hover text.
    pub(crate) fn hover(mut self, hover: &'a str) -> Self {
        self.hover = hover;
        self
    }

    /// Text shown when the pointer rests on the control while it is disabled.
    pub(crate) fn disabled_hover(mut self, hover: &'a str) -> Self {
        self.disabled_hover = hover;
        self
    }

    pub(crate) fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Text a choice shows while its value matches none of the options.
    pub(crate) fn placeholder(mut self, placeholder: &'a str) -> Self {
        self.placeholder = placeholder;
        self
    }

    /// Keep a count that is already outside its range until it is edited.
    pub(crate) fn keep_out_of_range(mut self) -> Self {
        self.clamp = false;
        self
    }

    /// Change of a count per dragged point.
    pub(crate) fn step(mut self, step: f64) -> Self {
        self.step = step;
        self
    }

    /// Lay out the row and run `contents` in the control's rectangle. Special
    /// controls use this directly; egui widgets added there get the shared
    /// frame and fill the rectangle.
    pub(crate) fn show<T>(self, ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> T) -> T {
        self.row(ui, Align::Center, |ui, _| contents(ui))
    }

    /// `contents` also receives the rectangle of the title.
    fn row<T>(self, ui: &mut Ui, align: Align, contents: impl FnOnce(&mut Ui, Rect) -> T) -> T {
        let width = ui.available_width();
        let (field_width, gap, font) = match self.form {
            Form::Inspector => ((width * 0.45).clamp(76.0, 110.0), 9.0, 12.5),
            Form::Settings => ((width - 98.0).max(1.0), 7.0, 12.0),
        };
        let color = if self.enabled {
            MUTED
        } else {
            MUTED.gamma_multiply(0.5)
        };
        let title_width = (width - field_width - gap).max(1.0);
        let caption = ui.painter().layout(
            self.title.into(),
            FontId::proportional(font),
            color,
            title_width,
        );
        let (row, _) = ui.allocate_exact_size(
            vec2(width, CONTROL_HEIGHT.max(caption.size().y + 5.0)),
            Sense::hover(),
        );
        ui.painter().galley(
            pos2(row.left(), row.center().y - caption.size().y / 2.0),
            caption,
            color,
        );
        let field = Rect::from_min_size(
            pos2(
                row.right() - field_width,
                row.center().y - CONTROL_HEIGHT * 0.5,
            ),
            vec2(field_width, CONTROL_HEIGHT),
        );
        let mut builder = egui::UiBuilder::new()
            .max_rect(field)
            .layout(Layout::left_to_right(Align::Center).with_main_align(align));
        if matches!(self.form, Form::Settings) {
            builder = builder.id_salt(self.title);
        }
        let mut child = ui.new_child(builder);
        child.set_clip_rect(child.clip_rect().intersect(row));
        if !self.enabled {
            child.disable();
        }
        control_style(&mut child, field.size());
        contents(&mut child, row.with_max_x(field.left() - gap))
    }

    fn describe(self, response: Response, kind: egui::WidgetType) -> Response {
        response.widget_info(|| egui::WidgetInfo::labeled(kind, response.enabled(), self.title));
        self.hint(response)
    }

    fn hint(self, mut response: Response) -> Response {
        if !self.hover.is_empty() {
            response = response.on_hover_text(self.hover);
        }
        self.disabled_hint(response)
    }

    fn disabled_hint(self, response: Response) -> Response {
        if self.disabled_hover.is_empty() {
            response
        } else {
            response.on_disabled_hover_text(self.disabled_hover)
        }
    }

    /// A single line of free text. `hint` shows while the text is empty.
    pub(crate) fn text(self, ui: &mut Ui, value: &mut String, hint: &str) -> Response {
        self.show(ui, |ui| {
            let size = ui.spacing().interact_size;
            let response = ui.add(
                egui::TextEdit::singleline(value)
                    .hint_text(RichText::new(hint).size(CONTROL_TEXT))
                    .font(FontId::proportional(CONTROL_TEXT))
                    .margin(Margin::symmetric(CONTROL_PADDING as i8, 0))
                    .desired_width(size.x - 2.0 * CONTROL_PADDING)
                    .min_size(size)
                    .vertical_align(Align::Center),
            );
            self.describe(response, egui::WidgetType::TextEdit)
        })
    }

    /// One value out of `options`, each given with its display name. Returns
    /// whether the value changed.
    pub(crate) fn choice<T: Copy + PartialEq, S: AsRef<str>>(
        self,
        ui: &mut Ui,
        value: &mut T,
        options: impl IntoIterator<Item = (T, S)>,
    ) -> bool {
        let options: Vec<_> = options.into_iter().collect();
        let before = *value;
        let selected = options
            .iter()
            .find(|(option, _)| *option == before)
            .map_or(self.placeholder, |(_, name)| name.as_ref());
        self.enabled(self.enabled && !options.is_empty())
            .menu(ui, selected, |ui| {
                for (option, name) in &options {
                    ui.selectable_value(value, *option, name.as_ref());
                }
            });
        *value != before
    }

    /// A combo box showing `selected` whose menu is built by `contents`.
    pub(crate) fn menu(self, ui: &mut Ui, selected: &str, contents: impl FnOnce(&mut Ui)) {
        self.show(ui, |ui| {
            let response = combo(ui, self.title, selected, contents);
            self.describe(response, egui::WidgetType::ComboBox);
        });
    }

    /// A switch that fills the control and names its state. Clicking the
    /// title also flips it.
    pub(crate) fn toggle(self, ui: &mut Ui, value: &mut bool) -> bool {
        self.row(ui, Align::Center, |ui, title| {
            let (id, rect) = ui.allocate_space(ui.spacing().interact_size);
            let response = ui
                .interact(rect.union(title), id, Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let changed = response.clicked();
            if changed {
                *value = !*value;
            }
            let on = *value;
            let painter = ui.painter();
            control_frame(painter, rect, response.hovered(), response.has_focus());
            let (off_half, on_half) = rect.split_left_right_at_fraction(0.5);
            let (thumb, title, state) = if on {
                (on_half, "On", Segment::Selected)
            } else {
                (off_half, "Off", Segment::Neutral)
            };
            paint_segment(
                painter,
                thumb.shrink(f32::from(SEGMENT_INSET)),
                title,
                state,
                false,
                Align2::CENTER_CENTER,
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Checkbox,
                    response.enabled(),
                    on,
                    self.title,
                )
            });
            self.hint(response);
            changed
        })
    }

    /// A physical quantity in `unit`. Dragging adjusts it by `speed` per
    /// point. Typed values accept SI prefixes and use `unit` when none is
    /// given.
    pub(crate) fn quantity(
        self,
        ui: &mut Ui,
        value: &mut f64,
        unit: &str,
        range: std::ops::RangeInclusive<f64>,
        speed: f64,
    ) -> Response {
        let name = if self.hover.is_empty() {
            self.title
        } else {
            self.hover
        };
        self.row(ui, Align::Max, |ui, _| {
            let editing = ui.memory(|memory| memory.has_focus(ui.next_auto_id()));
            let response = ui.add(
                egui::DragValue::new(value)
                    .range(range)
                    .speed(speed)
                    .custom_formatter(move |value, _| property_value(value, unit, editing))
                    .custom_parser(move |text| parse_property_value(text, unit)),
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::DragValue, response.enabled(), name)
            });
            let hint = if unit.is_empty() {
                "Drag to adjust or click to type a value.".into()
            } else {
                format!("Drag to adjust or click to type a value. With no unit, uses {unit}.")
            };
            self.disabled_hint(response.on_hover_text(format!("{name}\n{hint}")))
        })
    }

    /// A whole number. `unit` follows the number and includes its leading
    /// space where one is wanted.
    pub(crate) fn count<N: egui::emath::Numeric>(
        self,
        ui: &mut Ui,
        value: &mut N,
        range: std::ops::RangeInclusive<N>,
        unit: &str,
    ) -> Response {
        self.row(ui, Align::Max, |ui, _| {
            let mut field = egui::DragValue::new(value)
                .range(range)
                .speed(self.step)
                .fixed_decimals(0)
                .clamp_existing_to_range(self.clamp);
            if !unit.is_empty() {
                let unit = RichText::new(unit).text_style(ui.style().drag_value_text_style.clone());
                field = field.suffix(unit);
            }
            let response = ui.add(field);
            self.describe(response, egui::WidgetType::DragValue)
        })
    }

    /// One of a few options, all visible at once.
    pub(crate) fn segments<T: Copy + PartialEq>(
        self,
        ui: &mut Ui,
        value: &mut T,
        options: &[(T, &str, &str)],
    ) -> bool {
        self.show(ui, |ui| segments(ui, value, options))
    }

    /// A button that fills the control.
    pub(crate) fn button(self, ui: &mut Ui, text: &str) -> Response {
        self.show(ui, |ui| {
            let response = ui.add(
                egui::Button::new(text)
                    .truncate()
                    .min_size(ui.spacing().interact_size),
            );
            self.hint(response)
        })
    }

    /// A computed value that cannot be edited. It has no frame, ends where the
    /// content of a control ends, and takes the width the title leaves.
    pub(crate) fn value(self, ui: &mut Ui, value: &str, color: Color32) -> Response {
        ui.horizontal(|ui| {
            ui.set_min_height(CONTROL_HEIGHT);
            text(ui, self.title, 12.5, MUTED);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(CONTROL_PADDING);
                let response = ui.add(
                    egui::Label::new(
                        RichText::new(value)
                            .monospace()
                            .size(CONTROL_NUMBER)
                            .color(color),
                    )
                    .wrap()
                    .selectable(true),
                );
                self.hint(response)
            })
            .inner
        })
        .inner
    }
}

/// Draw a multiline editor with the same frame and horizontal inset as a property field.
pub(crate) fn multiline(ui: &mut Ui, editor: egui::TextEdit<'_>) -> Response {
    ui.scope(|ui| {
        control_style(ui, vec2(ui.available_width().max(1.0), CONTROL_HEIGHT));
        ui.add(editor.margin(Margin::symmetric(CONTROL_PADDING as i8, 4)))
    })
    .inner
}

fn combo(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    selected: &str,
    contents: impl FnOnce(&mut Ui),
) -> Response {
    egui::ComboBox::from_id_salt(id)
        .width(ui.available_width().max(1.0))
        .truncate()
        .selected_text(selected)
        .show_ui(ui, contents)
        .response
}

/// A combo box without a title that fills the available width. `contents`
/// builds its menu.
pub(crate) fn menu_field(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    selected: &str,
    contents: impl FnOnce(&mut Ui),
) -> Response {
    ui.scope(|ui| {
        control_style(ui, vec2(ui.available_width(), CONTROL_HEIGHT));
        combo(ui, id, selected, contents)
    })
    .inner
}

#[derive(Clone, Copy, PartialEq)]
enum Segment {
    /// The chosen option.
    Selected,
    /// The thumb of a switch that is off.
    Neutral,
    Idle,
}

fn paint_segment(
    painter: &Painter,
    rect: Rect,
    title: &str,
    state: Segment,
    emphasis: bool,
    align: Align2,
) {
    let (fill, outline, color) = match state {
        Segment::Selected if emphasis => (MINT_BG.lerp_to_gamma(MINT, 0.14), MINT, MINT),
        Segment::Selected => (MINT_BG, MINT.gamma_multiply(0.45), MINT),
        Segment::Neutral => (BORDER, BORDER, MUTED),
        Segment::Idle if emphasis => (BORDER.gamma_multiply(0.6), Color32::TRANSPARENT, TEXT),
        Segment::Idle => (Color32::TRANSPARENT, Color32::TRANSPARENT, MUTED),
    };
    painter.rect(
        rect,
        SEGMENT_RADIUS,
        fill,
        Stroke::new(1.0, outline),
        StrokeKind::Inside,
    );
    let text_rect = if align == Align2::LEFT_CENTER {
        rect.shrink2(vec2(CONTROL_PADDING.min(rect.width() / 2.0), 0.0))
    } else {
        rect
    };
    let galley = one_line(
        painter,
        title,
        FontId::proportional(SEGMENT_TEXT_SIZE),
        color,
        text_rect.width(),
    );
    let position = align.align_size_within_rect(galley.size(), text_rect).min;
    painter.galley(position, galley, color);
}

/// A control holding one segment per option, with the chosen one filled.
/// Each option is `(value, title, hover text)`. Returns whether the value
/// changed.
/// Per draw: O(n + L) time and auxiliary space for n options and L label characters.
pub(crate) fn segments<T: Copy + PartialEq>(
    ui: &mut Ui,
    value: &mut T,
    options: &[(T, &str, &str)],
) -> bool {
    if options.is_empty() {
        return false;
    }
    let (strip, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), CONTROL_HEIGHT), Sense::hover());
    control_frame(ui.painter(), strip, false, false);
    let inner = strip.shrink(f32::from(SEGMENT_INSET));
    if !inner.is_positive() {
        return false;
    }
    let equal_width = inner.width() / options.len() as f32;
    let label_widths: Vec<_> = options
        .iter()
        .map(|&(_, title, _)| {
            ui.painter()
                .layout_no_wrap(
                    title.to_owned(),
                    FontId::proportional(SEGMENT_TEXT_SIZE),
                    TEXT,
                )
                .size()
                .x
                + 6.0
        })
        .collect();
    let equal = label_widths.iter().all(|&width| width <= equal_width);
    let total: f32 = label_widths.iter().sum();
    let scale = (inner.width() / total).min(1.0);
    let extra = (inner.width() - total).max(0.0) / options.len() as f32;
    let mut left = inner.left();
    let rects = label_widths.into_iter().map(|label_width| {
        let width = if equal {
            equal_width
        } else {
            label_width * scale + extra
        };
        let right = left + width;
        let rect =
            Rect::from_min_max(pos2(left, inner.top()), pos2(right, inner.bottom())).round_ui();
        left = right;
        rect
    });
    segment_choices(ui, response.id, value, options, rects, Align2::CENTER_CENTER)
}

/// Stack long choices in one frame, with full-width hit areas and leading labels.
/// Per draw: O(n + L) time and auxiliary space for n options and L label characters.
pub(crate) fn vertical_segments<T: Copy + PartialEq>(
    ui: &mut Ui,
    value: &mut T,
    options: &[(T, &str, &str)],
) -> bool {
    const ROW_HEIGHT: f32 = 24.0;
    const ROW_GAP: f32 = 2.0;
    if options.is_empty() {
        return false;
    }
    let inset = f32::from(SEGMENT_INSET);
    let height =
        2.0 * inset + ROW_HEIGHT * options.len() as f32 + ROW_GAP * (options.len() - 1) as f32;
    let (strip, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    control_frame(ui.painter(), strip, false, false);
    let inner = strip.shrink(inset);
    if !inner.is_positive() {
        return false;
    }
    let rects = (0..options.len()).map(|index| {
        let top = inner.top() + index as f32 * (ROW_HEIGHT + ROW_GAP);
        Rect::from_min_size(pos2(inner.left(), top), vec2(inner.width(), ROW_HEIGHT)).round_ui()
    });
    segment_choices(ui, response.id, value, options, rects, Align2::LEFT_CENTER)
}

// O(n + L) time and auxiliary space for n responses and L label characters.
fn segment_choices<T: Copy + PartialEq>(
    ui: &Ui,
    id: egui::Id,
    value: &mut T,
    options: &[(T, &str, &str)],
    rects: impl Iterator<Item = Rect>,
    align: Align2,
) -> bool {
    let before = *value;
    let responses: Vec<_> = rects
        .enumerate()
        .map(|(index, rect)| {
            ui.interact(rect, id.with(index), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
        })
        .collect();
    if let Some(index) = responses.iter().position(Response::clicked) {
        *value = options[index].0;
    }
    for (segment, &(option, title, hint)) in responses.into_iter().zip(options) {
        let rect = segment.rect;
        let selected = *value == option;
        paint_segment(
            ui.painter(),
            rect,
            title,
            if selected {
                Segment::Selected
            } else {
                Segment::Idle
            },
            segment.hovered(),
            align,
        );
        if segment.has_focus() {
            ui.painter().rect_stroke(
                rect,
                SEGMENT_RADIUS,
                Stroke::new(1.0, MINT),
                StrokeKind::Inside,
            );
        }
        segment.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::RadioButton,
                segment.enabled(),
                selected,
                title,
            )
        });
        if !hint.is_empty() {
            segment.on_hover_text(hint);
        }
    }
    *value != before
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::inspector_card;
    use eframe::egui::{Context, Pos2};

    #[test]
    fn text_choice_switch_and_quantity_controls_share_edges_and_height() {
        let ctx = Context::default();
        let mut label = String::new();
        let mut side = 1_u8;
        let mut shown = false;
        let mut resistance = 1e6;
        let mut frames = Vec::new();
        for _ in 0..2 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(240.0, 200.0))),
                    ..Default::default()
                },
                |ui| {
                    inspector_card(ui, |ui| {
                        Property::inspector("Label").text(ui, &mut label, "Optional");
                        Property::inspector("Caption").choice(
                            ui,
                            &mut side,
                            [(0, "Automatic"), (1, "Above")],
                        );
                        Property::inspector("Value in caption").toggle(ui, &mut shown);
                        Property::inspector("Resistance").quantity(
                            ui,
                            &mut resistance,
                            "Ω",
                            0.0..=1e9,
                            1.0,
                        );
                    });
                },
            );
            output.textures_delta.clear();
            frames = output
                .shapes
                .iter()
                .filter_map(|entry| match &entry.shape {
                    egui::Shape::Rect(shape) if shape.fill == SURFACE => Some(shape.rect),
                    _ => None,
                })
                .collect();
            for value in ["Optional", "Above", "Off", "1.00 MΩ"] {
                assert!(
                    output.shapes.iter().any(|entry| matches!(
                        &entry.shape,
                        egui::Shape::Text(text) if text.galley.text() == value
                    )),
                    "missing {value}"
                );
            }
        }
        assert_eq!(frames.len(), 4, "{frames:?}");
        let first = frames[0];
        for (index, frame) in frames.iter().enumerate() {
            assert!((frame.left() - first.left()).abs() < 0.01, "{frames:?}");
            assert!((frame.right() - first.right()).abs() < 0.01, "{frames:?}");
            assert!((frame.height() - CONTROL_HEIGHT).abs() < 0.01, "{frames:?}");
            if index > 0 {
                let gap = frame.top() - frames[index - 1].bottom();
                assert!((gap - 5.0).abs() < 0.01, "{frames:?}");
            }
        }
    }

    #[test]
    fn count_suffix_shares_the_digits_baseline() {
        for scale in [1.0, 1.25, 2.0] {
            let ctx = Context::default();
            let mut raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(240.0, 80.0))),
                ..Default::default()
            };
            raw.viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(scale);
            let mut bits = 8;
            let mut output = ctx.run_ui(raw, |ui| {
                Property::inspector("Width").count(ui, &mut bits, 1..=64, " bits");
            });
            output.textures_delta.clear();
            assert_eq!(output.pixels_per_point, scale);
            let baseline = |label: &str| {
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
                        let origin = (text.pos.y * scale).round() / scale;
                        Some(origin + row.pos.y + row.glyphs[0].pos.y)
                    })
                    .unwrap_or_else(|| panic!("missing {label:?} at {scale}"))
            };
            assert!(
                (baseline("8") - baseline(" bits")).abs() < 0.001,
                "at {scale}"
            );
        }
    }

    #[test]
    fn toggle_has_one_keyboard_focus_stop() {
        let ctx = Context::default();
        let mut enabled = true;
        for expected in [None, Some("Enabled"), Some("Next")] {
            let events = expected.map_or_else(Vec::new, |_| {
                [true, false]
                    .into_iter()
                    .map(|pressed| egui::Event::Key {
                        key: egui::Key::Tab,
                        physical_key: Some(egui::Key::Tab),
                        pressed,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    })
                    .collect()
            });
            let mut output = ctx.run_ui(
                egui::RawInput {
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    Property::inspector("Enabled").toggle(ui, &mut enabled);
                    let _ = ui.button("Next");
                },
            );
            output.textures_delta.clear();
            let focus = output
                .platform_output
                .events
                .iter()
                .find_map(|event| match event {
                    egui::output::OutputEvent::FocusGained(info) => info.label.as_deref(),
                    _ => None,
                });
            assert_eq!(focus, expected);
        }
    }

    #[test]
    fn quantity_fields_keep_si_display_and_exact_edit_values() {
        assert_eq!(property_value(0.0, "mA", false), "0.00 A");
        assert_eq!(property_value(0.35, "mA", false), "350.00 µA");
        assert_eq!(property_value(200_000.0, "V/V", false), "200.00 kV/V");
        assert_eq!(parse_property_value("200.00 kV/V", "V/V"), Some(200_000.0));
        assert_eq!(parse_property_value("500.00 kV/s", "V/µs"), Some(0.5));
        assert_eq!(parse_property_value("0.50 V/µs", "V/µs"), Some(0.5));
        assert_eq!(parse_property_value("500.00 kW", "V/µs"), None);
        let saturation = 1.7143528192808883e-7;
        assert_eq!(property_value(saturation, "A", false), "171.44 nA");
        assert_eq!(
            parse_property_value(&property_value(saturation, "A", true), "A"),
            Some(saturation)
        );
    }
}
