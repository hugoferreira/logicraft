//! Shared editor widgets and layouts.
pub(crate) mod analysis_toolbar;
mod properties;
mod signals;

#[cfg(test)]
pub(crate) use signals::SignalColumns;

pub(crate) use properties::{
    CONTROL_NUMBER, CONTROL_PADDING, Form, Property, control_frame_shape, menu_field, multiline,
    segments, vertical_segments,
};
pub(crate) use signals::{
    SIGNAL_ROW_HEIGHT, SIGNAL_SECTION_GAP, SignalMarker, SignalRow, SignalValue, reading_row,
    reading_title, signal_list,
};

use crate::render::paint::{
    self as paint, BG, BORDER, DIM, Icon, MINT, MINT_BG, MUTED, ORANGE, PANEL, SURFACE, TEXT, icon,
    label,
};
use eframe::egui::{
    self, Align, Align2, Color32, Context, FontId, Frame, Id, Layout, Margin, Painter, Pos2, Rect,
    Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

/// Outer corner radius of a Logicraft control, in points.
pub(crate) const CONTROL_RADIUS: u8 = 6;
const CARD_RADIUS: u8 = 6;

pub(crate) fn visible_rows(
    ui: &mut Ui,
    height: f32,
    count: usize,
    mut draw: impl FnMut(&mut Ui, usize),
) {
    let top = ui.cursor().top();
    let spacing = ui.spacing().item_spacing.y;
    let stride = height + spacing;
    let visible = clipped_rows(ui.clip_rect(), top, stride, count);
    let skip = |ui: &mut Ui, rows| {
        if rows > 0 {
            ui.allocate_space(vec2(0.0, stride * rows as f32 - spacing));
            ui.skip_ahead_auto_ids(rows - 1);
        }
    };
    skip(ui, visible.start);
    let after = count - visible.end;
    for row in visible {
        draw(ui, row);
    }
    skip(ui, after);
}

/// Render clipped rows inside an already scrolling panel.
pub(crate) fn panel_rows(
    ui: &mut Ui,
    id: &'static str,
    count: usize,
    height: f32,
    mut draw: impl FnMut(&mut Ui, usize),
) {
    let spacing = ui.spacing().item_spacing.y;
    let step = height + spacing;
    let total = (count as f32 * step - spacing).max(0.0);
    let (block, _) = ui.allocate_exact_size(vec2(ui.available_width(), total), Sense::hover());
    let clip = ui.clip_rect().intersect(block);
    if clip.is_negative() || count == 0 {
        return;
    }
    let visible = clipped_rows(clip, block.top(), step, count);
    let bounds = Rect::from_min_max(
        pos2(block.left(), block.top() + visible.start as f32 * step),
        pos2(block.right(), block.bottom()),
    );
    let mut rows = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(bounds));
    for index in visible {
        rows.push_id(index, |ui| draw(ui, index));
    }
}

fn clipped_rows(clip: Rect, top: f32, stride: f32, count: usize) -> std::ops::Range<usize> {
    let first = (((clip.top() - top) / stride).floor() as usize).min(count);
    let end = (((clip.bottom() - top) / stride).ceil() as usize).clamp(first, count);
    first..end
}

pub(crate) const TAB_HEIGHT: f32 = 30.0;

pub(crate) struct TabFace<'a> {
    pub title: &'a str,
    pub active: bool,
    pub subcircuit: bool,
    pub symbol: Option<Icon>,
}

pub(crate) struct TabResponse {
    pub body: Response,
    pub close_clicked: bool,
    pub hot: bool,
}

