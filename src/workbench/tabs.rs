//! View lifecycles, module navigation, and the tab strip.
use super::subcircuits::{DefinitionRevision, WorkspaceGroups};
use super::{
    Align, Analysis, Arc, CanvasBackground, Circuit, Context, Frame, Icon, Layout, Margin, Module,
    Rect, Region, RichText, Scene, Selected, Sense, TOP, Tool, Ui, Vec2, Workbench, bar_button_sized,
    canvas, egui, shortcuts, vec2,
};
use crate::circuit::EditPositions;
pub(super) use crate::widgets::TAB_HEIGHT;
use crate::widgets::{TabFace, TabResponse, TabStrip};
use std::collections::BTreeMap;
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

impl ModuleView {
    /// Finds an input among P public ports in O(P) time and O(1) space.
    pub(super) fn drives_from_parent(&self, index: usize) -> bool {
        self.parent_driven_nodes().any(|node| node == index)
    }

    /// Visits up to P public ports in O(P) time and O(1) space.
    pub(super) fn parent_driven_nodes(&self) -> impl Iterator<Item = usize> + '_ {
        self.module
            .ports
            .iter()
            .filter(|port| port.driven_from_parent())
            .map(|port| port.node)
    }

    /// Walks the D instance indices in O(D) time and O(1) auxiliary space.
    pub(super) fn parameter_overrides<'a>(
        &self,
        root: &'a Circuit,
    ) -> Option<&'a BTreeMap<u64, u64>> {
        let (&index, parents) = self.path.split_last()?;
        let owner = parents.iter().try_fold(root, |owner, &child| {
            Some(&owner.nodes.get(child)?.module.as_ref()?.circuit)
        })?;
        owner.nodes.get(index)?.parameter_overrides()
    }
}

