//! Shared layout and controls for configurable component models.
use crate::widgets::QuantityProperty as _;
use super::{
    Align, Align2, BG, BORDER, FontId, Layout, MUTED, Painter, Rect, Response, RichText, Sense,
    Stroke, TEXT, Ui, egui, format_quantity, pos2, section, vec2,
};
use crate::widgets::{Property, inspector_card};

pub(super) fn effects(ui: &mut Ui, any_enabled: bool, contents: impl FnOnce(&mut Ui, bool)) {
    ui.add_space(6.0);
    let disable = ui
        .horizontal(|ui| {
            section(ui, "MODEL EFFECTS");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                any_enabled
                    && ui
                        .small_button("Disable all")
                        .on_hover_text("Disable all effects")
                        .clicked()
            })
            .inner
        })
        .inner;
    inspector_card(ui, |ui| contents(ui, disable));
}

pub(super) struct EffectRow {
    pub enabled: bool,
    details: egui::collapsing_header::CollapsingState,
}

pub(super) fn effect_row(ui: &mut Ui, label: &str, mut enabled: bool, open: bool) -> EffectRow {
    let id = ui.make_persistent_id(label);
    let mut details =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, open);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let (title, actions) = row.split_left_right_at_x((row.right() - 46.0).max(row.left()));
    let name = ui
        .new_child(
            egui::UiBuilder::new()
                .max_rect(title)
                .layout(Layout::left_to_right(Align::Center)),
        )
        .add(
            egui::Label::new(RichText::new(label).size(12.5))
                .truncate()
                .sense(Sense::click()),
        )
        .on_hover_text(label);
    let mut controls = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(actions)
            .layout(Layout::right_to_left(Align::Center)),
    );
    controls.spacing_mut().item_spacing.x = 0.0;
    controls.spacing_mut().indent = 20.0;
    let tick = controls.checkbox(&mut enabled, "").on_hover_text(label);
    if name.clicked() {
        enabled = !enabled;
    }
    tick.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), enabled, label)
    });
    let details_label = format!("{label} parameters");
    let disclosure = details
        .show_toggle_button(&mut controls, egui::collapsing_header::paint_default_icon)
        .on_hover_text(&details_label);
    disclosure.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            ui.is_enabled(),
            details.is_open(),
            details_label.as_str(),
        )
    });
    EffectRow { enabled, details }
}

impl EffectRow {
    pub(super) fn parameters(mut self, ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
        self.details.show_body_unindented(ui, |ui| {
            if !self.enabled {
                ui.disable();
            }
            contents(ui);
        });
    }
}

pub(super) fn field(
    ui: &mut Ui,
    caption: &str,
    unit: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
) -> bool {
    let speed = if *value == 0.0 {
        0.01
    } else {
        value.abs() * 0.01
    };
    Property::inspector(caption)
        .quantity(ui, value, unit, range, speed)
        .changed()
}

pub(super) fn curves(ui: &mut Ui, reveal: bool, contents: impl FnOnce(&mut Ui)) -> bool {
    ui.add_space(6.0);
    disclosure_section(ui, "Characteristic curves", true, reveal, contents)
}

pub(super) fn plot_conditions(ui: &mut Ui, reveal: bool, contents: impl FnOnce(&mut Ui)) {
    disclosure_section(ui, "Plot conditions", false, reveal, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        contents(ui);
    });
}

