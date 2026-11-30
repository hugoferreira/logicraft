//! View lifecycles, module navigation, and the tab strip.
use super::{
    Align, Align2, Analysis, Arc, BG, BORDER, CanvasBackground, Circuit, FontId, Frame, Icon,
    Layout, MINT, MUTED, Margin, Module, Rect, Region, RichText, SURFACE, Scene, Selected, Sense,
    Stroke, TEXT, TOP, Tool, Ui, Vec2, Workbench, bar_button, canvas, egui, focus_outline, paint,
    pos2, shortcut_menu, vec2,
};
use crate::circuit::EditPositions;
use crate::widgets::TabStrip;
use std::rc::Rc;

pub(super) struct Tabs {
    entries: Vec<CanvasTab>,
    active: usize,
    next_id: usize,
}

impl Default for Tabs {
    fn default() -> Self {
        Self {
            entries: vec![CanvasTab::new(1, "Circuit", None)],
            active: 0,
            next_id: 2,
        }
    }
}

#[derive(Clone)]
pub(super) struct ModuleView {
    pub(super) path: Vec<usize>,
    pub(super) module: Arc<Module>,
    pub(super) scene: Rc<Scene>,
}

#[derive(Clone)]
struct CanvasTab {
    id: usize,
    title: String,
    target: Option<ModuleView>,
    pan: Vec2,
    zoom: f32,
    fit: bool,
    selected: Option<Selected>,
    region: Region,
    analysis: Option<Analysis>,
}

impl CanvasTab {
    fn new(id: usize, title: impl Into<String>, target: Option<ModuleView>) -> Self {
        Self {
            id,
            title: title.into(),
            target,
            pan: Vec2::ZERO,
            zoom: canvas::DEFAULT_ZOOM,
            fit: true,
            selected: None,
            region: Region::default(),
            analysis: None,
        }
    }

    fn label(&self) -> &str {
        if self.title.trim().is_empty() {
            "Untitled view"
        } else {
            &self.title
        }
    }
}

#[derive(Clone, Copy)]
enum TabAction {
    Activate(usize),
    Duplicate(usize),
    Close(usize),
}

fn tab_widget(
    ui: &mut Ui,
    rect: Rect,
    tab: &mut CanvasTab,
    index: usize,
    active: bool,
) -> Option<TabAction> {
    let id = ui.id().with(tab.id);
    let closable = index != 0;
    let close = Rect::from_center_size(rect.right_center() - vec2(14.0, 0.0), vec2(22.0, 24.0));
    let main = if closable {
        Rect::from_min_max(rect.min, pos2(close.left(), rect.bottom()))
    } else {
        rect
    };
    let selected = ui.interact(main, id, Sense::click());
    let close_response = closable.then(|| ui.interact(close, id.with("close"), Sense::click()));
    let hot = selected.hovered()
        || selected.has_focus()
        || close_response
            .as_ref()
            .is_some_and(|response| response.hovered() || response.has_focus());
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    let surface = rect.shrink2(vec2(1.5, 1.0));
    if active || hot {
        painter.rect_filled(surface, 5.0, if active { SURFACE } else { BG });
    }
    if active {
        painter.hline(
            (surface.left() + 7.0)..=(surface.right() - 7.0),
            surface.bottom() - 1.0,
            Stroke::new(2.0, MINT),
        );
    }
    let title = tab.label();
    let tint = if active { TEXT } else { MUTED };
    let layout = paint::one_line(
        &painter,
        title,
        FontId::proportional(12.5),
        tint,
        main.width() - 17.0,
    );
    painter.galley(
        Align2::LEFT_CENTER
            .anchor_size(rect.left_center() + vec2(10.0, 0.0), layout.size())
            .min,
        layout,
        tint,
    );
    selected.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, active, title)
    });
    focus_outline(&painter, surface.intersect(main), &selected);
    let mut action = selected.clicked().then_some(TabAction::Activate(index));
    if let Some(response) = close_response {
        if active || hot {
            if response.hovered() {
                painter.rect_filled(close.shrink(2.0), 4.0, BORDER);
            }
            let center = close.center();
            for diagonal in [vec2(3.0, 3.0), vec2(3.0, -3.0)] {
                painter.line_segment(
                    [center - diagonal, center + diagonal],
                    Stroke::new(1.3, MUTED),
                );
            }
        }
        focus_outline(&painter, close, &response);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Close view")
        });
        if response.on_hover_text("Close view").clicked() || selected.middle_clicked() {
            action = Some(TabAction::Close(index));
        }
    }
    // Only the tab under the pointer and the tab with an open menu need a popup.
    if hot || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&selected)) {
        selected.on_hover_text(title).context_menu(|ui| {
            ui.label("View name");
            ui.add(
                egui::TextEdit::singleline(&mut tab.title)
                    .id(id.with("title"))
                    .desired_width(150.0),
            );
            if ui.button("Duplicate view").clicked() {
                action = Some(TabAction::Duplicate(index));
                ui.close();
            }
            if closable && ui.button("Close view").clicked() {
                action = Some(TabAction::Close(index));
                ui.close();
            }
        });
    }
    action
}

