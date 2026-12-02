//! Definition edits and extraction shared by the editor and MCP.
use super::{
    Align, Arc, Circuit, Context, Icon, Key, Kind, Layout, MINT, MINT_BG, MUTED, Module, Node,
    PathBuf, Rect, RichText, Selected, Sense, Tool, Ui, Workbench, bar_button_sized, egui, section,
    text, vec2,
};
use crate::circuit::EditPositions;
use crate::subcircuit::ModuleSetting;
use crate::widgets::{TAB_HEIGHT, TabFace, TabStrip, hint, warning};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

mod definitions;
mod extraction;
#[cfg(test)]
mod tests;

pub(super) use definitions::{DefinitionRevision, DefinitionUse};
use definitions::{
    definition_usage, embedded_definitions, instance_count, linked_definition,
    revise_definition,
};
use extraction::InvalidName;
pub(super) use extraction::{Extraction, PortDirection};

#[derive(Default)]
pub(super) struct DialogTextField {
    request_focus: bool,
    composing: bool,
}

impl DialogTextField {
    pub(super) fn focused() -> Self {
        Self {
            request_focus: true,
            composing: false,
        }
    }

    /// Draws a single-line field and reports deliberate Return confirmation.
    /// For E input events, the keyboard check takes O(E) time and O(1) space.
    pub(super) fn show(&mut self, ui: &mut Ui, edit: egui::TextEdit<'_>) -> bool {
        // The text edit must process an entire composition frame without a
        // Return event surrendering focus before the committed text arrives.
        let field = ui.add(edit.return_key(None));
        if std::mem::take(&mut self.request_focus) {
            field.request_focus();
            return false;
        }
        if !field.has_focus() {
            self.composing = false;
            return false;
        }
        let gained_focus = field.gained_focus();
        ui.input_mut(|input| {
            let mut composition_frame = self.composing;
            let mut confirm = false;
            for event in &input.events {
                match event {
                    egui::Event::Ime(egui::ImeEvent::Preedit { text, .. })
                        if !matches!(text.as_str(), "\n" | "\r") =>
                    {
                        self.composing = !text.is_empty();
                        composition_frame |= self.composing;
                    }
                    egui::Event::Ime(egui::ImeEvent::Commit(text))
                        if !matches!(text.as_str(), "\n" | "\r") =>
                    {
                        self.composing = false;
                        composition_frame |= !text.is_empty();
                    }
                    egui::Event::Key {
                        key: Key::Enter,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } if modifiers.matches_logically(egui::Modifiers::NONE) => confirm = true,
                    _ => {}
                }
            }
            input.consume_key(egui::Modifiers::NONE, Key::Enter);
            confirm && !composition_frame && !gained_focus
        })
    }
}

pub(super) struct ExtractionDialog {
    original: Circuit,
    draft: Extraction,
    name: String,
    names: Vec<String>,
    /// Names of the definitions already embedded in the document.
    taken: BTreeSet<String>,
    components: usize,
    wires: usize,
    name_field: DialogTextField,
    error: Option<String>,
}

pub(super) enum DefinitionAction {
    Apply,
    Close,
}

#[derive(Clone, Copy)]
pub(super) enum DefinitionControls {
    Apply,
    Save,
}

enum DefinitionSource {
    Embedded(Arc<Module>),
    File(PathBuf),
    Copy,
}