impl TabFace<'_> {
    // O(L) time and space for a title with L characters.
    pub(crate) fn show(self, ui: &Ui, rect: Rect, id: Id, closable: bool) -> TabResponse {
        let close_rect =
            Rect::from_center_size(rect.right_center() - vec2(14.0, 0.0), vec2(22.0, 24.0));
        let main = if closable {
            Rect::from_min_max(rect.min, pos2(close_rect.left(), rect.bottom()))
        } else {
            rect
        };
        let body = ui
            .interact(main, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let close = closable.then(|| {
            ui.interact(close_rect, id.with("close"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
        });
        let active = self.active;
        let hot = self.paint(ui, rect, &body, close.as_ref());
        let close_clicked = close.is_some_and(|response| {
            let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
            if active || hot {
                if response.hovered() {
                    painter.rect_filled(
                        close_rect.shrink(2.0),
                        CONTROL_RADIUS.saturating_sub(2),
                        BORDER,
                    );
                }
                let center = close_rect.center();
                for diagonal in [vec2(3.0, 3.0), vec2(3.0, -3.0)] {
                    painter.line_segment(
                        [center - diagonal, center + diagonal],
                        Stroke::new(1.3, MUTED),
                    );
                }
            }
            focus_outline(&painter, close_rect, &response);
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    response.enabled(),
                    "Close view",
                )
            });
            response.on_hover_text("Close view").clicked() || body.middle_clicked()
        });
        TabResponse {
            body,
            close_clicked,
            hot,
        }
    }

    // O(L) time and space for the layout of a title with L characters.
    fn paint(self, ui: &Ui, rect: Rect, body: &Response, close: Option<&Response>) -> bool {
        let hot = body.hovered()
            || body.has_focus()
            || close.is_some_and(|close| close.hovered() || close.has_focus());
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        let surface = rect.shrink2(vec2(1.5, 1.0));
        if surface.is_positive() && (self.active || hot) {
            let fill = match (self.active, self.subcircuit) {
                (true, true) => MINT_BG,
                (true, false) => SURFACE,
                _ => BG,
            };
            painter.rect_filled(surface, CONTROL_RADIUS, fill);
        }
        if self.active && surface.width() > 14.0 {
            painter.hline(
                (surface.left() + 7.0)..=(surface.right() - 7.0),
                surface.bottom() - 1.0,
                Stroke::new(2.0, MINT),
            );
        }
        let mut start = rect.left_center() + vec2(10.0, 0.0);
        let tint = if self.active { TEXT } else { MUTED };
        if let Some(symbol) = self.symbol
            && body.rect.width() >= 32.0
        {
            let icon_tint = if self.subcircuit { MINT } else { tint };
            icon(&painter, start + vec2(7.0, 0.0), 14.0, icon_tint, symbol);
            start.x += 20.0;
        }
        let width = body.rect.right() - start.x - 7.0;
        if width > 0.0 {
            let layout = paint::one_line(
                &painter,
                self.title,
                FontId::proportional(12.5),
                tint,
                width,
            );
            let position = Align2::LEFT_CENTER.anchor_size(start, layout.size()).min;
            painter.galley(position, layout, tint);
        }
        body.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                body.enabled(),
                self.active,
                self.title,
            )
        });
        focus_outline(&painter, surface.intersect(body.rect), body);
        hot
    }
}

/// Fit equally sized tabs before moving the excess into the menu.
/// Inspired by Craft UI's tab fitting policy for keeping the selected tab visible.
pub(crate) struct TabStrip {
    pub width: f32,
    pub visible: usize,
    pub hidden: usize,
    promoted: Option<usize>,
}

impl TabStrip {
    pub(crate) fn fit(count: usize, active: usize, available: f32, overflow_space: f32) -> Self {
        const PREFERRED_WIDTH: f32 = 126.0;
        const MIN_WIDTH: f32 = 92.0;
        let available = available.max(0.0);
        if count == 0 {
            return Self {
                width: 0.0,
                visible: 0,
                hidden: 0,
                promoted: None,
            };
        }
        let overflow = count > 1 && available < count as f32 * MIN_WIDTH;
        let budget = if overflow {
            (available - overflow_space).max(0.0)
        } else {
            available
        };
        let visible = if overflow {
            ((budget / MIN_WIDTH) as usize).clamp(1, count)
        } else {
            count
        };
        Self {
            width: (budget / visible as f32).min(PREFERRED_WIDTH),
            visible,
            hidden: count - visible,
            promoted: (active >= visible && active < count).then_some(active),
        }
    }

    pub(crate) fn visible_index(&self, slot: usize) -> usize {
        if slot + 1 == self.visible {
            self.promoted.unwrap_or(slot)
        } else {
            slot
        }
    }

