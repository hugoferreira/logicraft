//! Component catalog browsing, filtering, and placement.
use super::subcircuits::counted;
use super::{
    Align2, AnalogPart, Arc, BG, BLUE, Color32, DIM, FontId, Frame, Icon, Kind, MINT, MINT_BG,
    MUTED, Margin, Rect, Response, RichText, SURFACE, Sense, TEXT, Tool, Ui, Workbench, bar_button,
    card_frame, chips, document, egui, icon, mono, paint, pos2, section, segments, text, vec2,
    visible_rows,
};
use std::sync::LazyLock;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Library {
    #[default]
    All,
    Io,
    Gates,
    More,
    Chips,
}

const LIBRARY_FILTERS: [(Library, &str, &str); 5] = [
    (Library::All, "All", "Show all component categories"),
    (Library::Io, "I/O", "Show inputs, outputs, and displays"),
    (Library::Gates, "Gates", "Show logic gates"),
    (
        Library::More,
        "Circuits",
        "Show circuit blocks and subcircuits",
    ),
    (Library::Chips, "74xx", "Browse the 74xx chip library"),
];

impl Library {
    pub(super) fn selector(&mut self, ui: &mut Ui) {
        segments(ui, self, &LIBRARY_FILTERS);
    }
}

const DIGITAL_COMPONENT_GROUPS: &[(&str, &[Kind], Library)] = {
    use Kind::*;
    &[
        (
            "Inputs & sources",
            &[
                Input,
                Button,
                ResetButton,
                StartupReset,
                DipSwitch,
                DigitKeypad,
                Keyboard,
                Clock,
                Constant,
            ],
            Library::Io,
        ),
        (
            "Outputs & displays",
            &[
                Led,
                RgbLed,
                PolarityLed,
                LightBulb,
                LedArray,
                MatrixDisplay,
                Probe,
                SevenSegment,
                HexDisplay,
                SixteenSegment,
                Output,
            ],
            Library::Io,
        ),
        (
            "Interfaces & audio",
            &[Terminal, ParallelTerminal, Speaker],
            Library::Io,
        ),
        ("Logic gates", Kind::GATES, Library::Gates),
        (
            "Buffers & drivers",
            &[Buffer, DelayedBuffer, PropagationDelay, Driver],
            Library::Gates,
        ),
        (
            "Signal routing",
            &[
                Mux,
                PriorityEncoder,
                PinPriorityEncoder,
                Demux,
                Decoder,
                Splitter,
                BusTransceiver,
                Tunnel,
                BitSelect,
            ],
            Library::More,
        ),
        (
            "Arithmetic & bits",
            &[
                Add,
                Subtract,
                Multiply,
                Divide,
                DigitalDivide,
                Compare,
                Negate,
                BitCount,
                BitExtend,
                Shift,
                Prng,
            ],
            Library::More,
        ),
        (
            "Flip-flops & latches",
            &[
                Dff, DffAsync, JkFlipFlop, JkAsync, TFlipFlop, DLatch, SrLatch, SrFlipFlop,
            ],
            Library::More,
        ),
        (
            "Registers & counters",
            &[Register, ShiftRegister, Counter, CounterPreset],
            Library::More,
        ),
        (
            "Processors & memory",
            &[
                Mos6502,
                RegisterBank,
                Sram,
                RamAsync,
                RamDual,
                RamBlock,
                RamDualAccess,
                RamSingle,
                RamSelected,
                Eeprom,
                Rom,
                RomDual,
                LookupTable,
                SdCard,
            ],
            Library::More,
        ),
        (
            "Power & pulls",
            &[Ground, Power, PowerCheck, PullUp, PullDown],
            Library::More,
        ),
        (
            "Diodes & links",
            &[DiodeForward, DiodeBackward, Fuse],
            Library::More,
        ),
        ("Annotations", &[Note, Rectangle, NoConnect], Library::More),
    ]
};

static ANALOG_COMPONENT_GROUPS: LazyLock<Vec<(&str, Vec<Kind>)>> = LazyLock::new(|| {
    AnalogPart::GROUPS
        .iter()
        .map(|&(title, parts)| (title, parts.iter().copied().map(Kind::Analog).collect()))
        .chain([
            ("Connections", vec![Kind::Tunnel]),
            ("Annotations", vec![Kind::Note, Kind::Rectangle]),
        ])
        .collect()
});

struct LibraryResults {
    analog: bool,
    category: Option<&'static str>,
    filter: Library,
    query: String,
    groups: Arc<[LibraryGroup]>,
}