pub(super) struct DefinitionEdit {
    id: usize,
    source: DefinitionSource,
    pub(super) editor: Box<Workbench>,
    /// The editor was closed with unapplied changes.
    confirm_discard: bool,
    error: Option<String>,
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
pub(super) struct WorkspaceGroups {
    entries: Vec<Group>,
    selected: Option<usize>,
}

impl WorkspaceGroups {
    // O(G + P + L) time and O(L) space for G groups, P path elements, and L
    // title characters across the groups drawn.
    pub(super) fn draw(&mut self, ui: &mut Ui) {
        if self.entries.len() < 2 {
            return;
        }
        let active = self.entries.iter().position(|group| group.active).unwrap_or(0);
        let fit = TabStrip::fit(
            self.entries.len(),
            active,
            (ui.available_width() * 0.52).min(430.0),
            34.0,
        );
        let (strip, _) = ui.allocate_exact_size(
            vec2(fit.width * fit.visible as f32, TAB_HEIGHT),
            Sense::hover(),
        );
        for slot in 0..fit.visible {
            let index = fit.visible_index(slot);
            let group = &self.entries[index];
            let caption = if group.dirty {
                Cow::Owned(format!("{} *", group.title))
            } else {
                Cow::Borrowed(group.title.as_str())
            };
            let subcircuit = !group.path.is_empty();
            let rect = Rect::from_min_size(
                strip.min + vec2(slot as f32 * fit.width, 0.0),
                vec2(fit.width, TAB_HEIGHT),
            );
            let id = ui.id().with(("circuit group", &group.path));
            let response = TabFace {
                title: &caption,
                active: group.active,
                subcircuit,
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
        }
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
            egui::Popup::menu(&more).show(|ui| {
                for row in 0..fit.hidden {
                    let index = fit.hidden_index(row);
                    if ui.button(&self.entries[index].title).clicked() {
                        self.selected = Some(index);
                        ui.close();
                    }
                }
            });
        }
        super::divider(ui);
    }

    pub(super) fn selected_path(&self) -> Option<&[usize]> {
        Some(&self.entries.get(self.selected?)?.path)
    }
}

/// `count` followed by `noun`, pluralized with an s.
pub(super) fn counted(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

/// `name` cut to `limit` characters, with an ellipsis when it was longer.
pub(super) fn elided(name: &str, limit: usize) -> std::borrow::Cow<'_, str> {
    match name.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", &name[..end]).into(),
        None => name.into(),
    }
}

/// A button for the action that completes a dialog or an edit.
pub(super) fn primary_button(ui: &mut Ui, enabled: bool, title: &str) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(title).color(MINT)).fill(MINT_BG),
    )
}

fn unique_name(names: &mut BTreeSet<String>, base: &str) -> String {
    if names.insert(base.into()) {
        return base.into();
    }
    (2..)
        .find_map(|suffix| {
            let candidate = format!("{base} {suffix}");
            names.insert(candidate.clone()).then_some(candidate)
        })
        .unwrap()
}

impl Workbench {
    pub(super) fn embedded_modules(&self) -> Vec<Arc<Module>> {
        embedded_definitions(&self.circuit)
    }

    pub(super) fn definition_usage(&self) -> Vec<DefinitionUse> {
        definition_usage(&self.circuit)
    }

    /// Instances of `target` in the expanded hierarchy of the document.
    pub(super) fn definition_instances(&self, target: &Arc<Module>) -> usize {
        instance_count(&self.circuit, target)
    }

    /// Drop a definition that no component uses from the document.
    pub(super) fn remove_unused_definition(&mut self, target: &Arc<Module>) -> Result<(), String> {
        let removable = self
            .definition_usage()
            .iter()
            .any(|usage| usage.removable && Arc::ptr_eq(&usage.module, target));
        if !removable {
            return Err(if self.definition_instances(target) > 0 {
                format!(
                    "{} is still in use. Remove its instances first.",
                    target.path.display()
                )
            } else {
                format!(
                    "Another definition in this document contains {}.",
                    target.path.display()
                )
            });
        }
        if self
            .placing_module
            .as_ref()
            .is_some_and(|module| Arc::ptr_eq(module, target))
        {
            self.change_tool(Tool::Select);
        }
        self.edit(|circuit| {
            circuit
                .subcircuits
                .retain(|module| !Arc::ptr_eq(module, target));
        });
        Ok(())
    }