    pub(crate) fn hidden_index(&self, row: usize) -> usize {
        if let Some(active) = self.promoted {
            let index = self.visible - 1 + row;
            index + usize::from(index >= active)
        } else {
            self.visible + row
        }
    }
}

pub(crate) fn panel_frame(fill: Color32, x: i8, y: i8) -> Frame {
    Frame::NONE
        .fill(fill)
        .inner_margin(Margin::symmetric(x, y))
        .stroke(Stroke::NONE)
}

pub(crate) fn text(ui: &mut Ui, value: impl Into<String>, size: f32, color: Color32) {
    ui.label(RichText::new(value).size(size).color(color));
}

/// A note under the row of a form that it explains.
pub(crate) fn hint(ui: &mut Ui, value: impl Into<String>) {
    text(ui, value, 11.5, MUTED);
}

/// A problem with a value of a form or with the selected item.
pub(crate) fn warning(ui: &mut Ui, value: impl Into<String>) {
    text(ui, value, 11.5, ORANGE);
}

pub(crate) fn section(ui: &mut Ui, value: &str) {
    ui.label(
        RichText::new(value)
            .size(10.5)
            .monospace()
            .strong()
            .color(MUTED),
    );
}

pub(crate) fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, 24.0), Sense::hover());
    ui.painter()
        .vline(rect.center().x, rect.y_range(), Stroke::new(1.0, BORDER));
}

pub(crate) fn focus_outline(painter: &Painter, rect: Rect, response: &Response) {
    focus_outline_with_color(painter, rect, response, MINT);
}

fn focus_outline_with_color(painter: &Painter, rect: Rect, response: &Response, color: Color32) {
    if response.enabled() && response.has_focus() && rect.width() > 4.0 && rect.height() > 4.0 {
        painter.rect_stroke(
            rect.shrink(1.0),
            CONTROL_RADIUS.saturating_sub(1),
            Stroke::new(1.0, color),
            StrokeKind::Inside,
        );
    }
}

pub(crate) fn bar_button(
    ui: &mut Ui,
    symbol: Icon,
    title: &str,
    width: f32,
    selected: bool,
    enabled: bool,
    tip: &str,
) -> Response {
    bar_button_sized(ui, symbol, title, vec2(width, 33.0), selected, enabled, tip)
}

pub(crate) fn bar_button_sized(
    ui: &mut Ui,
    symbol: Icon,
    title: &str,
    size: Vec2,
    selected: bool,
    enabled: bool,
    tip: &str,
) -> Response {
    let style = if selected {
        BarButtonStyle::Selected
    } else {
        BarButtonStyle::Plain
    };
    styled_bar_button(ui, symbol, title, size, style, enabled, tip)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BarButtonStyle {
    Plain,
    Selected,
    Warning,
}

// O(L) time and space for laying out a title of L characters.
pub(crate) fn styled_bar_button(
    ui: &mut Ui,
    symbol: Icon,
    title: &str,
    size: Vec2,
    style: BarButtonStyle,
    enabled: bool,
    tip: &str,
) -> Response {
    let enabled = enabled && ui.is_enabled();
    let (rect, response) = ui.allocate_exact_size(
        size,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let p = ui.painter();
    let accent = match style {
        BarButtonStyle::Selected => Some((MINT, MINT_BG, MINT.gamma_multiply(0.32))),
        BarButtonStyle::Warning if enabled => {
            let strength = if response.hovered() { 0.25 } else { 0.15 };
            Some((
                ORANGE,
                ORANGE.gamma_multiply(strength),
                ORANGE.gamma_multiply(0.53),
            ))
        }
        BarButtonStyle::Plain | BarButtonStyle::Warning => None,
    };
    let color = if !enabled {
        DIM.gamma_multiply(0.62)
    } else {
        accent.map_or(MUTED, |(tint, _, _)| tint)
    };
    if let Some((_, fill, border)) = accent {
        p.rect(
            rect,
            CONTROL_RADIUS,
            fill,
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
    } else {
        let fill = if response.hovered() && enabled {
            SURFACE
        } else {
            Color32::TRANSPARENT
        };
        p.rect_filled(rect, CONTROL_RADIUS, fill);
    }
    let pos = if title.is_empty() {
        rect.center()
    } else {
        pos2(rect.left() + 16.0, rect.center().y)
    };
    icon(p, pos, 16.0, color, symbol);
    if !title.is_empty() {
        label(
            p,
            pos + vec2(13.0, 0.0),
            Align2::LEFT_CENTER,
            title,
            13.0,
            if enabled && accent.is_none() { TEXT } else { color },
        );
    }
    focus_outline_with_color(p, rect, &response, accent.map_or(MINT, |(tint, _, _)| tint));
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            enabled,
            style == BarButtonStyle::Selected,
            tip,
        )
    });
    let response = response.on_hover_text(tip);
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

pub(crate) fn card_frame(fill: Color32, radius: u8, margin: Margin) -> Frame {
    Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(radius)
        .inner_margin(margin)
}

pub(crate) fn inspector_card(ui: &mut Ui, rows: impl FnOnce(&mut Ui)) {
    card_frame(BG, CARD_RADIUS, Margin::symmetric(9, 7)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        rows(ui);
    });
}

