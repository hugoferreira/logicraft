//! View names and tab actions in the workbench.
use super::menus;
use eframe::egui::{self, Rect, Ui};
use logicraft_ui::tabs::TabResponse;
pub(crate) use logicraft_ui::tabs::{TAB_HEIGHT, TabFace, TabStrip, sidebar_tab};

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
        let id = ui.scope_id().with(self.id);
        let title = self.label();
        let TabResponse {
            body: selected,
            close_clicked,
            hot,
        } = TabFace {
            title,
            active,
            accented: editing_definition,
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
            menus::Menu::default().context(&selected, |ui| {
                ui.label("View name");
                ui.add(
                    egui::TextEdit::singleline(&mut self.title)
                        .id(id.with("title"))
                        .desired_width(150.0),
                );
                if menus::action(ui, "Duplicate view", true) {
                    action = Some(ViewTabAction::Duplicate);
                }
                if closable && menus::action(ui, "Close view", true) {
                    action = Some(ViewTabAction::Close);
                }
            });
        }
        action
    }
}