    pub(super) fn embedded_module(&self, name: &str) -> Result<Arc<Module>, String> {
        let mut matches = self
            .embedded_modules()
            .into_iter()
            .filter(|module| module.path.to_string_lossy() == name);
        let module = matches
            .next()
            .ok_or_else(|| format!("No embedded subcircuit named {name}."))?;
        if matches.next().is_some() {
            return Err(format!(
                "Several definitions are named {name}. Save and reopen to assign distinct names."
            ));
        }
        Ok(module)
    }

    pub(super) fn open_definition_editor(
        &mut self,
        ctx: &Context,
        target: Arc<Module>,
    ) -> Result<(), String> {
        let existing = self.definition_tabs().find_map(|edit| match &edit.source {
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

    fn add_definition_tab(
        &mut self,
        source: DefinitionSource,
        mut editor: Box<Self>,
    ) {
        self.select_definition_tab(None);
        self.release_keyboard();
        self.release_control();
        editor.panels = self.panels;
        editor.read_clipboard = self.read_clipboard.clone();
        editor.subcircuit_document = true;
        let id = self.next_definition_tab;
        self.next_definition_tab += 1;
        self.definition_edit = Some(DefinitionEdit {
            id,
            source,
            editor,
            confirm_discard: false,
            error: None,
        });
    }

    fn definition_tabs(&self) -> impl Iterator<Item = &DefinitionEdit> {
        self.definition_edit.iter().chain(&self.other_definitions)
    }

    // One walk across N nodes and D reachable embedded definitions, then
    // O(T × R) revision lookup for T groups and R replacements. The walk
    // uses O(D) space and is skipped when no group or placement depends on it.
    pub(super) fn reconcile_definition_tabs(&mut self, revisions: &[DefinitionRevision]) {
        let placing_embedded = self.placing_module.as_ref().is_some_and(|module| module.embedded);
        if !placing_embedded
            && !self.definition_tabs().any(|edit| matches!(edit.source, DefinitionSource::Embedded(_)))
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
        let mut keep = |edit: &mut DefinitionEdit| {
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
        if let Some(active) = &mut self.definition_edit
            && !keep(active)
        {
            self.definition_edit = None;
        }
        self.other_definitions.retain_mut(keep);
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

    pub(super) fn has_dirty_subcircuit_tabs(&self) -> bool {
        self.definition_tabs().any(|edit| {
            edit.editor.dirty() || edit.editor.has_dirty_subcircuit_tabs()
        })
    }

    pub(super) fn activate_workspace_group(&mut self, path: &[usize]) {
        let Some((&id, nested)) = path.split_first() else {
            self.select_definition_tab(None);
            return;
        };
        self.select_definition_tab(Some(id));
        if let Some(edit) = &mut self.definition_edit
            && edit.id == id
        {
            edit.editor.activate_workspace_group(nested);
        }
    }

    fn select_definition_tab(&mut self, next: Option<usize>) {
        if self.definition_edit.as_ref().map(|edit| edit.id) == next {
            return;
        }
        let incoming = match next {
            Some(id) => {
                let Some(index) = self.other_definitions.iter().position(|edit| edit.id == id)
                else {
                    return;
                };
                Some(self.other_definitions.remove(index))
            }
            None => None,
        };
        let current = self.innermost_editor();
        current.release_keyboard();
        current.release_control();
        if let Some(edit) = self.definition_edit.take() {
            self.other_definitions.push(edit);
        }
        self.definition_edit = incoming;
    }

    // O(G log G + P) time for G open groups and P total path elements, and
    // O(G + P) space for their menu entries (plus the cost of dirty-state cache misses).
    pub(super) fn workspace_groups(&self) -> WorkspaceGroups {
        let mut groups = WorkspaceGroups::default();
        if self.definition_edit.is_some() || !self.other_definitions.is_empty() {
            groups.entries.push(Group {
                path: Vec::new(),
                title: "Main circuit".into(),
                active: self.definition_edit.is_none(),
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
        let mut edits: Vec<_> = self.definition_tabs().collect();
        edits.sort_unstable_by_key(|edit| edit.id);
        for edit in edits {
            path.push(edit.id);
            let visible = visible && self.definition_edit.as_ref().is_some_and(|active| active.id == edit.id);
            groups.entries.push(Group {
                path: path.clone(),
                title: edit.editor.title.clone(),
                active: visible && edit.editor.definition_edit.is_none(),
                dirty: edit.editor.dirty(),
            });
            edit.editor.collect_workspace_groups(groups, path, visible);
            path.pop();
        }
    }

    pub(super) fn open_linked_definition_tab(
        &mut self,
        ctx: &Context,
        path: PathBuf,
    ) -> Result<(), String> {
        let existing = self.definition_tabs().find_map(|edit| match &edit.source {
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

    pub(super) fn open_definition_copy(&mut self, ctx: &Context, module: &Module) {
        let mut editor = Box::new(Self::headless(ctx, None));
        let title = format!("{} copy", module.path.display());
        editor.load(module.circuit.clone(), title, None);
        self.add_definition_tab(DefinitionSource::Copy, editor);
    }

    /// The editor whose canvas is drawn: the deepest open definition edit,
    /// or the workbench itself.
    pub(super) fn innermost_editor(&mut self) -> &mut Self {
        match self.definition_edit {
            Some(ref mut edit) => edit.editor.innermost_editor(),
            None => self,
        }
    }

    pub(super) fn close_definition_editor(&mut self, apply: bool) -> Result<(), String> {
        let Some(edit) = self.definition_edit.as_mut() else {
            return Err("No subcircuit definition is open for editing.".into());
        };
        if edit.editor.definition_edit.is_some() {
            return edit.editor.close_definition_editor(apply);
        }
        if edit.editor.has_dirty_subcircuit_tabs() {
            return Err("Save or discard changes in this subcircuit’s other groups first.".into());
        }
        if apply && !self.save_definition_tab(false)? {
            return Ok(());
        }
        self.definition_edit = None;
        Ok(())
    }

    fn save_definition_tab(&mut self, as_new: bool) -> Result<bool, String> {
        let edit = self.definition_edit.as_mut().unwrap();
        let target = match &edit.source {
            DefinitionSource::Embedded(_) if !edit.editor.dirty() => return Ok(true),
            DefinitionSource::Embedded(target) => target.clone(),
            DefinitionSource::File(path) if !as_new && edit.editor.path.as_ref() == Some(path) => {
                let revised = linked_definition(&self.circuit, path)
                    .filter(|_| edit.editor.dirty())
                    .map(|target| revise_definition(
                        &self.circuit, &target, edit.editor.circuit.clone(), Vec::new(),
                    ))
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
        self.definition_edit.as_mut().unwrap().source = DefinitionSource::Embedded(updated);
        self.install_definition_revision(circuit, revisions);
        let edit = self.definition_edit.as_mut().unwrap();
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
                (old.as_ptr() == Arc::as_ptr(placing)).then(|| new.upgrade()).flatten()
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

    pub(super) fn make_definition_unique(&mut self, index: usize) -> Result<(), String> {
        let mut instance = self.circuit.nodes[index].clone();
        let source = instance
            .module
            .as_ref()
            .filter(|module| !module.built_in)
            .ok_or("Select a user subcircuit to make unique.")?;
        let mut names = self
            .embedded_modules()
            .iter()
            .map(|module| module.path.to_string_lossy().into_owned())
            .collect();
        let stem = source
            .path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("Subcircuit");
        let name = unique_name(&mut names, &format!("{stem} copy"));
        let mut definition = (**source).clone();
        definition.path = PathBuf::from(&name);
        definition.embedded = true;
        instance.original_id = name.clone();
        let definition = Arc::new(definition);
        instance.module = Some(definition.clone());
        self.edit(|circuit| {
            circuit.set_node(index, instance);
            circuit.subcircuits.push(definition);
        });
        self.notice = Some(format!("This instance now has its own definition, {name}."));
        Ok(())
    }

    pub(super) fn author_module_setting(&mut self, ui: &mut Ui, node: &mut Node) {
        let kind = if self.editing_definition
            && matches!(node.kind, Kind::Input | Kind::Output | Kind::Clock)
        {
            ModuleSetting::Port as fn(u64) -> ModuleSetting
        } else if node.kind == Kind::Constant {
            ModuleSetting::Parameter as fn(u64) -> ModuleSetting
        } else {
            return;
        };
        let title = if node.kind == Kind::Constant {
            "Expose value as parameter"
        } else {
            "Public pin"
        };
        let mut checked = node.module_setting.is_some();
        if ui.checkbox(&mut checked, title).changed() {
            if checked {
                let latest = self
                    .circuit
                    .nodes
                    .iter()
                    .filter_map(|node| node.port_id().or_else(|| node.parameter_id()))
                    .max()
                    .unwrap_or(0);
                if let Some(next) = latest.max(self.last_definition_id).checked_add(1) {
                    self.last_definition_id = next;
                    node.module_setting = Some(Arc::new(kind(next)));
                }
            } else {
                node.module_setting = None;
            }
        }
    }

    pub(super) fn draw_definition_editor(&mut self, ui: &mut Ui, groups: &mut WorkspaceGroups) {
        let Some(edit) = self.definition_edit.as_mut() else {
            return;
        };
        if edit.editor.definition_edit.is_some() {
            edit.editor.draw_definition_editor(ui, groups);
            return;
        }
        let ctx = ui.ctx().clone();
        if ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if !edit.confirm_discard {
                edit.error =
                    Some("Close the subcircuit editor before closing the window.".into());
            }
        }

        let controls = match edit.source {
            DefinitionSource::Embedded(_) => DefinitionControls::Apply,
            DefinitionSource::File(_) | DefinitionSource::Copy => DefinitionControls::Save,
        };
        let action = edit.editor.draw_workspace(ui, Some(controls), groups);
        let save_as = edit.editor.subcircuit_save.take();
        let action = action.or(save_as.map(|_| DefinitionAction::Apply));
        let action = match action {
            Some(DefinitionAction::Close) if edit.editor.has_dirty_subcircuit_tabs() => {
                edit.error = Some("Save or discard changes in this subcircuit’s other groups first.".into());
                None
            }
            Some(DefinitionAction::Close) if edit.editor.dirty() => {
                edit.confirm_discard = true;
                None
            }
            action => action,
        };
        let action = if edit.confirm_discard {
            let dialog = egui::Modal::new(egui::Id::new("discard subcircuit changes"))
                .show(&ctx, |ui| {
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
            let dialog = egui::Modal::new(egui::Id::new("subcircuit edit error")).show(&ctx, |ui| {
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
                DefinitionAction::Apply => self.save_definition_tab(save_as.unwrap_or(false)).map(|_| ()),
                DefinitionAction::Close => self.close_definition_editor(false),
            };
            if let Err(error) = result {
                self.definition_edit.as_mut().unwrap().error = Some(error);
            }
            ctx.request_repaint();
        }
    }

    // O(N) time and O(1) auxiliary space for N selected components.
    pub(super) fn can_extract_selection(&self) -> bool {
        self.region.nodes.len() >= 2
            && self.module_view().is_none()
            && self.circuit.analog.is_none()
            // Public pins and exposed parameters stay in their definition.
            && self.region.nodes.iter().all(|&index| {
                self.circuit.nodes.get(index).is_some_and(|node| {
                    node.port_id().is_none() && node.parameter_id().is_none()
                })
            })
    }

    pub(super) fn start_extraction(&mut self) {
        if !self.can_extract_selection() {
            return;
        }
        let region = self.selection();
        match Extraction::prepare(&self.circuit, &region) {
            Ok(draft) => {
                let taken: BTreeSet<_> = self
                    .embedded_modules()
                    .iter()
                    .map(|module| module.path.to_string_lossy().into_owned())
                    .collect();
                self.extraction = Some(ExtractionDialog {
                    original: self.circuit.clone(),
                    names: draft.names(),
                    draft,
                    name: unique_name(&mut taken.clone(), "Subcircuit"),
                    taken,
                    components: region.nodes.len(),
                    wires: region.wires.len(),
                    name_field: DialogTextField::focused(),
                    error: None,
                })
            }
            Err(message) => self.notice = Some(message),
        }
    }

    pub(super) fn publish_extraction(&mut self, circuit: Circuit, index: usize) {
        self.edit(|parent| *parent = circuit);
        self.change_tool(Tool::Select);
        self.select(Some(Selected::Node(index)));
    }

    pub(super) fn extraction_dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.extraction.take() else {
            return;
        };
        let mut create = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::new("extract subcircuit")).show(ctx, |ui| {
            ui.set_width(388.0);
            ui.heading("Create subcircuit");
            text(
                ui,
                format!(
                    "{} and {} become one reusable block.",
                    counted(dialog.components, "component"),
                    counted(dialog.wires, "wire segment"),
                ),
                12.0,
                MUTED,
            );
            ui.add_space(6.0);
            section(ui, "NAME");
            let confirmed = dialog.name_field.show(
                ui,
                egui::TextEdit::singleline(&mut dialog.name)
                    .hint_text("Name of the block")
                    .desired_width(f32::INFINITY),
            );
            let name = dialog.name.trim();
            if dialog.taken.contains(name) {
                hint(
                    ui,
                    format!(
                        "{name} is already in this document. The block will be named {}.",
                        unique_name(&mut dialog.taken.clone(), name)
                    ),
                );
            }
            ui.add_space(6.0);
            section(ui, "PUBLIC PINS");
            if dialog.names.is_empty() {
                text(
                    ui,
                    "No connection crosses the selection, so the block has no pins.",
                    12.0,
                    MUTED,
                );
            }
            egui::ScrollArea::vertical()
                .max_height(280.0)
                .show(ui, |ui| {
                    for (port, name) in dialog.draft.ports().zip(&mut dialog.names) {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(name).desired_width(210.0));
                            let direction = match port.direction {
                                PortDirection::Input => "Input",
                                PortDirection::Output => "Output",
                                PortDirection::Bidirectional => "In/out",
                            };
                            let width = counted(usize::from(port.bits), "bit");
                            text(ui, format!("{direction} · {width}"), 12.0, MUTED);
                        });
                    }
                });
            let issue = dialog.issue();
            if let Some(problem) = issue.as_ref().or(dialog.error.as_ref()) {
                ui.add_space(2.0);
                warning(ui, problem);
            }
            ui.add_space(6.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                create = primary_button(ui, issue.is_none(), "Create subcircuit").clicked()
                    || (issue.is_none() && confirmed);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if create && !cancel {
            if dialog.original != self.circuit {
                self.notice = Some("The circuit changed. Select the region again.".into());
                return;
            }
            // Keep the editable preview open if validation fails.
            match dialog.draft.clone().finish(&dialog.name, &dialog.names) {
                Ok((circuit, index)) => {
                    self.publish_extraction(circuit, index);
                    return;
                }
                Err(error) => dialog.error = Some(error),
            }
        }
        if !cancel && !response.should_close() {
            self.extraction = Some(dialog);
        }
    }
}

impl ExtractionDialog {
    /// What keeps the current names from making a definition.
    fn issue(&self) -> Option<String> {
        match self.draft.validate_names(&self.name, &self.names).err()? {
            InvalidName::EmptyDefinition => Some("Name the subcircuit.".into()),
            InvalidName::PathSeparator => Some("The name cannot contain / or \\.".into()),
            InvalidName::PinCount => Some("Supply one name per public pin.".into()),
            InvalidName::EmptyPin => Some("Name every pin.".into()),
            InvalidName::DuplicatePin(pin) => Some(format!(
                "Two pins are named {pin}. Give each pin its own name."
            )),
        }
    }
}
