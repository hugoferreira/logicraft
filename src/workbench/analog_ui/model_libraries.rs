use super::{
    Context, MUTED, ORANGE, RichText, Ui, egui, inspector_card, op_amp_inspector, section,
    semiconductor_inspector, text, vec2,
};
use crate::storage::model_library::{Catalog, Family, Model};
use crate::widgets::Property;

#[derive(Default)]
pub(in crate::workbench) struct Panel {
    pub(in crate::workbench) catalog: Catalog,
    open: bool,
    library: usize,
    family: Option<Family>,
    component: Option<Model>,
    draft: Option<Draft>,
    new_library: Option<String>,
    notice: Option<String>,
}

struct Draft {
    library: usize,
    existing: Option<Model>,
    name: String,
    model: Model,
}

impl Panel {
    pub(crate) fn open(&mut self) {
        self.open = true;
        self.component = None;
        self.family = None;
        self.draft = None;
        self.notice = None;
    }

    pub(in crate::workbench) fn show_library(&mut self, library: Option<usize>) {
        if !self.open {
            self.open();
        }
        if let Some(library) = library.filter(|&library| library != self.library) {
            self.library = library;
            self.draft = None;
        }
    }

    pub(in crate::workbench) fn reload(&mut self) {
        self.catalog.reload();
        self.library = 0;
        self.draft = None;
        self.notice = None;
    }

    pub(crate) fn controls(&mut self, ui: &mut Ui, mut model: Model) -> Model {
        let family = model.family();
        let mut matched = self.catalog.find(model);
        let selected = matched.filter(|preset| preset.model == model);
        Property::inspector("Model preset").menu(
            ui,
            selected.map_or("Custom", |preset| preset.name.as_str()),
            |ui| {
                for library in self.catalog.iter() {
                    let mut entries = library
                        .presets
                        .iter()
                        .filter(|preset| preset.model.family() == family)
                        .peekable();
                    if entries.peek().is_some() {
                        ui.label(RichText::new(&library.name).size(10.0).color(MUTED));
                        for preset in entries {
                            if ui
                                .selectable_label(model == preset.model, &preset.name)
                                .clicked()
                            {
                                model = preset.model;
                                matched = Some(preset);
                            }
                        }
                    }
                }
            },
        );
        let open = ui
            .horizontal_wrapped(|ui| {
                if let Some(preset) = matched.filter(|preset| preset.model != model)
                    && ui
                        .small_button("Reset preset")
                        .on_hover_text(format!("Apply the current {} revision", preset.name))
                        .clicked()
                {
                    model = preset.model;
                }
                ui.small_button("Model libraries…").clicked()
            })
            .inner;
        if open {
            self.open_for(model);
        }
        model
    }

    fn open_for(&mut self, model: Model) {
        self.open();
        self.component = Some(model);
        self.family = Some(model.family());
        if let Some((library, _)) = self.catalog.locate(model) {
            self.library = library;
        }
    }

