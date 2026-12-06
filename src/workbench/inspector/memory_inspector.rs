//! Memory, ROM, SD card and processor controls of the Inspector, and the
//! dialogs they open.
use super::{
    Align2, Arc, Command, Context, Kind, MUTED, Node, Property, PropertyDraft, RomImage, Sense,
    SignalView, TEXT, TOP, Ui, Workbench, egui, hint, memory, mono, section, text, vec2, warning,
};
use crate::{rom::MAX_ADDRESS_BITS, widgets::multiline};

/// The address width of a memory and the number of words it holds.
pub(super) fn address_width(ui: &mut Ui, draft: &mut Node) {
    let (title, range) = if draft.kind == Kind::LookupTable {
        ("Number of inputs", 2..=20)
    } else {
        ("Address width", 1..=MAX_ADDRESS_BITS)
    };
    Property::inspector(title)
        .hover("Each added bit doubles the number of words.")
        .count(ui, &mut draft.address_bits, range, "");
    let capacity = 1_u32 << draft.address_bits;
    if draft.kind.writable_memory() {
        hint(ui, format!("{capacity} words"));
        return;
    }
    let stored = draft.rom.as_ref().map_or(0, |image| image.len());
    hint(ui, format!("{stored} of {capacity} words stored"));
    if stored > capacity {
        warning(ui, "Some stored words are outside the address range.");
    }
    if draft.unsupported_options {
        warning(
            ui,
            "This ROM uses data or options that cannot be edited here.",
        );
    }
}

/// The text editor of a ROM's words. The words are stored with Write ROM.
pub(super) fn rom_contents(ui: &mut Ui, draft: &mut Node, fields: &mut PropertyDraft) {
    ui.collapsing("Edit ROM contents", |ui| {
        hint(
            ui,
            "Enter hex words in address order. Use 4*00 for four zero words.",
        );
        let content = fields.rom_text.get_or_insert_with(|| {
            draft
                .rom
                .as_ref()
                .map_or_else(String::new, |image| image.to_text())
        });
        multiline(
            ui,
            egui::TextEdit::multiline(content)
                .code_editor()
                .desired_width(f32::INFINITY)
                .desired_rows(4),
        );
        if ui.button("Write ROM").clicked() {
            match RomImage::from_text(content) {
                Ok(image) => {
                    draft.rom = (!image.is_empty()).then(|| Arc::new(image));
                    fields.rom_error = None;
                }
                Err(error) => fields.rom_error = Some(error),
            }
        }
        if let Some(error) = fields.rom_error {
            warning(ui, error);
        }
    });
}

/// The buttons that pick the image file of an SD card. Returns whether a
/// file was chosen.
pub(super) fn sd_image_choice(ui: &mut Ui, draft: &mut Node) -> bool {
    ui.horizontal(|ui| {
        let choice = if ui.button("Choose image…").clicked() {
            rfd::FileDialog::new()
                .add_filter("Raw SD card image", &["img", "bin", "raw"])
                .pick_file()
        } else if ui.button("New image…").clicked() {
            rfd::FileDialog::new()
                .add_filter("Raw SD card image", &["img"])
                .set_file_name("sdcard.img")
                .save_file()
        } else {
            None
        };
        let Some(path) = choice.and_then(|path| path.to_str().map(str::to_owned)) else {
            return false;
        };
        draft.sd_card.image = path;
        true
    })
    .inner
}

/// The image file of an SD card and whether it is inserted. Returns whether
/// Insert image was clicked.
pub(super) fn sd_image_status(
    signals: &SignalView,
    ui: &mut Ui,
    image: &str,
    scope: usize,
    index: usize,
) -> bool {
    if image.is_empty() {
        hint(ui, "No SD image selected");
        return false;
    }
    ui.add(egui::Label::new(image).truncate())
        .on_hover_text(image);
    if let Some(error) = signals.sd_card_error(scope, index) {
        warning(ui, error);
    }
    if signals.sd_image_mounted(image) {
        hint(ui, "Image inserted · writes update this file");
        false
    } else {
        ui.button("Insert image")
            .on_hover_text("Allow the circuit to read and write this image.")
            .clicked()
    }
}

impl Workbench {
    /// Open the instruction trace of the processor at `index` of the visible
    /// circuit.
    pub(in crate::workbench) fn trace_instructions(&mut self, index: usize, node: &Node) {
        let path = self
            .module_view()
            .map_or_else(Vec::new, |view| view.path.clone());
        self.instruction_window = Some((self.session.runtime().revision(), node.display_label().to_owned()));
        self.command(Command::TraceCpu(Some((path, index))));
    }

