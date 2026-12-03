//! Open subcircuit drafts, navigation, and publishing.
use super::definitions::{
    DefinitionRevision, instance_count, linked_definition, revise_definition,
};
use crate::circuit::EditPositions;
use crate::subcircuit::ModuleSetting;
use crate::widgets::tabs::{TAB_HEIGHT, TabFace, TabStrip};
use crate::widgets::{divider, menus, warning};
use crate::workbench::{
    Arc, Circuit, Context, Icon, Module, PathBuf, Tool, Ui, Workbench, bar_button_sized, egui, vec2,
};
use std::borrow::Cow;
use std::collections::HashMap;

pub(in crate::workbench) enum DefinitionAction {
    Save,
    Close,
}

#[derive(Clone, Copy)]
pub(in crate::workbench) enum DefinitionControls {
    Apply,
    Save,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::workbench) enum DefinitionSave {
    Current,
    SaveAs,
}

#[derive(Default)]
pub(in crate::workbench) struct DefinitionDocument {
    pub(in crate::workbench) pending_save: Option<DefinitionSave>,
}

enum DefinitionSource {
    Embedded(Arc<Module>),
    File(PathBuf),
    Copy,
}

pub(in crate::workbench) struct DefinitionEdit {
    id: usize,
    source: DefinitionSource,
    pub(in crate::workbench) editor: Box<Workbench>,
    /// The editor was closed with unapplied changes.
    confirm_discard: bool,
    error: Option<String>,
}

/// Each draft stays in creation order. Selecting the parent leaves every draft open.
#[derive(Default)]
pub(in crate::workbench) struct DefinitionTabs {
    entries: Vec<DefinitionEdit>,
    active: Option<usize>,
    last_id: usize,
}

impl DefinitionTabs {
    pub(in crate::workbench) fn active(&self) -> Option<&DefinitionEdit> {
        self.active.map(|index| &self.entries[index])
    }

    pub(in crate::workbench) fn active_mut(&mut self) -> Option<&mut DefinitionEdit> {
        self.active.map(|index| &mut self.entries[index])
    }

    pub(in crate::workbench) fn clear(&mut self) {
        self.active = None;
        self.entries.clear();
    }

    #[cfg(test)]
    pub(in crate::workbench) fn iter(&self) -> std::slice::Iter<'_, DefinitionEdit> {
        self.entries.iter()
    }

    fn index_of(&self, id: usize) -> Option<usize> {
        self.entries.iter().position(|edit| edit.id == id)
    }

    fn open(&mut self, source: DefinitionSource, editor: Box<Workbench>) {
        self.last_id += 1;
        self.active = Some(self.entries.len());
        self.entries.push(DefinitionEdit {
            id: self.last_id,
            source,
            editor,
            confirm_discard: false,
            error: None,
        });
    }

    fn close_active(&mut self) {
        if let Some(index) = self.active.take() {
            self.entries.remove(index);
        }
    }

    fn retain(&mut self, keep: impl FnMut(&mut DefinitionEdit) -> bool) {
        let active = self.active().map(|edit| edit.id);
        self.entries.retain_mut(keep);
        self.active = active.and_then(|id| self.index_of(id));
    }
}

struct Group {
    path: Vec<usize>,
    title: String,
    active: bool,
    dirty: bool,
}

fn definition_draft(target: &Module) -> (Circuit, u64) {
    let mut circuit = target.circuit.clone();
    let mut id = circuit
        .nodes
        .iter()
        .filter_map(|node| node.port_id().or_else(|| node.parameter_id()))
        .max()
        .unwrap_or(0);
    if !circuit.symbol.explicit_ports {
        for port in &target.ports {
            let node = &mut circuit.nodes[port.node];
            if node.port_id().is_none() {
                let port_id = port.id.unwrap();
                id = id.max(port_id);
                node.module_setting = Some(Arc::new(ModuleSetting::Port(port_id)));
            }
        }
        circuit.symbol.explicit_ports = true;
    }
    (circuit, id)
}

#[derive(Default)]
pub(in crate::workbench) struct WorkspaceGroups {
    entries: Vec<Group>,
    selected: Option<usize>,
}