impl Workbench {
    pub(super) fn tab_len(&self) -> usize {
        self.tabs.entries.len()
    }

    pub(super) fn active_tab(&self) -> usize {
        self.tabs.active
    }

    pub(super) fn tab_titles(&self) -> Vec<&str> {
        self.tabs.entries.iter().map(CanvasTab::label).collect()
    }

    pub(super) fn active_view_id(&self) -> usize {
        self.tabs.entries[self.tabs.active].id
    }

    pub(super) fn active_view_label(&self) -> &str {
        self.tabs.entries[self.tabs.active].label()
    }

    pub(super) fn duplicate_active_view(&mut self) {
        self.duplicate_tab(self.tabs.active);
    }

    pub(super) fn close_active_view(&mut self) -> bool {
        if self.tabs.active == 0 {
            return false;
        }
        self.close_tab(self.tabs.active);
        true
    }

    #[cfg(test)]
    pub(super) fn tab_count(&self) -> usize {
        self.tabs.entries.len()
    }

    pub(super) fn module_view(&self) -> Option<&ModuleView> {
        self.tabs.entries[self.tabs.active].target.as_ref()
    }

    pub(super) fn visible_circuit(&self) -> &Circuit {
        self.module_view()
            .map_or(&self.circuit, |view| &view.module.circuit)
    }

    pub(super) fn visible_scene(&self) -> &Scene {
        self.module_view().map_or(&self.scene, |view| &view.scene)
    }

    pub(super) fn view_scope(&self) -> Option<usize> {
        match self.module_view() {
            None => Some(0),
            Some(view) => self.sample.signals.scope(&view.path),
        }
    }

    pub(super) fn observe_active_scope(&mut self) {
        let path = self
            .module_view()
            .map_or_else(Vec::new, |view| view.path.clone());
        self.command(super::Command::ObserveScope(path));
    }

    fn save_tab(&mut self) {
        let tab = &mut self.tabs.entries[self.tabs.active];
        tab.pan = self.pan;
        tab.zoom = self.zoom;
        tab.fit = self.fit;
        tab.selected = self.selected;
        tab.region = self.region.clone();
        tab.analysis = self.analysis;
    }

    fn restore_tab(&mut self, index: usize) {
        self.tabs.active = index;
        let tab = &self.tabs.entries[index];
        self.pan = tab.pan;
        self.zoom = tab.zoom;
        self.fit = tab.fit;
        let (analysis, selected) = (tab.analysis, tab.selected);
        let region = tab.region.clone();
        self.set_analysis_mode(analysis);
        self.select(selected);
        self.region = region;
        self.canvas_bounds = None;
        self.property = None;
        self.change_tool(Tool::Select);
        self.observe_active_scope();
    }

    pub(super) fn switch_tab(&mut self, target: usize) {
        if self.tabs.active != target {
            self.save_tab();
            self.restore_tab(target);
        }
    }

    pub(super) fn duplicate_tab(&mut self, source: usize) {
        self.save_tab();
        let mut tab = self.tabs.entries[source].clone();
        tab.id = self.tabs.next_id;
        tab.title = if tab.target.is_none() {
            format!("View {}", tab.id)
        } else {
            format!("{} ({})", tab.title, tab.id)
        };
        self.tabs.next_id += 1;
        self.tabs.entries.push(tab);
        self.restore_tab(self.tabs.entries.len() - 1);
    }

    fn close_tab(&mut self, index: usize) {
        if index == 0 {
            return;
        }
        self.save_tab();
        self.tabs.entries.remove(index);
        if self.tabs.active == index {
            self.restore_tab(index - 1);
        } else if self.tabs.active > index {
            self.tabs.active -= 1;
        }
    }

    pub(super) fn inspect_module_tab(&mut self, index: usize) {
        let Some(node) = self
            .visible_circuit()
            .nodes
            .get(index)
            .filter(|node| node.module_usable())
        else {
            return;
        };
        let mut path = self
            .module_view()
            .map_or_else(Vec::new, |view| view.path.clone());
        path.push(index);
        if let Some(existing) = self.tabs.entries.iter().position(|tab| {
            tab.target
                .as_ref()
                .is_some_and(|target| target.path == path)
        }) {
            self.switch_tab(existing);
            return;
        }
        let module = node.module.as_ref().unwrap().clone();
        let scene = self
            .tabs
            .entries
            .iter()
            .filter_map(|tab| tab.target.as_ref())
            .find(|target| Arc::ptr_eq(&target.module, &module))
            .map_or_else(
                || Rc::new(Scene::new(&module.circuit)),
                |target| Rc::clone(&target.scene),
            );
        let tab = CanvasTab::new(
            self.tabs.next_id,
            node.display_label(),
            Some(ModuleView {
                path,
                scene,
                module,
            }),
        );
        self.tabs.next_id += 1;
        self.save_tab();
        self.tabs.entries.push(tab);
        self.restore_tab(self.tabs.entries.len() - 1);
    }

