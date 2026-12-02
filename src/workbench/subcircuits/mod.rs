//! Definition edits and extraction shared by the editor and MCP.
use super::{
    Align, Arc, Circuit, Context, Key, Kind, Layout, MINT, MINT_BG, MUTED, Module, Node,
    PathBuf, RichText, Selected, Tool, Ui, Workbench, egui, section, text,
};
use crate::subcircuit::ModuleSetting;
use crate::widgets::{hint, warning};
use std::collections::BTreeSet;

mod definitions;
mod extraction;
mod workspace;
#[cfg(test)]
mod tests;

pub(super) use definitions::{DefinitionRevision, DefinitionUse};
use definitions::{definition_usage, embedded_definitions, instance_count};
pub(super) use workspace::{DefinitionAction, DefinitionControls, DefinitionTabs, WorkspaceGroups};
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