impl WorkspaceGroups {
    // O(G + P + L) time and O(L) space for G groups, P path elements, and L
    // title characters across the groups drawn.
    pub(in crate::workbench) fn draw(&mut self, ui: &mut Ui) {
        if self.entries.len() < 2 {
            return;
        }
        let active = self
            .entries
            .iter()
            .position(|group| group.active)
            .unwrap_or(0);
        let fit = TabStrip::fit(
            self.entries.len(),
            active,
            (ui.available_width() * 0.52).min(430.0),
            34.0,
        );
        fit.show(ui, |ui, index, rect| {
            let group = &self.entries[index];
            let caption = if group.dirty {
                Cow::Owned(format!("{} *", group.title))
            } else {
                Cow::Borrowed(group.title.as_str())
            };
            let subcircuit = !group.path.is_empty();
            let id = ui.id().with(("circuit group", &group.path));
            let response = TabFace {
                title: &caption,
                active: group.active,
                accented: subcircuit,
                symbol: Some(if subcircuit { Icon::Chip } else { Icon::Wire }),
            }
            .show(ui, rect, id, false)
            .body;
            if response.clicked() {
                self.selected = Some(index);
            }
            if response.hovered() {
                let description = if subcircuit {
                    Cow::Owned(format!("Subcircuit · {}", group.title))
                } else {
                    caption
                };
                response.on_hover_text(description.as_ref());
            }
        });
        if fit.hidden > 0 {
            let more = bar_button_sized(
                ui,
                Icon::More,
                "",
                vec2(30.0, TAB_HEIGHT),
                false,
                true,
                "More circuit groups",
            );
            menus::Menu::default().anchored(&more, |ui| {
                for row in 0..fit.hidden {
                    let index = fit.hidden_index(row);
                    if menus::action(ui, self.entries[index].title.as_str(), true) {
                        self.selected = Some(index);
                    }
                }
            });
        }
        divider(ui);
    }

    pub(in crate::workbench) fn selected_path(&self) -> Option<&[usize]> {
        Some(&self.entries.get(self.selected?)?.path)
    }
}

impl Workbench {
    pub(in crate::workbench) fn open_definition_editor(
        &mut self,
        ctx: &Context,
        target: Arc<Module>,
    ) -> Result<(), String> {
        let existing = self
            .definition_tabs
            .entries
            .iter()
            .find_map(|edit| match &edit.source {
                DefinitionSource::Embedded(module) if Arc::ptr_eq(module, &target) => Some(edit.id),
                _ => None,
            });
        if let Some(id) = existing {
            self.select_definition_tab(Some(id));
            return Ok(());
        }
        let instances = instance_count(&self.circuit, &target);
        if !target.embedded
            || (instances == 0
                && !self
                    .embedded_modules()
                    .iter()
                    .any(|module| Arc::ptr_eq(module, &target)))
        {
            return Err("Edit a definition embedded in this document. Use Make unique to copy a file-backed definition here.".into());
        }
        let (circuit, id) = definition_draft(&target);
        let mut editor = Box::new(Self::headless(ctx, None));
        let title = target.path.to_string_lossy();
        editor.load(circuit, title.to_string(), None);
        editor.editing_definition = true;
        editor.last_definition_id = id;
        self.add_definition_tab(DefinitionSource::Embedded(target), editor);
        Ok(())
    }

    fn add_definition_tab(&mut self, source: DefinitionSource, mut editor: Box<Self>) {
        self.select_definition_tab(None);
        self.release_keyboard();
        self.release_control();
        editor.panels = self.panels;
        editor.read_clipboard = self.read_clipboard.clone();
        editor.subcircuit_document = Some(DefinitionDocument::default());
        self.definition_tabs.open(source, editor);
    }