    pub(crate) fn show(&mut self, ctx: &Context) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        egui::Window::new("Model libraries")
            .open(&mut open)
            .default_size(vec2(680.0, 510.0))
            .min_width(450.0)
            .show(ctx, |ui| self.window(ui));
        self.open = open;
    }

    fn window(&mut self, ui: &mut Ui) {
        let name = self.catalog.get(self.library).map_or_else(
            || "Choose library".to_owned(),
            |library| library.name.clone(),
        );
        let previous = self.library;
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_label("Library")
                .selected_text(name)
                .show_ui(ui, |ui| {
                    for (index, library) in self.catalog.iter().enumerate() {
                        ui.selectable_value(&mut self.library, index, &library.name);
                    }
                });
            if ui.button("New library").clicked() {
                self.new_library = Some(String::new());
            }
            if ui.button("Import JSON").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Model library", &["json"])
                    .pick_file()
            {
                match self.catalog.import(&path) {
                    Ok(index) => {
                        self.library = index;
                        self.notice = None;
                    }
                    Err(error) => self.notice = Some(error.to_string()),
                }
            }
            if ui
                .add_enabled(
                    !Catalog::is_bundled(self.library),
                    egui::Button::new("Export JSON"),
                )
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Model library", &["json"])
                    .set_file_name("model-library.json")
                    .save_file()
            {
                self.notice = self
                    .catalog
                    .export(self.library, &path)
                    .err()
                    .map(|error| error.to_string());
            }
            if ui.button("Reload JSON").clicked() {
                self.reload();
            }
        });
        if previous != self.library {
            self.draft = None;
        }
        if let Some(mut name) = self.new_library.take() {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut name).hint_text("Library name"));
                if ui.button("Create library").clicked() {
                    match self.catalog.create(&name) {
                        Ok(index) => {
                            self.library = index;
                            self.draft = None;
                            self.notice = None;
                        }
                        Err(error) => {
                            self.notice = Some(error.to_string());
                            self.new_library = Some(name);
                        }
                    }
                } else if !ui.button("Cancel").clicked() {
                    self.new_library = Some(name);
                }
            });
        }
        if let Some(message) = &self.notice {
            text(ui, message, 12.0, ORANGE);
        }
        if !self.catalog.errors.is_empty() {
            egui::CollapsingHeader::new("Libraries with load errors").show(ui, |ui| {
                for message in &self.catalog.errors {
                    text(ui, message.to_string(), 12.0, ORANGE);
                }
            });
        }
        if Catalog::is_bundled(self.library) {
            ui.label(
                RichText::new("Bundled library · copy a preset to edit it")
                    .size(11.0)
                    .color(MUTED),
            );
        }
        ui.separator();
        ui.columns(2, |columns| {
            let [list, detail] = columns else {
                unreachable!()
            };
            self.preset_list(list);
            self.editor(detail);
        });
    }

    fn preset_list(&mut self, ui: &mut Ui) {
        Property::settings("Device family").choice(
            ui,
            &mut self.family,
            std::iter::once((None, "All")).chain(
                Family::ALL
                    .into_iter()
                    .map(|family| (Some(family), family.label())),
            ),
        );
        ui.horizontal_wrapped(|ui| {
            if ui.button("New preset").clicked() {
                let family = self
                    .family
                    .or_else(|| self.component.map(Model::family))
                    .unwrap_or(Family::OpAmp);
                self.copy_preset(String::new(), family.default_model());
            }
            if let Some(model) = self.component
                && ui.button("Save component as preset").clicked()
            {
                self.copy_preset(String::new(), model);
            }
        });
        let mut action = None;
        egui::ScrollArea::vertical()
            .id_salt("preset list")
            .max_height(370.0)
            .show(ui, |ui| {
                if let Some(library) = self.catalog.get(self.library) {
                    for preset in &library.presets {
                        if self
                            .family
                            .is_some_and(|family| family != preset.model.family())
                        {
                            continue;
                        }
                        ui.push_id((preset.model.family(), preset.model.id()), |ui| {
                            ui.horizontal(|ui| {
                                let read_only = Catalog::is_bundled(self.library);
                                if ui
                                    .small_button(if read_only { "Copy" } else { "Edit" })
                                    .clicked()
                                {
                                    action = Some((preset.name.clone(), preset.model, read_only));
                                }
                                ui.label(format!(
                                    "{} · {}",
                                    preset.name,
                                    preset.model.family().label()
                                ));
                            });
                        });
                    }
                }
            });
        if let Some((name, model, read_only)) = action {
            if read_only {
                self.copy_preset(name, model);
            } else {
                self.draft = Some(Draft {
                    library: self.library,
                    existing: Some(model),
                    name,
                    model,
                });
            }
        }
    }

    fn copy_preset(&mut self, name: String, model: Model) {
        let target = if Catalog::is_bundled(self.library) {
            self.catalog
                .first_user()
                .map_or_else(|| self.catalog.create("My models"), Ok)
        } else {
            Ok(self.library)
        };
        match target {
            Ok(library) => {
                self.draft = Some(Draft {
                    library,
                    existing: None,
                    name,
                    model,
                });
                self.notice = None;
            }
            Err(error) => self.notice = Some(error.to_string()),
        }
    }

    fn editor(&mut self, ui: &mut Ui) {
        let Some(mut draft) = self.draft.take() else {
            return;
        };
        ui.label(RichText::new(format!("{} preset", draft.model.family().label())).strong());
        Property::settings("Name").text(ui, &mut draft.name, "Preset name");
        if draft.existing.is_none() {
            let selected = self
                .catalog
                .get(draft.library)
                .map_or("Choose library", |library| library.name.as_str());
            Property::settings("Save to").menu(ui, selected, |ui| {
                for (index, library) in self
                    .catalog
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| !Catalog::is_bundled(*index))
                {
                    ui.selectable_value(&mut draft.library, index, &library.name);
                }
            });
        }
        egui::ScrollArea::vertical()
            .id_salt("preset fields")
            .max_height(310.0)
            .show(ui, |ui| match &mut draft.model {
                Model::OpAmp(model) => op_amp_inspector::effects(ui, model),
                Model::Semiconductor(model) => {
                    section(ui, "MODEL PROPERTIES");
                    inspector_card(ui, |ui| semiconductor_inspector::base_fields(ui, model));
                    semiconductor_inspector::effects(ui, model);
                }
            });
        let mut keep = true;
        ui.horizontal(|ui| {
            if ui.button("Save preset").clicked() {
                match self.catalog.put_preset(
                    draft.library,
                    draft.existing,
                    &draft.name,
                    draft.model,
                ) {
                    Ok(_) => {
                        self.library = draft.library;
                        self.notice = None;
                        keep = false;
                    }
                    Err(error) => self.notice = Some(error.to_string()),
                }
            }
            if ui.button("Cancel").clicked() {
                keep = false;
            }
        });
        if keep {
            self.draft = Some(draft);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{PointerButton, Pos2, Rect};

    #[test]
    fn inspector_opens_library_editor_and_saves_a_copy() {
        let directory = tempfile::tempdir().unwrap();
        let mut panel = Panel {
            catalog: Catalog::load(Some(directory.path().to_owned())),
            ..Panel::default()
        };
        let ctx = Context::default();
        let component = Family::OpAmp.default_model();
        let render = |panel: &mut Panel, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 680.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.scope(|ui| {
                        ui.set_width(213.0);
                        assert_eq!(panel.controls(ui, component), component);
                    });
                    panel.show(ui.ctx());
                },
            );
            output.textures_delta.clear();
            output
        };
        let click = |panel: &mut Panel, label: &str| {
            let output = render(panel, Vec::new());
            let pos = output
                .shapes
                .iter()
                .find_map(|entry| match &entry.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing {label}"));
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            render(panel, vec![egui::Event::PointerMoved(pos), button(true)]);
            render(panel, vec![button(false)]);
        };
        click(&mut panel, "Model libraries…");
        assert!(panel.open);
        render(&mut panel, Vec::new());
        click(&mut panel, "Copy");
        assert!(panel.draft.is_some());
        click(&mut panel, "Save preset");
        assert!(panel.draft.is_none());
        let reopened = Catalog::load(Some(directory.path().to_owned()));
        let library = reopened.get(reopened.first_user().unwrap()).unwrap();
        assert_eq!(library.presets.len(), 1);
        assert_eq!(library.presets[0].name, "Ideal");
        assert_ne!(library.presets[0].model.id(), component.id());
    }
}