fn disclosure_section(
    ui: &mut Ui,
    title: &str,
    default_open: bool,
    reveal: bool,
    contents: impl FnOnce(&mut Ui),
) -> bool {
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        ui.make_persistent_id(title),
        default_open,
    );
    if reveal {
        state.set_open(true);
    }
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::hover());
    let (name, button) = row.split_left_right_at_x((row.right() - 22.0).max(row.left()));
    let mut name_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(name)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let caption = if default_open {
        RichText::new(title).size(12.5).strong()
    } else {
        RichText::new(title).size(12.0).color(MUTED)
    };
    let heading = name_ui.add(egui::Label::new(caption).sense(Sense::click()));
    if heading.clicked() {
        state.toggle(ui);
    }
    if reveal && default_open {
        heading.scroll_to_me(Some(Align::TOP));
    }
    let mut button_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(button)
            .layout(Layout::right_to_left(Align::Center)),
    );
    button_ui.spacing_mut().indent = 22.0;
    let response =
        state.show_toggle_button(&mut button_ui, egui::collapsing_header::paint_default_icon);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            ui.is_enabled(),
            state.is_open(),
            title,
        )
    });
    state.show_body_unindented(ui, contents).is_some()
}

pub(super) fn tick_label(value: f64, unit: &str) -> String {
    let mut label = format_quantity(value, unit);
    label.truncate(label.trim_end().len());
    label
}

pub(super) struct PlotFrame {
    pub area: Rect,
    pub response: Response,
    painter: Painter,
}

impl PlotFrame {
    pub(super) fn new(
        ui: &mut Ui,
        name: &str,
        [x_label, y_label]: [&str; 2],
        y_ticks: [String; 3],
    ) -> Option<Self> {
        let (bounds, response) =
            ui.allocate_exact_size(vec2(ui.available_width().max(1.0), 156.0), Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, name));
        let painter = ui.painter_at(bounds);
        painter.rect_filled(bounds, 5.0, BG);
        let font = FontId::proportional(10.0);
        let y_ticks = y_ticks.map(|label| painter.layout_no_wrap(label, font.clone(), MUTED));
        let widest = y_ticks
            .iter()
            .map(|label| label.size().x)
            .fold(0.0_f32, f32::max);
        let gutter = (widest + 8.0).max(37.0);
        let area = Rect::from_min_max(
            bounds.left_top() + vec2(gutter, 24.0),
            bounds.right_bottom() - vec2(8.0, 35.0),
        );
        if !area.is_positive() {
            return None;
        }
        for (index, label) in y_ticks.into_iter().enumerate() {
            let y = area.bottom() - area.height() * index as f32 * 0.5;
            painter.hline(area.x_range(), y, Stroke::new(1.0, BORDER));
            painter.galley(
                pos2(area.left() - 4.0 - label.size().x, y - label.size().y / 2.0),
                label,
                MUTED,
            );
        }
        let font = FontId::proportional(11.0);
        painter.text(
            bounds.left_top() + vec2(8.0, 4.0),
            Align2::LEFT_TOP,
            y_label,
            font.clone(),
            TEXT,
        );
        painter.text(
            bounds.center_bottom() - vec2(0.0, 4.0),
            Align2::CENTER_BOTTOM,
            x_label,
            font,
            TEXT,
        );
        Some(Self {
            area,
            response,
            painter,
        })
    }

    pub(super) fn x_ticks(&self, ticks: [(f32, String); 3]) {
        let font = FontId::proportional(10.0);
        let labels = ticks.map(|(fraction, label)| {
            let x = self.area.left() + self.area.width() * fraction;
            (x, self.painter.layout_no_wrap(label, font.clone(), MUTED))
        });
        let left = labels[0].0 + labels[0].1.size().x;
        let right = labels[2].0 - labels[2].1.size().x;
        for (index, (x, label)) in labels.into_iter().enumerate() {
            self.painter
                .vline(x, self.area.y_range(), Stroke::new(1.0, BORDER));
            let width = label.size().x;
            let start = x - [0.0, 0.5, 1.0][index] * width;
            if index != 1 || (start >= left + 4.0 && start + width <= right - 4.0) {
                self.painter
                    .galley(pos2(start, self.area.bottom() + 3.0), label, MUTED);
            }
        }
    }

    pub(super) fn plot_painter(&self) -> Painter {
        self.painter.with_clip_rect(self.area.expand(2.0))
    }
}