/// Library categories and their parts, in the order the panel lists them.
pub(super) fn component_groups(analog: bool) -> Vec<(&'static str, Vec<Kind>)> {
    if analog {
        ANALOG_COMPONENT_GROUPS.clone()
    } else {
        DIGITAL_COMPONENT_GROUPS
            .iter()
            .map(|&(title, kinds, _)| (title, kinds.to_vec()))
            .collect()
    }
}

enum LibraryGroup {
    Parts(&'static str, Library, Vec<Kind>),
    Chips(&'static str, Vec<usize>),
}

impl LibraryResults {
    fn new(analog: bool, category: Option<&'static str>, filter: Library, query: &str) -> Self {
        let key = query.to_lowercase();
        let sections = DIGITAL_COMPONENT_GROUPS
            .iter()
            .copied()
            .filter(|_| !analog)
            .chain(
                ANALOG_COMPONENT_GROUPS
                    .iter()
                    .filter(|_| analog)
                    .map(|(title, parts)| (*title, parts.as_slice(), Library::All)),
            );
        let mut groups = Vec::new();
        for (name, parts, section_filter) in sections {
            if if analog {
                category.is_some_and(|category| category != name)
            } else {
                filter != Library::All && filter != section_filter
            } {
                continue;
            }
            let category_matches = key.is_empty() || name.to_lowercase().contains(&key);
            let rows: Vec<_> = parts
                .iter()
                .copied()
                .filter(|kind| {
                    category_matches
                        || kind.name().to_lowercase().contains(&key)
                        || kind.id().to_lowercase().contains(&key)
                        || matches!(kind, Kind::Analog(part) if part.search_aliases().contains(&key))
                })
                .collect();
            if !rows.is_empty() {
                groups.push(LibraryGroup::Parts(name, section_filter, rows));
            }
        }
        if !analog && (filter == Library::Chips || filter == Library::All && !key.is_empty()) {
            for &name in chips::Chip::CATEGORIES {
                let category_matches = key.is_empty() || name.to_lowercase().contains(&key);
                let rows: Vec<_> = chips::CATALOG
                    .iter()
                    .enumerate()
                    .filter_map(|(index, chip)| {
                        (chip.category() == name
                            && (category_matches
                                || chip.number.contains(&key)
                                || chip.description.to_lowercase().contains(&key)))
                        .then_some(index)
                    })
                    .collect();
                if !rows.is_empty() {
                    groups.push(LibraryGroup::Chips(name, rows));
                }
            }
        }
        Self {
            analog,
            category,
            filter,
            query: query.to_owned(),
            groups: groups.into(),
        }
    }
}

#[derive(Default)]
pub(super) struct Panel {
    filter: Library,
    analog_category: Option<&'static str>,
    query: String,
    results: Option<LibraryResults>,
}

impl Panel {
    pub(super) fn reset_filter(&mut self) {
        self.query.clear();
        self.filter = Library::All;
    }

    fn groups(&mut self, analog: bool) -> Arc<[LibraryGroup]> {
        let query = self.query.trim();
        if self.results.as_ref().is_none_or(|results| {
            results.analog != analog
                || results.category != self.analog_category
                || results.filter != self.filter
                || results.query != query
        }) {
            self.results = Some(LibraryResults::new(
                analog,
                self.analog_category,
                self.filter,
                query,
            ));
        }
        Arc::clone(&self.results.as_ref().unwrap().groups)
    }
}

impl Workbench {
    pub(super) fn library(&mut self, ui: &mut Ui) {
        let analog = self.circuit().analog.is_some();
        ui.add(
            egui::Label::new(RichText::new("Components").size(17.0).strong()).sense(Sense::click()),
        )
        .context_menu(|ui| {
            if ui.button("Hide component library").clicked() {
                self.panels.library = false;
                ui.close();
            }
        });
        ui.add_space(4.0);
        card_frame(BG, 6, Margin::symmetric(9, 1)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(16., 28.), Sense::hover());
                icon(ui.painter(), rect.center(), 16.0, DIM, Icon::Search);
                ui.add(
                    egui::TextEdit::singleline(&mut self.component_library.query)
                        .hint_text(if analog {
                            "Find an analog component"
                        } else if self.component_library.filter == Library::Chips {
                            "Find a 74xx chip"
                        } else {
                            "Find a component"
                        })
                        .frame(Frame::NONE)
                        .desired_width(f32::INFINITY),
                );
            });
        });
        ui.add_space(3.0);
        if analog && ui.small_button("Model libraries…").clicked() {
            self.model_libraries.open();
        }
        if !analog {
            self.component_library.filter.selector(ui);
        } else {
            egui::ComboBox::from_id_salt("analog_component_category")
                .selected_text(
                    self.component_library
                        .analog_category
                        .unwrap_or("All categories"),
                )
                .width((ui.available_width() - 8.0).max(0.0))
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.component_library.analog_category,
                        None,
                        "All categories",
                    );
                    for &(title, _) in ANALOG_COMPONENT_GROUPS.iter() {
                        ui.selectable_value(
                            &mut self.component_library.analog_category,
                            Some(title),
                            title,
                        );
                    }
                });
        }
        ui.add_space(4.0);
        // A separator and two rows of buttons.
        let footer_height = if analog {
            0.0
        } else {
            2.0 * (33.0 + ui.spacing().item_spacing.y) + 10.0
        };
        let full = ui.available_height();
        let groups = self.component_library.groups(analog);
        egui::ScrollArea::vertical()
            .max_height((full - footer_height).max(50.0))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let embedded = !analog
                    && matches!(self.component_library.filter, Library::All | Library::More)
                    && self.document_subcircuits(ui);
                for group in &*groups {
                    ui.add_space(4.0);
                    match group {
                        LibraryGroup::Parts(name, filter, parts) => {
                            section(ui, name);
                            ui.add_space(1.0);
                            ui.scope(|ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                visible_rows(ui, 29.0, parts.len(), |ui, row| {
                                    let kind = parts[row];
                                    let (rect, response) = ui.allocate_exact_size(
                                        vec2(ui.available_width(), 29.0),
                                        Sense::click(),
                                    );
                                    let selected = self.tool == Tool::Place(kind);
                                    let tint = if selected || *filter == Library::Io {
                                        MINT
                                    } else {
                                        BLUE
                                    };
                                    let painter = library_row(
                                        ui,
                                        rect,
                                        kind,
                                        tint,
                                        selected,
                                        response.hovered(),
                                    );
                                    let title = paint::one_line(
                                        &painter,
                                        kind.name(),
                                        FontId::proportional(13.0),
                                        TEXT,
                                        (rect.width() - 42.0).max(1.0),
                                    );
                                    painter.galley(
                                        pos2(
                                            rect.left() + LIBRARY_LABEL_X,
                                            rect.center().y - title.size().y / 2.0,
                                        ),
                                        title,
                                        TEXT,
                                    );
                                    response.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::WidgetType::Button,
                                            true,
                                            kind.name(),
                                        )
                                    });
                                    if response
                                        .on_hover_ui(|ui| {
                                            ui.strong(kind.name());
                                            ui.label(kind.description());
                                        })
                                        .clicked()
                                    {
                                        self.change_tool(Tool::Place(kind));
                                    }
                                });
                            });
                            ui.add_space(5.0);
                        }
                        LibraryGroup::Chips(name, entries) => {
                            section(ui, name);
                            visible_rows(ui, 36.0, entries.len(), |ui, row| {
                                let index = entries[row];
                                let chip = &chips::CATALOG[index];
                                let placing = self.placing_module.as_ref().is_some_and(|module| {
                                    module.built_in
                                        && module.path.file_stem().and_then(|part| part.to_str())
                                            == Some(chip.number)
                                });
                                if chip_library_item(ui, chip, placing).clicked() {
                                    self.change_tool(Tool::Place(Kind::Subcircuit));
                                    self.placing_module = Some(chips::definition(index));
                                }
                            });
                        }
                    }
                }
                if groups.is_empty() && !embedded {
                    text(ui, "No matching components.", 13.0, MUTED);
                }
            });
        if analog {
            return;
        }
        ui.separator();
        if bar_button(
            ui,
            Icon::Open,
            "Insert subcircuit…",
            ui.available_width(),
            self.placing_module
                .as_ref()
                .is_some_and(|module| !module.built_in && !module.embedded),
            true,
            "Choose a saved circuit to use as a component",
        )
        .clicked()
        {
            self.choose_subcircuit();
        }
        if bar_button(
            ui,
            Icon::Search,
            "Subcircuit library…",
            ui.available_width(),
            false,
            true,
            "Search a folder of saved circuits",
        )
        .clicked()
        {
            self.open_subcircuit_library();
        }
    }

    /// The definitions embedded in the document, as library rows that match
    /// the search. Returns whether any row was drawn.
    fn document_subcircuits(&mut self, ui: &mut Ui) -> bool {
        let query = self.component_library.query.trim().to_lowercase();
        let definitions: Vec<_> = self
            .definition_usage()
            .into_iter()
            .filter(|usage| {
                usage
                    .module
                    .path
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&query)
            })
            .collect();
        if definitions.is_empty() {
            return false;
        }
        ui.add_space(4.0);
        section(ui, "Document subcircuits");
        for usage in definitions {
            let definition = usage.module;
            let name = definition.path.to_string_lossy();
            let placing = self.tool == Tool::Place(Kind::Subcircuit)
                && self
                    .placing_module
                    .as_ref()
                    .is_some_and(|module| Arc::ptr_eq(module, &definition));
            let detail = format!(
                "{} · {}",
                counted(definition.ports.len(), "pin"),
                if usage.instances == 0 {
                    "not placed".to_owned()
                } else {
                    counted(usage.instances, "instance")
                },
            );
            let response = definition_library_item(ui, &name, &detail, placing);
            let mut edit = false;
            let mut remove = false;
            response.context_menu(|ui| {
                if ui.button("Place").clicked() {
                    self.change_tool(Tool::Place(Kind::Subcircuit));
                    self.placing_module = Some(definition.clone());
                    ui.close();
                }
                if ui.button("Edit definition").clicked() {
                    edit = true;
                    ui.close();
                }
                if ui
                    .add_enabled(usage.removable, egui::Button::new("Remove from document"))
                    .on_disabled_hover_text(if usage.instances > 0 {
                        "Remove every instance of this definition first."
                    } else {
                        "Another definition in this document contains it."
                    })
                    .clicked()
                {
                    remove = true;
                    ui.close();
                }
            });
            if response.clicked() {
                self.change_tool(Tool::Place(Kind::Subcircuit));
                self.placing_module = Some(definition.clone());
            }
            let result = if edit {
                self.open_definition_editor(ui.ctx(), definition)
            } else if remove {
                self.remove_unused_definition(&definition)
            } else {
                Ok(())
            };
            if let Err(error) = result {
                self.notice = Some(error);
            }
        }
        ui.add_space(5.0);
        true
    }

    fn choose_subcircuit(&mut self) {
        let (native_name, native_extensions) = document::NATIVE_CIRCUITS;
        let (import_name, import_extensions) = document::IMPORTED_CIRCUITS;
        let mut dialog = rfd::FileDialog::new()
            .add_filter(native_name, native_extensions)
            .add_filter(import_name, import_extensions);
        if let Some(directory) = self.path.as_deref().and_then(std::path::Path::parent) {
            dialog = dialog.set_directory(directory);
        }
        let Some(path) = dialog.pick_file() else {
            return;
        };
        self.place_subcircuit_file(&path);
    }

    pub(super) fn place_subcircuit_file(&mut self, path: &std::path::Path) {
        match crate::import::module(path) {
            Ok(module) => {
                if let Some(parent) = self.path.as_ref().and_then(|path| path.canonicalize().ok())
                    && module.depends_on(&parent)
                {
                    self.notice = Some("A circuit cannot contain itself.".into());
                    return;
                }
                self.change_tool(Tool::Place(Kind::Subcircuit));
                self.placing_module = Some(module);
            }
            Err(error) => self.notice = Some(format!("Could not insert subcircuit. {error}")),
        }
    }
}