#[derive(Clone)]
pub(super) struct CanvasTab {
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
    pub(super) fn new(id: usize, title: impl Into<String>, target: Option<ModuleView>) -> Self {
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

    pub(super) fn duplicate(&self, id: usize) -> Self {
        let mut tab = self.clone();
        tab.id = id;
        tab.title = if tab.target.is_none() {
            format!("View {id}")
        } else {
            format!("{} ({id})", tab.title)
        };
        tab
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
pub(super) enum TabAction {
    Activate(usize),
    Duplicate(usize),
    Close(usize),
    EditSubcircuit,
}

enum SubcircuitEdit<'a> {
    Definition(&'a Arc<Module>),
    File(&'a Arc<Module>),
}

pub(super) fn tab_widget(
    ui: &mut Ui,
    rect: Rect,
    tab: &mut CanvasTab,
    index: usize,
    active: bool,
    editing_definition: bool,
) -> Option<TabAction> {
    let id = ui.id().with(tab.id);
    let closable = index != 0;
    let title = tab.label();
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
        Some(TabAction::Close(index))
    } else {
        selected.clicked().then_some(TabAction::Activate(index))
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
        self.close_tab(self.tabs.active)
    }

    pub(super) fn rename_tab(&mut self, index: usize, title: &str) {
        title.clone_into(&mut self.tabs.entries[index].title);
    }

    #[cfg(test)]
    pub(super) fn tab_count(&self) -> usize {
        self.tabs.entries.len()
    }

    pub(super) fn module_view(&self) -> Option<&ModuleView> {
        self.tabs.entries[self.tabs.active].target.as_ref()
    }

    pub(super) fn visible_circuit(&self) -> &Circuit {
        self.circuit_in_tab(self.active_tab())
    }

    pub(super) fn circuit_in_tab(&self, tab: usize) -> &Circuit {
        self.tabs.entries[tab]
            .target
            .as_ref()
            .map_or(&self.circuit, |view| &view.module.circuit)
    }

    // O(T * D) time for T tabs and maximum instance path depth D, with O(1) auxiliary space.
    pub(super) fn module_tab_index(&self, parent: usize, component: usize) -> Option<usize> {
        let parent_path: &[usize] = self.tabs.entries[parent]
            .target
            .as_ref()
            .map_or(&[], |view| &view.path);
        self.tabs.entries.iter().position(|tab| {
            tab.target
                .as_ref()
                .is_some_and(|target| target.path.strip_prefix(parent_path) == Some(&[component]))
        })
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
        self.live_input = None;
        self.table = None;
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
        self.conflict_cursor = None;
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
        let tab = self.tabs.entries[source].duplicate(self.tabs.next_id);
        self.tabs.next_id += 1;
        self.tabs.entries.push(tab);
        self.restore_tab(self.tabs.entries.len() - 1);
    }

    pub(super) fn close_tab(&mut self, index: usize) -> bool {
        if index == 0 {
            return false;
        }
        self.save_tab();
        self.tabs.entries.remove(index);
        if self.tabs.active == index {
            self.restore_tab(index - 1);
        } else if self.tabs.active > index {
            self.tabs.active -= 1;
        }
        true
    }

    pub(super) fn inspect_module_tab(&mut self, index: usize) -> bool {
        let Some(node) = self
            .visible_circuit()
            .nodes
            .get(index)
            .filter(|node| node.module_usable())
        else {
            return false;
        };
        if let Some(existing) = self.module_tab_index(self.active_tab(), index) {
            self.switch_tab(existing);
            return true;
        }
        let mut path = self
            .module_view()
            .map_or_else(Vec::new, |view| view.path.clone());
        path.push(index);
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
        true
    }

    pub(super) fn open_subcircuit_tab(&mut self, index: usize, ctx: &Context) {
        let Some(module) = self.visible_circuit().nodes.get(index)
            .filter(|node| node.module_usable())
            .and_then(|node| node.module.clone()) else {
            return;
        };
        if module.built_in {
            self.inspect_module_tab(index);
            return;
        }
        let result = if !module.embedded {
            self.open_linked_definition_tab(ctx, module.path.clone())
        } else if let Some(SubcircuitEdit::File(owner)) = self.subcircuit_edit() {
            self.open_linked_definition_tab(ctx, owner.path.clone())
        } else {
            self.open_definition_editor(ctx, module)
        };
        if let Err(error) = result {
            self.inspect_module_tab(index);
            self.notice = Some(error);
        }
    }

    // O(D) time and O(1) space for an instance path of depth D.
    fn subcircuit_edit(&self) -> Option<SubcircuitEdit<'_>> {
        let view = self.module_view()?;
        let mut owner = &self.circuit;
        let mut file = None;
        for &index in &view.path {
            let module = owner.nodes.get(index)?.module.as_ref()?;
            if module.built_in {
                return None;
            }
            if !module.embedded {
                file = Some(module);
            }
            owner = &module.circuit;
        }
        match file {
            Some(module) => Some(SubcircuitEdit::File(module)),
            None => Some(SubcircuitEdit::Definition(&view.module)),
        }
    }

    fn edit_active_subcircuit(&mut self, ctx: &Context) {
        match self.subcircuit_edit() {
            Some(SubcircuitEdit::Definition(module)) => {
                let module = module.clone();
                if let Err(error) = self.open_definition_editor(ctx, module) {
                    self.notice = Some(error);
                }
            }
            Some(SubcircuitEdit::File(module)) => {
                if let Err(error) = self.open_linked_definition_tab(ctx, module.path.clone()) {
                    self.notice = Some(error);
                }
            }
            None => {}
        }
    }

    /// The labels of the instances that lead to the active subcircuit view,
    /// outermost first. Empty in the view of the circuit.
    pub(super) fn module_view_trail(&self) -> Vec<&str> {
        let mut trail = Vec::new();
        let mut owner = &self.circuit;
        for &index in self.module_view().map_or(&[][..], |view| &view.path) {
            let Some(node) = owner.nodes.get(index) else {
                break;
            };
            trail.push(node.display_label());
            let Some(module) = &node.module else { break };
            owner = &module.circuit;
        }
        trail
    }

    /// The tab of the view that holds the instance the active subcircuit
    /// view shows, when that view is open.
    pub(super) fn parent_view(&self) -> Option<usize> {
        let (_, parent) = self.module_view()?.path.split_last()?;
        self.tabs.entries.iter().position(|tab| {
            tab.target
                .as_ref()
                .map_or(parent.is_empty(), |target| target.path == parent)
        })
    }

    /// Switch to the parent view and select the instance this view shows.
    pub(super) fn show_in_parent(&mut self) {
        let Some(parent) = self.parent_view() else {
            return;
        };
        let index = *self.module_view().unwrap().path.last().unwrap();
        self.switch_tab(parent);
        self.select(Some(Selected::Node(index)));
        self.center_node(index);
    }

    // Walks T open paths of depth up to D in O(T * (D + R + log T)) time and
    // O(T) scene references for R definition revisions, plus scene rebuilding.
    pub(super) fn reconcile_module_tabs(
        &mut self,
        positions: EditPositions,
        wires_changed: bool,
        revisions: &[DefinitionRevision],
    ) {
        let after = &self.circuit;
        let active_id = self.tabs.entries[self.tabs.active].id;
        let mut active_revised = false;
        let mut scenes = BTreeMap::new();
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
            let Some((&leaf, ancestors)) = target.path.split_last() else {
                return false;
            };
            let owner = ancestors.iter().try_fold(after, |owner, &i| {
                Some(&owner.nodes.get(i)?.module.as_ref()?.circuit)
            });
            let Some(module) = owner
                .and_then(|owner| owner.nodes.get(leaf))
                .and_then(|node| node.module.as_ref())
            else {
                return false;
            };
            if !Arc::ptr_eq(module, &target.module) {
                let previous = Arc::as_ptr(&target.module);
                let next = Arc::as_ptr(module);
                if !revisions.iter().any(|(from, to)| {
                    (from.as_ptr(), to.as_ptr()) == (previous, next)
                        || (to.as_ptr(), from.as_ptr()) == (previous, next)
                }) {
                    return false;
                }
                target.module = module.clone();
                target.scene = Rc::clone(
                    scenes
                        .entry(next)
                        .or_insert_with(|| Rc::new(Scene::new(&module.circuit))),
                );
                tab.selected = None;
                tab.region = Region::default();
                active_revised |= tab.id == active_id;
            }
            true
        });
        if let Some(index) = self.tabs.entries.iter().position(|tab| tab.id == active_id) {
            self.tabs.active = index;
            if active_revised {
                self.select(None);
            }
            self.observe_active_scope();
        } else {
            self.restore_tab(0);
        }
    }