    /// Open the memory viewer of the memory at `index` of the visible
    /// circuit.
    pub(super) fn browse_memory(&mut self, index: usize, node: &Node) {
        let tab = self.active_view_id();
        self.memory_viewer = Some(memory::Viewer::new(
            tab,
            index,
            self.session.runtime().revision(),
            node.address_bits,
        ));
    }

    pub(in crate::workbench) fn instruction_dialog(&mut self, ctx: &Context) {
        let Some((revision, label)) = &self.instruction_window else {
            return;
        };
        if *revision != self.session.runtime().revision() {
            self.instruction_window = None;
            self.command(Command::TraceCpu(None));
            return;
        }
        let mut open = true;
        egui::Window::new(format!("{label} · Instruction trace"))
            .id(egui::Id::unique("6502 instruction trace"))
            .open(&mut open)
            .default_width(400.0)
            .show(ctx, |ui| {
                let Some(trace) = self.sample.instructions.as_ref() else {
                    text(ui, "Waiting for the selected processor…", 12.0, MUTED);
                    return;
                };
                if trace.is_empty() {
                    text(
                        ui,
                        "Run or step the clock to capture instructions.",
                        12.0,
                        MUTED,
                    );
                    return;
                }
                section(ui, "ADDRESS     BYTES        INSTRUCTION");
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .max_height(320.0)
                    .show_rows(ui, 20.0, trace.len(), |ui, visible| {
                        for row in visible {
                            let instruction = trace[row];
                            let bytes = instruction
                                .bytes()
                                .iter()
                                .map(|byte| format!("{byte:02X}"))
                                .collect::<Vec<_>>()
                                .join(" ");
                            let (rect, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 20.0),
                                Sense::hover(),
                            );
                            if row % 2 == 0 {
                                ui.painter().rect_filled(rect, 3.0, TOP);
                            }
                            let line = format!(
                                "{:04X}        {bytes:<8}     {}",
                                instruction.address,
                                instruction.disassemble()
                            );
                            mono(
                                ui.painter(),
                                rect.left_center(),
                                Align2::LEFT_CENTER,
                                &line,
                                12.0,
                                TEXT,
                            );
                        }
                    });
            });
        if !open {
            self.instruction_window = None;
            self.command(Command::TraceCpu(None));
        }
    }

    pub(in crate::workbench) fn patch_live_memory(
        &mut self,
        index: usize,
        start: u32,
        image: RomImage,
    ) -> Result<(), String> {
        let scope = self.view_scope().ok_or("The active subcircuit is not simulated.")?;
        if self.sample.signals.register_words(scope, index).is_none() {
            return Err("The selected memory is not available in the simulation.".into());
        }
        self.command(Command::PatchRam {
            scope,
            node: index,
            start,
            image,
        });
        Ok(())
    }

    pub(in crate::workbench) fn memory_dialog(&mut self, ctx: &Context) {
        let Some(mut viewer) = self.memory_viewer.take() else {
            return;
        };
        if self.active_view_id() != viewer.tab || self.session.runtime().revision() != viewer.revision {
            return;
        }
        let Some(node) = self.visible_circuit().nodes.get(viewer.index) else {
            return;
        };
        let words = self
            .view_scope()
            .and_then(|scope| self.sample.signals.register_words(scope, viewer.index));
        let editable = self.module_view().is_none() && !node.library_options_unsupported();
        let kind = node.kind;
        if viewer.show(ctx, node, words, editable) {
            if let Some((start, image, startup)) = viewer.patch.take() {
                if editable && (kind.read_only_memory() || startup) {
                    let mut draft = self.circuit().nodes[viewer.index].clone();
                    let stored = if kind.read_only_memory() {
                        &mut draft.rom
                    } else {
                        &mut draft.ram_image
                    };
                    let patched = stored
                        .as_deref()
                        .cloned()
                        .unwrap_or_default()
                        .patched(start, &image)
                        .expect("validated memory range");
                    *stored = Some(Arc::new(patched));
                    self.edit_node(viewer.index, draft);
                    self.property = None;
                    viewer.revision = self.session.runtime().revision();
                } else if let Err(error) = self.patch_live_memory(viewer.index, start, image) {
                    self.notice = Some(error);
                }
            }
            self.memory_viewer = Some(viewer);
        }
    }
}