    // One walk across N nodes and D reachable embedded definitions, then
    // O(T × R) revision lookup for T groups and R replacements. The walk
    // uses O(D) space and is skipped when no group or placement depends on it.
    pub(in crate::workbench) fn reconcile_definition_tabs(
        &mut self,
        revisions: &[DefinitionRevision],
    ) {
        let placing_embedded = self
            .placing_module
            .as_ref()
            .is_some_and(|module| module.embedded);
        if !placing_embedded
            && !self
                .definition_tabs
                .entries
                .iter()
                .any(|edit| matches!(edit.source, DefinitionSource::Embedded(_)))
        {
            return;
        }
        let live: HashMap<_, _> = self
            .embedded_modules()
            .into_iter()
            .map(|module| (Arc::as_ptr(&module), module))
            .collect();
        let replacement = |source: &Arc<Module>| {
            let source = Arc::as_ptr(source);
            revisions.iter().find_map(|(before, after)| {
                if before.as_ptr() == source {
                    live.get(&after.as_ptr())
                } else if after.as_ptr() == source {
                    live.get(&before.as_ptr())
                } else {
                    None
                }
            })
        };
        let mut recovered = false;
        let keep = |edit: &mut DefinitionEdit| {
            let DefinitionSource::Embedded(source) = &edit.source else {
                return true;
            };
            if live.contains_key(&Arc::as_ptr(source)) {
                return true;
            }
            if edit.editor.dirty() || edit.editor.has_dirty_subcircuit_tabs() {
                // The parent no longer contains the version this draft was
                // based on. Keep the work as a standalone, saveable copy.
                edit.source = DefinitionSource::Copy;
                edit.editor.editing_definition = false;
                edit.editor.title.push_str(" (draft copy)");
                edit.confirm_discard = false;
                edit.error = None;
                recovered = true;
                return true;
            }
            let Some(updated) = replacement(source) else {
                return false;
            };
            let (circuit, last_id) = definition_draft(updated);
            let editor = &mut edit.editor;
            let old = std::mem::replace(&mut editor.circuit, circuit);
            let positions = EditPositions::for_reuse(&old.nodes, &editor.circuit.nodes);
            editor.reconcile_module_tabs(positions, old.wires != editor.circuit.wires, revisions);
            editor.reconcile_definition_tabs(revisions);
            editor.select(None);
            editor.wire_start = None;
            editor.rebuild(false, None);
            editor.saved = editor.circuit.clone();
            editor.dirty_cache.set(Some(false));
            editor.history = Default::default();
            editor.definition_revisions.clear();
            editor.last_definition_id = last_id;
            edit.source = DefinitionSource::Embedded(updated.clone());
            true
        };
        self.definition_tabs.retain(keep);
        if placing_embedded
            && let Some(module) = &self.placing_module
            && !live.contains_key(&Arc::as_ptr(module))
        {
            if let Some(updated) = replacement(module) {
                self.placing_module = Some(updated.clone());
            } else {
                self.change_tool(Tool::Select);
            }
        }
        if recovered {
            self.notice = Some("Unapplied subcircuit changes were kept in a draft copy.".into());
        }
    }

    pub(in crate::workbench) fn has_dirty_subcircuit_tabs(&self) -> bool {
        self.definition_tabs
            .entries
            .iter()
            .any(|edit| edit.editor.dirty() || edit.editor.has_dirty_subcircuit_tabs())
    }

    pub(in crate::workbench) fn activate_workspace_group(&mut self, path: &[usize]) {
        let Some((&id, nested)) = path.split_first() else {
            self.select_definition_tab(None);
            return;
        };
        self.select_definition_tab(Some(id));
        if let Some(edit) = self.definition_tabs.active_mut()
            && edit.id == id
        {
            edit.editor.activate_workspace_group(nested);
        }
    }

    fn select_definition_tab(&mut self, id: Option<usize>) {
        let next = match id {
            Some(id) => {
                let Some(index) = self.definition_tabs.index_of(id) else {
                    return;
                };
                Some(index)
            }
            None => None,
        };
        if self.definition_tabs.active == next {
            return;
        }
        let current = self.innermost_editor();
        current.release_keyboard();
        current.release_control();
        self.definition_tabs.active = next;
    }

    // O(G + P) time and space for G open groups and P total path elements,
    // plus the cost of title copies and any dirty-state cache misses.
    pub(in crate::workbench) fn workspace_groups(&self) -> WorkspaceGroups {
        let mut groups = WorkspaceGroups::default();
        if !self.definition_tabs.entries.is_empty() {
            groups.entries.push(Group {
                path: Vec::new(),
                title: "Main circuit".into(),
                active: self.definition_tabs.active().is_none(),
                dirty: self.dirty(),
            });
            self.collect_workspace_groups(&mut groups, &mut Vec::new(), true);
        }
        groups
    }

    fn collect_workspace_groups(
        &self,
        groups: &mut WorkspaceGroups,
        path: &mut Vec<usize>,
        visible: bool,
    ) {
        for (index, edit) in self.definition_tabs.entries.iter().enumerate() {
            path.push(edit.id);
            let visible = visible && self.definition_tabs.active == Some(index);
            groups.entries.push(Group {
                path: path.clone(),
                title: edit.editor.title.clone(),
                active: visible && edit.editor.definition_tabs.active().is_none(),
                dirty: edit.editor.dirty(),
            });
            edit.editor.collect_workspace_groups(groups, path, visible);
            path.pop();
        }
    }