    pub(super) fn view_tabs(&mut self, ui: &mut Ui, groups: &mut WorkspaceGroups) {
        const ADD_AND_OPTIONS_SPACE: f32 = 126.0;
        const MORE_WIDTH: f32 = 30.0;
        let edit = match self.subcircuit_edit() {
            Some(SubcircuitEdit::Definition(_)) => Some((
                Icon::Chip,
                "Edit subcircuit",
                122.0,
                "Edit the shared circuit. Apply updates all instances.",
            )),
            Some(SubcircuitEdit::File(_)) => Some((
                Icon::Open,
                "Open definition file",
                151.0,
                "Open the linked circuit as a document so you can edit it.",
            )),
            None => None,
        };
        let mut action = None;
        Frame::NONE
            .fill(TOP)
            .inner_margin(Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    groups.draw(ui);
                    let fit = TabStrip::fit(
                        self.tabs.entries.len(),
                        self.tabs.active,
                        ui.available_width()
                            - ADD_AND_OPTIONS_SPACE
                            - edit.map_or(0.0, |(_, _, width, _)| width + 4.0),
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
                        let editing_definition =
                            self.editing_definition && self.tabs.entries[index].target.is_none();
                        if let Some(pressed) = tab_widget(
                            ui,
                            rect,
                            &mut self.tabs.entries[index],
                            index,
                            self.tabs.active == index,
                            editing_definition,
                        ) {
                            action = Some(pressed);
                        }
                    }

                    if bar_button_sized(
                        ui,
                        Icon::Plus,
                        "",
                        vec2(28.0, TAB_HEIGHT),
                        false,
                        true,
                        "New view from this tab",
                    )
                    .clicked()
                    {
                        action = Some(TabAction::Duplicate(self.tabs.active));
                    }
                    if fit.hidden > 0 {
                        let more = bar_button_sized(
                            ui, Icon::More, "", vec2(MORE_WIDTH, TAB_HEIGHT), false, true, "More views",
                        );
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
                            } else {
                                ui.checkbox(&mut self.panels.thick_bus_wires, "Thicker bus wires");
                                ui.checkbox(&mut self.panels.show_bus_widths, "Bus width markers");
                            }
                            ui.separator();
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
                            if ui.button("Keyboard shortcuts…").clicked() {
                                shortcuts::open(ui.ctx());
                                ui.close();
                            }
                        });
                        if let Some((icon, label, width, tip)) = edit
                            && bar_button_sized(
                                ui, icon, label, vec2(width, TAB_HEIGHT), false, true, tip,
                            ).clicked()
                        {
                            action = Some(TabAction::EditSubcircuit);
                        }
                    });
                });
            });
        if let Some(action) = action {
            match action {
                TabAction::Activate(index) => self.switch_tab(index),
                TabAction::Duplicate(index) => self.duplicate_tab(index),
                TabAction::Close(index) => {
                    self.close_tab(index);
                }
                TabAction::EditSubcircuit => self.edit_active_subcircuit(ui.ctx()),
            }
            ui.ctx().request_repaint();
        }
    }
}
