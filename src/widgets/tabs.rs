//! Shared tab rendering, view title editing, and tab strip layout.
use super::{CONTROL_RADIUS, focus_outline};
use crate::render::paint::{self, BG, BORDER, Icon, MINT, MINT_BG, MUTED, SURFACE, TEXT, icon};
use eframe::egui::{self, Align2, FontId, Id, Rect, Response, Sense, Stroke, Ui, pos2, vec2};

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
    width: f32,
    visible: usize,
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

    fn visible_index(&self, slot: usize) -> usize {
        if slot + 1 == self.visible {
            self.promoted.unwrap_or(slot)
        } else {
            slot
        }
    }

    /// Allocate and visit V visible slots in O(V) time and O(1) extra space.
    pub(crate) fn show(&self, ui: &mut Ui, mut tab: impl FnMut(&mut Ui, usize, Rect)) {
        let (strip, _) = ui.allocate_exact_size(
            vec2(self.width * self.visible as f32, TAB_HEIGHT),
            Sense::hover(),
        );
        for slot in 0..self.visible {
            let rect = Rect::from_min_size(
                strip.min + vec2(slot as f32 * self.width, 0.0),
                vec2(self.width, TAB_HEIGHT),
            );
            tab(ui, self.visible_index(slot), rect);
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

#[derive(Clone)]
pub(crate) struct ViewTab {
    pub id: usize,
    pub title: String,
}

pub(crate) struct ViewTabState {
    pub active: bool,
    pub editing_definition: bool,
    pub closable: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum ViewTabAction {
    Activate,
    Duplicate,
    Close,
}

impl ViewTab {
    pub(crate) fn new(id: usize, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
        }
    }

    pub(crate) fn label(&self) -> &str {
        if self.title.trim().is_empty() {
            "Untitled view"
        } else {
            &self.title
        }
    }

    // O(L) time and space for a title with L characters.
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        state: ViewTabState,
    ) -> Option<ViewTabAction> {
        let ViewTabState {
            active,
            editing_definition,
            closable,
        } = state;
        let id = ui.id().with(self.id);
        let title = self.label();
        let TabResponse {
            body: selected,
            close_clicked,
            hot,
        } = TabFace {
            title,
            active,
            subcircuit: editing_definition,
            symbol: None,
        }
        .show(ui, rect, id, closable);
        let mut action = if close_clicked {
            Some(ViewTabAction::Close)
        } else {
            selected.clicked().then_some(ViewTabAction::Activate)
        };
        // Only the tab under the pointer and the tab with an open menu need a popup.
        if hot || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&selected)) {
            let selected = if editing_definition {
                selected.on_hover_text(format!("{title} · Editing subcircuit"))
            } else {
                selected.on_hover_text(title)
            };
            selected.context_menu(|ui| {
                ui.label("View name");
                ui.add(
                    egui::TextEdit::singleline(&mut self.title)
                        .id(id.with("title"))
                        .desired_width(150.0),
                );
                if ui.button("Duplicate view").clicked() {
                    action = Some(ViewTabAction::Duplicate);
                    ui.close();
                }
                if closable && ui.button("Close view").clicked() {
                    action = Some(ViewTabAction::Close);
                    ui.close();
                }
            });
        }
        action
    }
}

pub(crate) fn sidebar_tab(ui: &mut Ui, title: &str, active: bool) -> Response {
    const SIDEBAR_TAB_WIDTH: f32 = 88.0;
    let (id, rect) = ui.allocate_space(vec2(SIDEBAR_TAB_WIDTH, TAB_HEIGHT));
    TabFace {
        title,
        active,
        subcircuit: false,
        symbol: None,
    }
    .show(ui, rect, id, false)
    .body
}