pub(crate) fn settings_group(ui: &mut Ui, title: &str, contents: impl FnOnce(&mut Ui)) {
    settings_card(ui, |ui| settings_group_title(ui, title), contents);
}

pub(crate) fn settings_card<T>(
    ui: &mut Ui,
    header: impl FnOnce(&mut Ui),
    contents: impl FnOnce(&mut Ui) -> T,
) -> T {
    let width = ui.available_width();
    card_frame(BG, CARD_RADIUS, Margin::symmetric(9, 6))
        .show(ui, |ui| {
            ui.set_min_width((width - 20.0).max(0.0));
            ui.spacing_mut().item_spacing.y = 5.0;
            header(ui);
            contents(ui)
        })
        .inner
}

pub(crate) fn settings_group_title(ui: &mut Ui, title: &str) {
    ui.label(RichText::new(title).size(11.0).strong().color(MUTED));
}

pub(crate) fn icon_button(
    ui: &mut Ui,
    symbol: Icon,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> Response {
    bar_button_sized(ui, symbol, "", vec2(25.0, 24.0), selected, enabled, tooltip)
}

#[expect(
    clippy::too_many_arguments,
    reason = "Window layout and the two independent widget callbacks are passed directly by a small set of callers"
)]
pub(crate) fn settings_window<T, A>(
    ctx: &Context,
    id: Id,
    title: &str,
    default_pos: Pos2,
    width: f32,
    open: &mut bool,
    actions: impl FnOnce(&mut Ui) -> A,
    contents: impl FnOnce(&mut Ui) -> T,
) -> Option<(A, T)> {
    let style = ctx.style_of(egui::Theme::Dark);
    let (actions, value, close) = egui::Window::new(title)
        .id(id)
        .open(open)
        .default_pos(default_pos)
        .default_width(width)
        .min_width(width)
        .max_width(width)
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .frame(
            Frame::window(&style)
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .inner_margin(Margin::same(12)),
        )
        .show(ctx, |ui| {
            ui.set_width(width);
            let (actions, close) = ui
                .horizontal(|ui| {
                    ui.label(RichText::new(title).size(15.0).strong().color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let close = icon_button(
                            ui,
                            Icon::Close,
                            false,
                            true,
                            &format!("Close {}", title.to_lowercase()),
                        )
                        .clicked();
                        (actions(ui), close)
                    })
                    .inner
                })
                .inner;
            ui.spacing_mut().item_spacing.y = 6.0;
            let inactive = &mut ui.visuals_mut().widgets.inactive;
            inactive.bg_fill = SURFACE;
            inactive.weak_bg_fill = SURFACE;
            inactive.bg_stroke = Stroke::new(1.0, BORDER);
            (actions, contents(ui), close)
        })
        .and_then(|response| response.inner)?;
    if close {
        *open = false;
        ctx.request_repaint();
    }
    Some((actions, value))
}