    pub(super) fn reconcile_module_tabs(&mut self, positions: EditPositions, wires_changed: bool) {
        let after = &self.circuit;
        let active_id = self.tabs.entries[self.tabs.active].id;
        // Drop deleted instances in a single pass, adjusting the paths of surviving siblings.
        self.tabs.entries.retain_mut(|tab| {
            let Some(target) = &mut tab.target else {
                let invalid = match tab.selected {
                    Some(Selected::Node(_)) => positions.changes_count(),
                    Some(Selected::Wire(_)) => wires_changed,
                    None => false,
                };
                if invalid {
                    tab.selected = None;
                }
                if positions.changes_count() || wires_changed {
                    tab.region = Region::default();
                }
                return true;
            };
            let Some(index) = positions.after_index(target.path[0]) else {
                return false;
            };
            target.path[0] = index;
            let instance = target.path.iter().try_fold(after, |owner, &i| {
                owner
                    .nodes
                    .get(i)?
                    .module
                    .as_ref()
                    .map(|module| &module.circuit)
            });
            instance.is_some_and(|instance| std::ptr::eq(instance, &target.module.circuit))
        });
        if let Some(index) = self.tabs.entries.iter().position(|tab| tab.id == active_id) {
            self.tabs.active = index;
            self.observe_active_scope();
        } else {
            self.restore_tab(0);
        }
    }

    pub(super) fn view_tabs(&mut self, ui: &mut Ui) {
        const TAB_HEIGHT: f32 = 30.0;
        const ADD_AND_OPTIONS_SPACE: f32 = 126.0;
        const MORE_WIDTH: f32 = 30.0;
        let mut action = None;
        Frame::NONE
            .fill(TOP)
            .inner_margin(Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let fit = TabStrip::fit(
                        self.tabs.entries.len(),
                        self.tabs.active,
                        ui.available_width() - ADD_AND_OPTIONS_SPACE,
                        MORE_WIDTH + ui.spacing().item_spacing.x,
                    );
                    let (strip, _) = ui.allocate_exact_size(
                        vec2(fit.width * fit.visible as f32, TAB_HEIGHT),
                        Sense::hover(),
                    );
                    for slot in 0..fit.visible {
                        let index = fit.visible_index(slot);
                        let rect = Rect::from_min_size(
                            strip.min + vec2(slot as f32 * fit.width, 0.0),
                            vec2(fit.width, TAB_HEIGHT),
                        );
                        if let Some(pressed) = tab_widget(
                            ui,
                            rect,
                            &mut self.tabs.entries[index],
                            index,
                            self.tabs.active == index,
                        ) {
                            action = Some(pressed);
                        }
                    }

                    if bar_button(
                        ui,
                        Icon::Plus,
                        "",
                        28.0,
                        false,
                        true,
                        "New view from this tab",
                    )
                    .clicked()
                    {
                        action = Some(TabAction::Duplicate(self.tabs.active));
                    }
                    if fit.hidden > 0 {
                        let more =
                            bar_button(ui, Icon::More, "", MORE_WIDTH, false, true, "More views");
                        egui::Popup::menu(&more).show(|ui| {
                            ui.set_min_width(180.0);
                            ui.label(RichText::new("More views").strong());
                            egui::ScrollArea::vertical().max_height(288.0).show_rows(
                                ui,
                                23.0,
                                fit.hidden,
                                |ui, rows| {
                                    for row in rows {
                                        let index = fit.hidden_index(row);
                                        if ui
                                            .add_sized(
                                                [180.0, 23.0],
                                                egui::Button::new(self.tabs.entries[index].label())
                                                    .truncate(),
                                            )
                                            .clicked()
                                        {
                                            action = Some(TabAction::Activate(index));
                                            ui.close();
                                        }
                                    }
                                },
                            );
                        });
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.menu_button("View options", |ui| {
                            ui.checkbox(&mut self.panels.library, "Component library");
                            ui.checkbox(&mut self.panels.inspector, "Inspector");
                            ui.checkbox(&mut self.panels.status, "Status bar");
                            ui.checkbox(&mut self.panels.map, "Navigation map");
                            ui.checkbox(&mut self.panels.controls, "Canvas controls");
                            ui.checkbox(
                                &mut self.panels.show_symbol_labels,
                                "Automatic symbol labels",
                            )
                            .on_hover_text(
                                "Show automatic names on digital gates, clocks and speakers.",
                            );
                            ui.separator();
                            if self.circuit.analog.is_some() {
                                self.analog_signal_display(ui);
                                ui.separator();
                            }
                            ui.label(RichText::new("Canvas background").strong());
                            for (background, name) in CanvasBackground::OPTIONS {
                                if ui
                                    .radio_value(&mut self.panels.background, background, name)
                                    .changed()
                                {
                                    ui.close();
                                }
                            }
                            ui.separator();
                            ui.menu_button("Keyboard shortcuts", shortcut_menu);
                        });
                    });
                });
            });
        if let Some(action) = action {
            match action {
                TabAction::Activate(index) => self.switch_tab(index),
                TabAction::Duplicate(index) => self.duplicate_tab(index),
                TabAction::Close(index) => self.close_tab(index),
            }
            ui.ctx().request_repaint();
        }
    }
}
