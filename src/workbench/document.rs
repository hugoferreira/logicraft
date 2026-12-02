//! Document lifecycle, save confirmation, and the File menu.
use super::{
    AnalogTraceTarget, ChipEditor, Circuit, Command, Context, Example, History, Icon, MINT, MUTED,
    PathBuf, RichText, Selected, Tabs, Tool, Ui, Workbench, analog_ui, bar_button, egui,
    icon, simulation_settings, toolbar_button, vec2,
};
use crate::atomic_file::{self, Publish};
use crate::format::CircuitDocument as _;
use std::io::{self, BufWriter, Write};
use std::path::Path;

#[derive(Clone)]
pub(super) enum Action {
    New,
    NewAnalog,
    RcExample,
    AnalogExample(crate::analog::examples::Example),
    Open,
    Import,
    Example(Example),
    InstalledExample {
        library: logicraft_formats::example_catalog::Library,
        index: usize,
        revision: u64,
    },
    OpenModule(usize),
    Quit,
}

pub(super) const NATIVE_CIRCUITS: (&str, &[&str]) =
    ("Logicraft circuits", &[crate::format::EXTENSION]);
pub(super) const IMPORTED_CIRCUITS: (&str, &[&str]) = (
    "Circuits from other applications",
    crate::import::EXTENSIONS,
);

impl Workbench {
    pub(super) fn dirty(&self) -> bool {
        if let Some(dirty) = self.dirty_cache.get() {
            return dirty;
        }
        let dirty = self.circuit != self.saved;
        self.dirty_cache.set(Some(dirty));
        dirty
    }

    pub(super) fn load(&mut self, circuit: Circuit, title: String, path: Option<PathBuf>) {
        self.release_keyboard();
        self.release_control();
        self.set_analysis_mode(None);
        if self.circuit.analog.is_some() != circuit.analog.is_some() {
            self.component_library.reset_filter();
        }
        self.analog_signals = analog_ui::SignalList::default();
        self.signals_tab = false;
        self.simulation_settings = simulation_settings::Panel::default();
        self.circuit = circuit;
        self.saved = self.circuit.clone();
        self.dirty_cache.set(Some(false));
        self.title = title;
        self.example = None;
        self.path = path;
        self.pending = None;
        self.import_report = None;
        self.live_input = None;
        self.memory_viewer = None;
        self.instruction_window = None;
        self.chip_editor = None;
        self.finder = None;
        self.definition_edit = None;
        self.other_definitions.clear();
        self.tabs = Tabs::default();
        self.select(None);
        self.canvas_bounds = None;
        self.change_tool(Tool::Select);
        self.history = History::default();
        self.fit = true;
        self.rebuild(false, None);
        self.update_analog_flow_sampling(false);
        self.observe_active_scope();
        let unsupported = self.circuit.unsupported();
        self.notice = (unsupported > 0).then(|| {
            format!("{unsupported} unsupported part(s) or settings. Results may be incomplete.")
        });
    }

    pub(super) fn open_path(&mut self, path: PathBuf) {
        if let Err(message) = self.open_document(path) {
            self.notice = Some(format!("Could not open circuit. {message}"));
        }
    }

    /// Replace the current document after the requested file has been read successfully.
    pub(super) fn open_document(&mut self, path: PathBuf) -> Result<crate::import::Format, String> {
        let opened = crate::import::open(&path)?;
        let title = file_title(&path);
        let native = opened.format == crate::import::Format::Native;
        self.load(opened.circuit, title, native.then_some(path));
        if !native {
            self.imported(opened.format, opened.report);
        }
        Ok(opened.format)
    }

    pub(super) fn open_module_document(&mut self, index: usize) -> Result<(), String> {
        let node = self
            .circuit
            .nodes
            .get(index)
            .ok_or("Select a subcircuit instance.")?;
        let module = node
            .module
            .as_ref()
            .ok_or("Select a subcircuit instance.")?;
        if module.built_in {
            return Err("A built-in definition has no document to open.".into());
        }
        if module.embedded {
            // An embedded definition has no file of its own.
            let title = node.name().to_owned();
            self.load(module.circuit.clone(), title, None);
            self.notice = Some(
                "Opened a copy of the embedded definition. Save it to a file to reuse it.".into(),
            );
        } else {
            self.open_document(module.path.clone())?;
        }
        Ok(())
    }