const LIBRARY_LABEL_X: f32 = 39.0;

fn library_row(
    ui: &Ui,
    rect: Rect,
    kind: Kind,
    tint: Color32,
    selected: bool,
    hovered: bool,
) -> egui::Painter {
    let painter = ui.painter().with_clip_rect(rect);
    if selected || hovered {
        painter.rect_filled(rect, 5.0, if selected { MINT_BG } else { SURFACE });
    }
    let tile = Rect::from_center_size(pos2(rect.left() + 15.0, rect.center().y), vec2(26.0, 25.0));
    painter.rect_filled(tile, 5.0, if selected { MINT_BG } else { SURFACE });
    paint::component_icon(&painter.with_clip_rect(tile), tile.center(), kind, tint);
    painter
}

fn chip_library_item(ui: &mut Ui, chip: &chips::Chip, selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = library_row(
        ui,
        rect,
        chip.palette_kind(),
        if selected { MINT } else { BLUE },
        selected,
        response.hovered(),
    );
    let x = rect.left() + LIBRARY_LABEL_X;
    mono(
        &painter,
        pos2(x, rect.top() + 10.0),
        Align2::LEFT_CENTER,
        chip.number,
        13.0,
        TEXT,
    );
    library_row_detail(&painter, rect, chip.description);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, chip.number));
    response.on_hover_text(format!("{} · {}", chip.number, chip.description))
}