    pub(in crate::workbench) fn open_linked_definition_tab(
        &mut self,
        ctx: &Context,
        path: PathBuf,
    ) -> Result<(), String> {
        let existing = self
            .definition_tabs
            .entries
            .iter()
            .find_map(|edit| match &edit.source {
                DefinitionSource::File(existing) if *existing == path => Some(edit.id),
                _ => None,
            });
        if let Some(id) = existing {
            self.select_definition_tab(Some(id));
            return Ok(());
        }
        let mut editor = Box::new(Self::headless(ctx, None));
        editor.open_document(path.clone())?;
        self.add_definition_tab(DefinitionSource::File(path), editor);
        Ok(())
    }

    /// Open the selected definition in its own group, keeping the parent document.
    pub(in crate::workbench) fn open_module_group(&mut self, index: usize, ctx: &Context) {
        let Some(module) = self
            .visible_circuit()
            .nodes
            .get(index)
            .and_then(|node| node.module.clone())
            .filter(|module| !module.built_in)
        else {
            return;
        };
        if module.embedded {
            self.open_definition_copy(ctx, &module);
        } else if let Err(error) = self.open_linked_definition_tab(ctx, module.path.clone()) {
            self.notice = Some(error);
        }
    }

    pub(in crate::workbench) fn open_definition_copy(&mut self, ctx: &Context, module: &Module) {
        let mut editor = Box::new(Self::headless(ctx, None));
        let title = format!("{} copy", module.path.display());
        editor.load(module.circuit.clone(), title, None);
        self.add_definition_tab(DefinitionSource::Copy, editor);
    }

    /// The editor whose canvas is drawn: the deepest open definition edit,
    /// or the workbench itself.
    pub(in crate::workbench) fn innermost_editor(&mut self) -> &mut Self {
        match self.definition_tabs.active {
            Some(index) => self.definition_tabs.entries[index]
                .editor
                .innermost_editor(),
            None => self,
        }
    }

    pub(in crate::workbench) fn close_definition_editor(
        &mut self,
        apply: bool,
    ) -> Result<(), String> {
        let Some(edit) = self.definition_tabs.active_mut() else {
            return Err("No subcircuit definition is open for editing.".into());
        };
        if edit.editor.definition_tabs.active().is_some() {
            return edit.editor.close_definition_editor(apply);
        }
        if edit.editor.has_dirty_subcircuit_tabs() {
            return Err("Save or discard changes in this subcircuit’s other groups first.".into());
        }
        if apply && !self.save_definition_tab(DefinitionSave::Current)? {
            return Ok(());
        }
        self.definition_tabs.close_active();
        Ok(())
    }

    pub(super) fn save_definition_tab(&mut self, save: DefinitionSave) -> Result<bool, String> {
        let as_new = save == DefinitionSave::SaveAs;
        let edit = self.definition_tabs.active_mut().unwrap();
        let target = match &edit.source {
            DefinitionSource::Embedded(_) if !edit.editor.dirty() => return Ok(true),
            DefinitionSource::Embedded(target) => target.clone(),
            DefinitionSource::File(path) if !as_new && edit.editor.path.as_ref() == Some(path) => {
                let revised = linked_definition(&self.circuit, path)
                    .filter(|_| edit.editor.dirty())
                    .map(|target| {
                        revise_definition(
                            &self.circuit,
                            &target,
                            edit.editor.circuit.clone(),
                            Vec::new(),
                        )
                    })
                    .transpose()?;
                let saved = edit.editor.save_document_file(false);
                if saved && let Some((circuit, changes)) = revised {
                    self.install_definition_revision(circuit, changes.into_revisions().collect());
                }
                return Ok(saved);
            }
            DefinitionSource::File(_) | DefinitionSource::Copy => {
                let saved = edit.editor.save_document_file(as_new);
                if saved {
                    edit.source = DefinitionSource::Copy;
                }
                return Ok(saved);
            }
        };
        let draft = edit.editor.circuit.clone();
        let nested = edit.editor.definition_revisions.clone();
        let (circuit, changes) = revise_definition(&self.circuit, &target, draft, nested)?;
        let revisions: Vec<_> = changes.into_revisions().collect();
        let updated = revisions
            .iter()
            .find(|(old, _)| old.as_ptr() == Arc::as_ptr(&target))
            .and_then(|(_, new)| new.upgrade())
            .expect("the published circuit owns the replacement definition");
        self.definition_tabs.active_mut().unwrap().source = DefinitionSource::Embedded(updated);
        self.install_definition_revision(circuit, revisions);
        let edit = self.definition_tabs.active_mut().unwrap();
        edit.editor.saved = edit.editor.circuit.clone();
        edit.editor.dirty_cache.set(Some(false));
        edit.editor.definition_revisions.clear();
        Ok(true)
    }