    /// Reports the outcome of an import. The circuit stays untitled so the
    /// first save asks for a native file name.
    fn imported(&mut self, format: crate::import::Format, report: crate::import::Report) {
        let lines = report.lines();
        self.notice = Some(format!(
            "Imported from {}. Save to keep it as a Logicraft circuit.",
            format.name()
        ));
        self.import_report = (!lines.is_empty()).then(|| (format.name(), lines));
    }

    pub(super) fn import_report_dialog(&mut self, ctx: &Context) {
        let Some((format, lines)) = &self.import_report else {
            return;
        };
        let mut close = false;
        let dialog = egui::Modal::new(egui::Id::new("import report")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading(format!("Imported from {format}"));
            ui.label(format!(
                "{} item(s) have no counterpart and were not carried over.",
                lines.len()
            ));
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for line in lines {
                        ui.label(line);
                    }
                });
            ui.add_space(9.0);
            ui.horizontal(|ui| {
                if ui.button("Close").clicked() {
                    close = true;
                }
                if ui.button("Copy report").clicked() {
                    ui.ctx().copy_text(lines.join("\n"));
                }
            });
        });
        if close || dialog.should_close() {
            self.import_report = None;
        }
    }

    pub(super) fn action(&mut self, action: Action, ctx: &Context) {
        if let Action::OpenModule(index) = action {
            let Some(module) = self.visible_circuit().nodes.get(index)
                .and_then(|node| node.module.clone())
                .filter(|module| !module.built_in) else {
                return;
            };
            if module.embedded {
                self.open_definition_copy(ctx, &module);
            } else if let Err(error) = self.open_linked_definition_tab(ctx, module.path.clone()) {
                self.notice = Some(error);
            }
            return;
        }
        if self.editing_definition || self.subcircuit_document {
            self.notice =
                Some("Switch to the main circuit to open another document.".into());
            return;
        }
        if self.has_dirty_subcircuit_tabs() {
            self.notice = Some("Save or discard changes in the open subcircuit groups first.".into());
            return;
        }
        if self.dirty() {
            self.pending = Some(action);
        } else {
            self.perform(action, ctx);
        }
    }

    pub(super) fn perform(&mut self, action: Action, ctx: &Context) {
        self.pending = None;
        match action {
            Action::New => self.load(Circuit::default(), "Untitled".into(), None),
            Action::NewAnalog => {
                self.load(Circuit::analog_circuit(), "Untitled analog".into(), None)
            }
            Action::RcExample => {
                let (circuit, input, output) = analog_ui::rc_example();
                self.load(circuit, "RC low-pass filter".into(), None);
                if !self.running {
                    self.toggle_run();
                }
                self.trace_analog(AnalogTraceTarget::Voltage(input), "Vin".into());
                self.trace_analog(AnalogTraceTarget::Voltage(output), "Vout".into());
            }
            Action::AnalogExample(example) => match example.circuit() {
                Ok(circuit) => {
                    let traces = example.traces(&circuit);
                    self.load(circuit, example.title.into(), None);
                    if !self.running {
                        self.toggle_run();
                    }
                    for channel in traces {
                        self.trace_analog(channel.target, channel.label);
                    }
                }
                Err(error) => self.notice = Some(format!("Could not open {}. {error}", example.id)),
            },
            Action::Example(example) => {
                self.load(example.circuit(), example.title().into(), None);
                self.example = Some(example);
                if !self.running {
                    self.running = true;
                    self.command(Command::Run(true));
                }
                self.signals_tab = false;
                if example == Example::HalfAdder {
                    self.selected = Some(Selected::Node(2));
                }
                ctx.request_repaint();
            }
            Action::InstalledExample {
                library,
                index,
                revision,
            } => {
                use logicraft_formats::example_catalog::Library;
                let browser = match library {
                    Library::Digital => &self.example_browser,
                    Library::CircuitJs => &self.circuitjs_browser,
                };
                if let Some(catalog) = browser.catalog().filter(|_| browser.revision() == revision)
                    && let Some(entry) = catalog.entries.get(index)
                {
                    let title = entry.display_title.clone();
                    match catalog.load(index) {
                        Ok((circuit, report)) => {
                            self.load(circuit, title, None);
                            // A converted example reports what it changed.
                            if library == Library::CircuitJs {
                                self.imported(crate::import::Format::CircuitJs, report);
                            }
                        }
                        Err(error) => {
                            self.notice = Some(format!("Could not open {title}. {error}"))
                        }
                    }
                } else {
                    self.notice = Some(
                        "Could not open the example. The library has changed. Choose it again."
                            .into(),
                    );
                }
            }
            Action::OpenModule(i) => {
                if let Err(message) = self.open_module_document(i) {
                    self.notice = Some(format!("Could not open circuit. {message}"));
                }
            }
            Action::Open | Action::Import => {
                let (name, extensions) = match action {
                    Action::Open => NATIVE_CIRCUITS,
                    _ => IMPORTED_CIRCUITS,
                };
                if let Some(file) = rfd::FileDialog::new()
                    .add_filter(name, extensions)
                    .pick_file()
                {
                    self.open_path(file);
                }
            }
            Action::Quit => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    pub(super) fn save(&mut self, as_new: bool) -> bool {
        if self.subcircuit_document {
            self.subcircuit_save = Some(as_new && !self.editing_definition);
            return true;
        }
        self.save_document_file(as_new)
    }

    pub(super) fn save_document_file(&mut self, as_new: bool) -> bool {
        let (format, extension) = ("Logicraft circuit", crate::format::EXTENSION);
        let path = if as_new || self.path.is_none() {
            pick_save_path(&self.title, format, extension)
        } else {
            self.path.clone()
        };
        let Some(path) = path else {
            return false;
        };
        match self.circuit.save(&path) {
            Ok(()) => {
                self.title = file_title(&path);
                self.path = Some(path);
                self.example = None;
                self.saved = self.circuit.clone();
                self.dirty_cache.set(Some(false));
                self.notice = Some("Circuit saved.".into());
                true
            }
            Err(message) => {
                self.notice = Some(format!("Could not save circuit. {message}"));
                false
            }
        }
    }

    pub(super) fn save_analysis_file(
        &mut self,
        label: &str,
        filter: &str,
        extension: &str,
        prepare: impl FnOnce(&Self, &mut dyn Write) -> io::Result<()>,
    ) {
        let name = format!("{} - {label}", self.title);
        let Some(path) = pick_save_path(&name, filter, extension) else {
            return;
        };
        let result = write_export(&path, |output| prepare(self, output));
        self.notice = Some(match result {
            Ok(_) => format!("{} exported.", extension.to_ascii_uppercase()),
            Err(error) => format!("Could not export {label}. {}", error.source),
        });
    }

    pub(super) fn save_changes_dialog(&mut self, ctx: &Context) {
        if let Some(action) = self.pending.clone() {
            egui::Modal::new(egui::Id::new("save changes")).show(ctx, |ui| {
                ui.heading("Save changes?");
                ui.label(format!("“{}” has unsaved edits.", self.title));
                ui.add_space(9.0);
                ui.horizontal(|ui| {
                    let save = ui.button("Save").clicked();
                    let discard = ui.button("Discard changes").clicked();
                    if discard || save && self.save(false) {
                        self.perform(action, ctx);
                    }
                    if ui.button("Cancel").clicked() {
                        self.pending = None;
                    }
                });
            });
        }
    }

    pub(super) fn file_menu(&mut self, ui: &mut Ui) {
        const FILE_MENU_WIDTH: f32 = 172.0;
        let file = toolbar_button(
            ui,
            Icon::Open,
            "File",
            57.0,
            false,
            true,
            "Open, save, or browse example circuits",
        );
        egui::Popup::menu(&file).width(FILE_MENU_WIDTH).show(|ui| {
            let item = |ui: &mut Ui, symbol, title, tip| {
                bar_button(ui, symbol, title, FILE_MENU_WIDTH, false, true, tip).clicked()
            };
            if item(
                ui,
                Icon::New,
                "New digital circuit",
                "Create an empty digital circuit",
            ) {
                self.action(Action::New, ui.ctx());
                ui.close();
            }
            if item(
                ui,
                Icon::Scope,
                "New analog circuit",
                "Create an empty analog circuit",
            ) {
                self.action(Action::NewAnalog, ui.ctx());
                ui.close();
            }
            if item(ui, Icon::Open, "Open…", "Open an analog or digital circuit") {
                self.action(Action::Open, ui.ctx());
                ui.close();
            }
            if item(
                ui,
                Icon::Open,
                "Import…",
                "Convert a circuit saved by another application",
            ) {
                self.action(Action::Import, ui.ctx());
                ui.close();
            }
            let examples = bar_button(
                ui,
                Icon::Open,
                "Browse examples",
                FILE_MENU_WIDTH,
                false,
                true,
                "Open a built-in analog or digital example",
            );
            icon(
                ui.painter(),
                examples.rect.right_center() - vec2(13.0, 0.0),
                12.0,
                MUTED,
                Icon::Next,
            );
            let chosen = egui::containers::menu::SubMenu::new()
                .show(ui, &examples, |ui| self.example_menu(ui));
            if let Some(action) = chosen.and_then(|submenu| submenu.inner) {
                self.action(action, ui.ctx());
                ui.close();
            }
            ui.separator();
            let (save_label, save_tip) = if self.editing_definition {
                ("Apply changes", "Apply changes to the shared definition")
            } else {
                ("Save", "Save circuit")
            };
            if item(ui, Icon::Save, save_label, save_tip) {
                self.save(false);
                ui.close();
            }
            if !self.editing_definition && item(
                ui,
                Icon::Save,
                "Save as…",
                "Choose where to save the circuit",
            ) {
                self.save(true);
                ui.close();
            }
            ui.separator();
            if item(
                ui,
                Icon::Search,
                "Find component…",
                "Find a component in the circuit",
            ) {
                self.open_finder();
                ui.close();
            }
            if self.module_view().is_none()
                && item(
                    ui,
                    Icon::Chip,
                    "Chip pin layout…",
                    "Edit the chip pin layout",
                )
            {
                self.chip_editor = Some(ChipEditor::new(&self.circuit));
                ui.close();
            }
        });
    }

    pub(super) fn document_title(&self, ui: &mut Ui, title_width: f32) {
        let title = &self.title;
        if self.circuit.analog.is_some() {
            ui.label(RichText::new("Analog").size(11.5).strong().color(MINT))
                .on_hover_text("CircuitJS1-based analog kernel");
        }
        let dirty = self.dirty();
        let caption = if dirty {
            format!("{title} *")
        } else {
            title.to_owned()
        };
        let tooltip = if dirty {
            format!("{title} (unsaved changes)")
        } else if self.example.is_some() {
            format!("{title} (example)")
        } else {
            title.to_owned()
        };
        ui.add_sized(
            [title_width, 24.0],
            egui::Label::new(RichText::new(caption).size(13.0).strong()).truncate(),
        )
        .on_hover_text(tooltip);
    }

    fn example_menu(&mut self, ui: &mut Ui) -> Option<Action> {
        let mut chosen = None;
        ui.menu_button("Digital", |ui| {
            if ui.button("Digital example library…").clicked() {
                self.example_browser.open();
                ui.close();
            }
            ui.separator();
            for &(category, examples) in Example::GROUPS {
                ui.menu_button(category, |ui| {
                    for &example in examples {
                        if ui
                            .selectable_label(self.example == Some(example), example.title())
                            .on_hover_text(example.hint())
                            .clicked()
                        {
                            chosen = Some(Action::Example(example));
                            ui.close();
                        }
                    }
                });
            }
            if chosen.is_some() {
                ui.close();
            }
        });
        ui.menu_button("Analog", |ui| {
            if ui.button("CircuitJS1 example library…").clicked() {
                self.circuitjs_browser.open();
                ui.close();
            }
            ui.separator();
            if ui.button("RC filter with live scope").clicked() {
                chosen = Some(Action::RcExample);
                ui.close();
            }
            ui.separator();
            for &(category, examples) in crate::analog::examples::Example::GROUPS {
                ui.menu_button(category, |ui| {
                    for &example in examples {
                        if ui.button(example.title).clicked() {
                            chosen = Some(Action::AnalogExample(example));
                            ui.close();
                        }
                    }
                });
            }
            if chosen.is_some() {
                ui.close();
            }
        });
        if chosen.is_some() {
            ui.close();
        }
        chosen
    }
}

pub(super) fn write_export(
    path: &Path,
    prepare: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> Result<(), atomic_file::Error> {
    atomic_file::write_with(path, Publish::Replace, |file| {
        let mut output = BufWriter::new(file);
        prepare(&mut output)?;
        output.flush()
    })
    .map(|_| ())
}

pub(super) fn file_title(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn pick_save_path(stem: &str, filter: &str, extension: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter(filter, &[extension])
        .set_file_name(format!("{stem}.{extension}"))
        .save_file()
        .map(|path| {
            if path.extension().is_none() {
                path.with_extension(extension)
            } else {
                path
            }
        })
}