/// The second line of a two-line library row.
fn library_row_detail(painter: &egui::Painter, rect: Rect, detail: &str) {
    let x = rect.left() + LIBRARY_LABEL_X;
    let detail = paint::one_line(
        painter,
        detail,
        FontId::proportional(11.0),
        MUTED,
        (rect.right() - x - 3.0).max(1.0),
    );
    painter.galley(
        pos2(x, rect.top() + 26.0 - detail.size().y / 2.0),
        detail,
        MUTED,
    );
}

/// A definition embedded in the document. Clicking it places an instance.
fn definition_library_item(ui: &mut Ui, name: &str, detail: &str, selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = library_row(
            ui,
            rect,
            Kind::Subcircuit,
            MINT,
            selected,
            response.hovered(),
        );
        let x = rect.left() + LIBRARY_LABEL_X;
        let title = paint::one_line(
            &painter,
            name,
            FontId::proportional(13.0),
            TEXT,
            (rect.right() - x - 3.0).max(1.0),
        );
        painter.galley(
            pos2(x, rect.top() + 10.0 - title.size().y / 2.0),
            title,
            TEXT,
        );
        library_row_detail(&painter, rect, detail);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
    response.on_hover_text(format!(
        "{name} · {detail}\nClick to place. Right-click to edit or remove."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn component_filters_fit_and_respond_to_hover_and_click() {
        let ctx = egui::Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut time = 0.0;
        let mut render = |editor: &mut Workbench, events| {
            time += 0.2;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(182.0, 650.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| editor.library(ui),
            );
            output.textures_delta.clear();
            output
        };
        let filters = |output: &egui::FullOutput, caption: &str| {
            output
                .shapes
                .iter()
                .find_map(|entry| match &entry.shape {
                    egui::Shape::Text(text)
                        if text.galley.text() == caption && !text.galley.elided =>
                    {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing full label {caption}"))
        };
        render(&mut editor, vec![]);
        let idle = render(&mut editor, vec![]);
        for (_, caption, _) in LIBRARY_FILTERS {
            filters(&idle, caption);
        }
        let pos = filters(&idle, "Circuits");
        let hover = render(&mut editor, vec![egui::Event::PointerMoved(pos)]);
        assert_eq!(
            hover.platform_output.cursor_icon,
            egui::CursorIcon::PointingHand
        );
        assert!(hover.shapes.iter().any(|entry| matches!(
            &entry.shape,
            egui::Shape::Rect(shape)
                if shape.rect.contains(pos) && shape.fill == crate::render::paint::BORDER.gamma_multiply(0.6)
        )));
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        render(&mut editor, vec![button(true)]);
        render(&mut editor, vec![button(false)]);
        assert!(editor.component_library.filter == Library::More);
    }

    #[test]
    fn analog_library_search_finds_current_sources_and_multi_throw_switches() {
        for (query, expected) in [
            ("current source", AnalogPart::Current),
            ("spdt", AnalogPart::Spdt),
            ("rotary switch", AnalogPart::Spdt),
            ("multi throw switches", AnalogPart::Spdt),
            ("dpdt", AnalogPart::Dpdt),
        ] {
            let results = LibraryResults::new(true, None, Library::All, query);
            assert!(
                results.groups.iter().any(|group| matches!(
                    group,
                    LibraryGroup::Parts(_, _, parts) if parts.contains(&Kind::Analog(expected))
                )),
                "{query}"
            );
        }
    }

    #[test]
    fn every_component_appears_in_one_library_category() {
        let analog: Vec<_> = ANALOG_COMPONENT_GROUPS
            .iter()
            .flat_map(|(_, kinds)| kinds)
            .copied()
            .collect();
        assert_eq!(analog.len(), AnalogPart::ALL.len() + 3);
        let expected = AnalogPart::ALL.iter().copied().map(Kind::Analog).chain([
            Kind::Tunnel,
            Kind::Note,
            Kind::Rectangle,
        ]);
        for kind in expected {
            assert_eq!(
                analog.iter().filter(|&&entry| entry == kind).count(),
                1,
                "{kind:?}"
            );
        }

        let digital: Vec<_> = DIGITAL_COMPONENT_GROUPS
            .iter()
            .flat_map(|(_, kinds, _)| *kinds)
            .copied()
            .collect();
        assert_eq!(digital.len(), Kind::library_kinds().count());
        for kind in Kind::library_kinds() {
            assert_eq!(
                digital.iter().filter(|&&entry| entry == kind).count(),
                1,
                "{kind:?}"
            );
        }
        for chip in chips::CATALOG {
            assert!(chips::Chip::CATEGORIES.contains(&chip.category()));
        }
    }
}