    fn install_definition_revision(
        &mut self,
        circuit: Circuit,
        revisions: Vec<DefinitionRevision>,
    ) {
        if let Some(placing) = &mut self.placing_module
            && let Some(updated) = revisions.iter().find_map(|(old, new)| {
                (old.as_ptr() == Arc::as_ptr(placing))
                    .then(|| new.upgrade())
                    .flatten()
            })
        {
            *placing = updated;
        }
        if self.editing_definition {
            // The enclosing draft may be undone partway before it is applied.
            // Keep the individual transitions, including rebuilt definitions.
            self.definition_revisions.extend(revisions.iter().cloned());
        }
        self.edit_joining_wires(None, |parent| *parent = circuit, None, revisions);
        self.property = None;
    }

    pub(in crate::workbench) fn draw_definition_editor(
        &mut self,
        ui: &mut Ui,
        groups: &mut WorkspaceGroups,
    ) {
        let Some(edit) = self.definition_tabs.active_mut() else {
            return;
        };
        if edit.editor.definition_tabs.active().is_some() {
            edit.editor.draw_definition_editor(ui, groups);
            return;
        }
        let ctx = ui.ctx().clone();
        if ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if !edit.confirm_discard {
                edit.error = Some("Close the subcircuit editor before closing the window.".into());
            }
        }

        let controls = match edit.source {
            DefinitionSource::Embedded(_) => DefinitionControls::Apply,
            DefinitionSource::File(_) | DefinitionSource::Copy => DefinitionControls::Save,
        };
        let action = edit.editor.draw_workspace(ui, Some(controls), groups);
        let pending_save = edit
            .editor
            .subcircuit_document
            .as_mut()
            .and_then(|document| document.pending_save.take());
        let action = action.or(pending_save.map(|_| DefinitionAction::Save));
        let action = match action {
            Some(DefinitionAction::Close) if edit.editor.has_dirty_subcircuit_tabs() => {
                edit.error =
                    Some("Save or discard changes in this subcircuit’s other groups first.".into());
                None
            }
            Some(DefinitionAction::Close) if edit.editor.dirty() => {
                edit.confirm_discard = true;
                None
            }
            action => action,
        };
        let action = if edit.confirm_discard {
            let dialog =
                egui::Modal::new(egui::Id::new("discard subcircuit changes")).show(&ctx, |ui| {
                    ui.heading("Discard the changes?");
                    ui.label("This subcircuit has unapplied changes.");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        (
                            ui.button("Keep editing").clicked(),
                            ui.button("Discard changes").clicked(),
                        )
                    })
                    .inner
                });
            let (keep, discard) = dialog.inner;
            if keep || discard || dialog.should_close() {
                edit.confirm_discard = false;
            }
            discard.then_some(DefinitionAction::Close)
        } else if let Some(error) = &edit.error {
            let dialog =
                egui::Modal::new(egui::Id::new("subcircuit edit error")).show(&ctx, |ui| {
                    ui.set_width(360.0);
                    warning(ui, error);
                    ui.button("OK").clicked()
                });
            if dialog.inner || dialog.should_close() {
                edit.error = None;
            }
            None
        } else {
            action
        };
        if let Some(action) = action {
            let result = match action {
                DefinitionAction::Save => self
                    .save_definition_tab(pending_save.unwrap_or(DefinitionSave::Current))
                    .map(|_| ()),
                DefinitionAction::Close => self.close_definition_editor(false),
            };
            if let Err(error) = result {
                self.definition_tabs.active_mut().unwrap().error = Some(error);
            }
            ctx.request_repaint();
        }
    }
}
