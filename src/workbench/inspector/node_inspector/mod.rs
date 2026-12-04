//! The Inspector of a selected digital component.
//!
//! Every kind shows the same sections in the same order: header, property
//! card, groups, actions, live value. The property card is built from
//! [`Row`]: a kind shows the rows that apply to it, in the order of
//! [`Row::ORDER`], and each row is written once.
use super::clock_inspector::{clock_settings, clock_status};
use super::memory_inspector::{address_width, rom_contents, sd_image_choice, sd_image_status};
use super::{
    AudioStatus, BORDER, ButtonMode, KeyboardMode, KeypadMode, Kind, LIVE_SIGNALS,
    Node, NumberFormat, PROPERTIES, Property, PropertyDraft, RECTANGLE_SIZE, Response, Signal,
    Splitter, TEXT, Ui, Workbench, chip_inspector, chips, egui, entered, family, has_value_field,
    hint, inspector_card, inspector_section, keycapture, node_header, paint, section, signal_list,
    terminal, text, warning,
};
use crate::circuit::PinLayout;
use crate::terminal::TelnetStatus;
use crate::widgets::Form;

mod properties;
mod rows;
use properties::Group;
pub(in crate::workbench) use properties::Row;
use rows::{
    active_level, baud_rate, bit_width, button, chip_view, count_limit, delay, display, driver,
    input_pin, key_matrix, keyboard, keypad, light_color, matrix, node_pin_spacing, output_width,
    rectangle, selector, shift, signed, speaker, splitter, terminal_rows,
};

/// Something a button of the Inspector asks the workbench to do once the
/// form is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workbench) enum Request {
    InspectModule,
    OpenModule,
    EditDefinition,
    MakeUnique,
    TraceInstructions,
    BrowseMemory,
    SaveAudio,
    MountSdImage,
    PulseClock,
}

/// A button of the actions row.
pub(in crate::workbench) struct ActionButton {
    pub request: Request,
    pub title: &'static str,
    pub hover: &'static str,
    pub enabled: bool,
}

/// The actions of `node`, in the order of their buttons. `editable` is false
/// in a subcircuit view.
pub(in crate::workbench) fn actions(
    node: &Node,
    editable: bool,
    has_audio: bool,
) -> Vec<ActionButton> {
    let mut actions = Vec::new();
    let mut add = |request, title, hover, enabled| {
        actions.push(ActionButton {
            request,
            title,
            hover,
            enabled,
        });
    };
    if node.kind == Kind::Mos6502 {
        add(
            Request::TraceInstructions,
            "Instruction trace…",
            "List the instructions the processor runs.",
            true,
        );
    }
    if node.kind.writable_memory() || node.kind.read_only_memory() {
        add(
            Request::BrowseMemory,
            "Browse memory…",
            "Show the stored words.",
            true,
        );
    }
    if editable && node.kind == Kind::Speaker {
        add(
            Request::SaveAudio,
            "Save recent audio…",
            "Save up to the last 30 seconds of the speaker mix as a WAV file.",
            has_audio,
        );
    }
    actions
}

fn module_actions(node: &Node, editable: bool) -> Vec<ActionButton> {
    let mut actions = Vec::new();
    let mut add = |request, title, hover, enabled| {
        actions.push(ActionButton {
            request,
            title,
            hover,
            enabled,
        });
    };
    if let Some(module) = &node.module {
        add(
            Request::InspectModule,
            "Inspect in new view",
            "Open this instance with its live signals.",
            node.module_usable(),
        );
        if !module.built_in {
            if module.embedded {
                add(
                    Request::EditDefinition,
                    "Edit definition",
                    "Change the schematic that every instance of this definition shares.",
                    editable,
                );
                add(
                    Request::OpenModule,
                    "Open a copy",
                    "Open a copy of the definition in a separate circuit group.",
                    editable,
                );
            } else {
                add(
                    Request::OpenModule,
                    "Open file",
                    "Open the definition file in a separate circuit group. Use File → Chip pin \
                     layout there to edit the package.",
                    editable,
                );
            }
            add(
                Request::MakeUnique,
                "Make unique",
                "Give this instance its own editable copy of the definition, stored in this \
                     document.",
                editable,
            );
        }
    }
    actions
}

const STORED_VALUE: &str = "Stored value";

/// The title of the live value of `node`. `None` for kinds whose state is
/// shown elsewhere or that carry no signal.
pub(in crate::workbench) fn live_value_title(node: &Node) -> Option<&'static str> {
    match node.kind {
        kind if kind.passive() => None,
        Kind::Subcircuit
        | Kind::MatrixDisplay
        | Kind::Terminal
        | Kind::Keyboard
        | Kind::DigitKeypad
        | Kind::RegisterBank
        | Kind::Sram => None,
        Kind::Register | Kind::ShiftRegister => Some(STORED_VALUE),
        _ => Some("Signal"),
    }
}

/// The component being edited by one frame of the property card.
struct Edit<'a> {
    index: usize,
    /// The working copy. It replaces the stored node when it differs.
    draft: Node,
    fields: &'a mut PropertyDraft,
    /// Return was pressed in a text field or Apply was clicked.
    apply: bool,
    request: Option<Request>,
}

impl Workbench {
    pub(in crate::workbench) fn node_inspector(&mut self, ui: &mut Ui, index: usize) {
        let original = self.circuit().nodes[index].clone();
        let mut fields = self.take_property_draft(index);
        let mut edit = Edit {
            index,
            draft: original.clone(),
            fields: &mut fields,
            apply: false,
            request: None,
        };

        let definition = self.definition_note(&original);
        digital_header(ui, &original, definition.as_deref());
        module_status(ui, &original);

        inspector_section(ui, PROPERTIES);
        inspector_card(ui, |ui| {
            for &row in Row::ORDER {
                if row.applies(&edit.draft) {
                    self.property_row(ui, row, &mut edit);
                }
            }
            self.author_module_setting(ui, &mut edit.draft);
            edit.apply |= edit.fields.apply_row(ui, &original);
        });
        module_parameters(ui, &mut edit);
        for &group in Group::ORDER {
            if group.applies(&edit.draft) {
                ui.add_space(5.0);
                self.property_group(ui, group, &mut edit);
            }
        }
        let has_audio = original.kind == Kind::Speaker && self.session.runtime().audio_monitor().has_audio();
        let action = action_row(ui, &actions(&original, true, has_audio));
        let pulse = self.live_value(ui, index, &original);

        let Edit {
            mut draft,
            apply,
            request,
            ..
        } = edit;
        if apply {
            fields.apply(&mut draft);
        }
        self.property = Some(fields);
        self.commit_node(ui, index, &original, draft);
        let request = request.or(action).or(pulse.then_some(Request::PulseClock));
        if let Some(request) = request {
            self.run_request(ui, request, index, &original);
        }
    }

    /// The Inspector of a component in a subcircuit view. Nothing is
    /// editable there.
    pub(super) fn module_node_inspector(&mut self, ui: &mut Ui, index: usize, node: &Node) {
        let definition = self.definition_note(node);
        digital_header(ui, node, definition.as_deref());
        let mount = node.kind == Kind::SdCard
            && self.view_scope().is_some_and(|scope| {
                inspector_section(ui, "SD IMAGE");
                sd_image_status(&self.sample.signals, ui, &node.sd_card.image, scope, index)
            });
        let request =
            action_row(ui, &actions(node, false, false)).or(mount.then_some(Request::MountSdImage));

        inspector_section(ui, LIVE_SIGNALS);
        let pulse = node.kind == Kind::Clock
            && self.instance_clock_path(index).is_ok()
            && node.positioned_pins().next().is_some_and(|(_, point)| {
                clock_status(ui, node, self.visible_signal(point), self.running)
            });
        signal_list(ui, |ui| {
            if self.view_scope().is_some()
                && let Some(title) = live_value_title(node)
                && title == STORED_VALUE
            {
                let value = node
                    .pins()
                    .into_iter()
                    .find(|pin| pin.output)
                    .map_or(Signal::Unknown, |pin| {
                        self.visible_signal(node.transform(pin.offset))
                    });
                self.level_row(ui, title, None, value, node.number_format);
            }
            for pin in node.pins() {
                let point = node.transform(pin.offset);
                let signal = self.visible_signal(point);
                self.level_row(
                    ui,
                    &node.pin_name(&pin),
                    Some(point),
                    signal,
                    node.number_format,
                );
            }
        });
        if matches!(node.kind, Kind::Input | Kind::DipSwitch)
            && self.instance_input_available(index)
            && ui
                .button(if node.kind == Kind::Input && node.bits == 1 {
                    "Toggle live value"
                } else {
                    "Set live value…"
                })
                .clicked()
        {
            self.activate_source(index);
        }
        if let Some(request) = request.or(pulse.then_some(Request::PulseClock)) {
            self.run_request(ui, request, index, node);
        }
    }

    /// Draw one row of the property card.
    fn property_row(&self, ui: &mut Ui, row: Row, edit: &mut Edit) {
        let draft = &mut edit.draft;
        match row {
            Row::Label => edit.apply |= edit.fields.label_row(ui, draft),
            Row::BitWidth => bit_width(ui, draft),
            Row::OutputWidth => output_width(ui, draft),
            Row::Inputs => {
                Property::inspector("Inputs").count(ui, &mut draft.inputs, 2..=62, "");
            }
            Row::Selector => selector(ui, draft),
            Row::AddressWidth => address_width(ui, draft),
            Row::Splitter => edit.apply |= splitter(ui, edit.fields),
            Row::Clock => clock_settings(
                ui,
                Form::Inspector,
                draft,
                (edit.index, self.session.runtime().revision()),
            ),
            Row::Button => button(ui, draft),
            Row::Display => display(ui, draft),
            Row::Matrix => matrix(ui, draft),
            Row::Terminal => {
                let status = self
                    .sample
                    .signals
                    .terminal(0, edit.index)
                    .map_or(TelnetStatus::Off, |terminal| terminal.telnet);
                terminal_rows(ui, draft, status);
            }
            Row::Keyboard => keyboard(ui, draft),
            Row::Keypad => keypad(ui, draft),
            Row::BaudRate => baud_rate(ui, draft),
            Row::Speaker => speaker(ui, draft, self.sample.audio_status),
            Row::Delay => delay(ui, draft),
            Row::Shift => shift(ui, draft),
            Row::ToggleInput => {
                Property::inspector("T input")
                    .hover("Add the T pin. Without it, every rising edge toggles Q.")
                    .toggle(ui, &mut draft.with_enable);
            }
            Row::Signed => signed(ui, draft),
            Row::CountLimit => count_limit(ui, draft),
            Row::Driver => driver(ui, draft),
            Row::ResetLevel => {
                active_level(ui, "Active level", &mut draft.invert_output);
            }
            Row::Blown => {
                let mut blown = draft.initial != 0;
                if Property::inspector("Blown").toggle(ui, &mut blown) {
                    draft.initial = u64::from(blown);
                }
            }
            Row::SdCapacity => {
                Property::inspector("Capacity").count(
                    ui,
                    &mut draft.sd_card.size_mib,
                    1..=crate::sdcard::MAX_SIZE_MIB,
                    " MiB",
                );
            }
            Row::Rectangle => rectangle(ui, draft),
            Row::NumberFormat => {
                let mut format = draft.number_format;
                if Property::inspector("Number format").choice(
                    ui,
                    &mut format,
                    NumberFormat::ALL.map(|choice| (choice, choice.name())),
                ) {
                    draft.set_number_format(format);
                }
            }
            Row::Value => {
                let title = match draft.kind {
                    Kind::Constant => "Value",
                    Kind::Demux => "Unselected output value",
                    _ => "Initial value",
                };
                let field = Property::inspector(title)
                    .hover("Decimal, 0x hexadecimal or 0b binary.")
                    .text(ui, &mut edit.fields.value, "");
                edit.apply |= entered(ui, &field);
            }
            Row::InputPin => input_pin(ui, draft, edit.fields.inferred_inout),
            Row::SwitchMemory => {
                if Property::inspector("Remember switch positions")
                    .hover(
                        "Use the current positions when resetting or after saving and reopening.",
                    )
                    .toggle(ui, &mut draft.remember_dip)
                    && draft.remember_dip
                    && let Signal::Bits(value, _) = self.sample.signals.source_value(edit.index)
                {
                    draft.initial = value;
                    edit.fields.value = format!("0x{value:X}");
                }
            }
            Row::LightColor => light_color(ui, draft),
            Row::ChipView => chip_view(ui, draft),
            Row::PinLayout => {
                Property::inspector("Pin layout").choice(
                    ui,
                    &mut draft.pin_layout,
                    PinLayout::ALL.map(|layout| (layout, layout.name())),
                );
            }
            Row::PinSpacing => node_pin_spacing(ui, draft),
        }
    }

    /// Draw one group below the property card.
    fn property_group(&self, ui: &mut Ui, group: Group, edit: &mut Edit) {
        match group {
            Group::RomContents => rom_contents(ui, &mut edit.draft, edit.fields),
            Group::KeyMatrix => key_matrix(ui),
            Group::SdImage => {
                inspector_section(ui, "SD IMAGE");
                let mut mount = false;
                inspector_card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    mount = sd_image_status(
                        &self.sample.signals,
                        ui,
                        &edit.draft.sd_card.image,
                        0,
                        edit.index,
                    );
                    mount |= sd_image_choice(ui, &mut edit.draft);
                });
                if mount {
                    edit.request = Some(Request::MountSdImage);
                }
            }
        }
    }

    /// The live value of a top-level component. Returns whether the clock's
    /// step button was clicked.
    fn live_value(&mut self, ui: &mut Ui, index: usize, node: &Node) -> bool {
        let signal = self.signal(index);
        if node.kind == Kind::Clock {
            inspector_section(ui, LIVE_SIGNALS);
            return clock_status(ui, node, signal, self.running);
        }
        if let Some(module) = &node.module {
            // The pins of a subcircuit are its live values.
            inspector_section(ui, LIVE_SIGNALS);
            self.inspector_pin =
                chip_inspector::subcircuit_pin_rows(ui, node, module, &self.sample.signals);
            if module.built_in {
                hint(
                    ui,
                    "VCC and GND are shown for reference in these digital models.",
                );
            }
        } else if let Some(title) = live_value_title(node) {
            inspector_section(ui, LIVE_SIGNALS);
            let pins = node.pins();
            signal_list(ui, |ui| {
                // A part with one pin, and a stored value, has a row of
                // its own. Every other part lists its pins.
                if pins.len() < 2 || title == STORED_VALUE {
                    self.level_row(ui, title, None, signal, node.number_format);
                }
                if pins.len() >= 2 {
                    // Pins that share a name are numbered in pin order.
                    let names: Vec<String> = pins.iter().map(|pin| node.pin_name(pin)).collect();
                    for (index, pin) in pins.iter().enumerate() {
                        let point = node.transform(pin.offset);
                        let level = self.visible_signal(point);
                        let name = &names[index];
                        let repeated = names.iter().filter(|other| *other == name).count() > 1;
                        let name = if repeated {
                            let number = names[..=index]
                                .iter()
                                .filter(|other| *other == name)
                                .count();
                            format!("{name} {number}")
                        } else {
                            name.clone()
                        };
                        self.level_row(ui, &name, Some(point), level, node.number_format);
                    }
                }
            });
        }
        false
    }

    /// Where the definition of a user subcircuit is stored and how many
    /// instances share it. `None` for other components.
    fn definition_note(&self, node: &Node) -> Option<String> {
        let module = node.module.as_ref().filter(|module| !module.built_in)?;
        Some(if module.embedded {
            match self.definition_instances(module) {
                0 | 1 => "Stored in this document. This is its only instance.".to_owned(),
                count => format!("Stored in this document. Shared by {count} instances."),
            }
        } else {
            format!("Linked file: {}", module.path.display())
        })
    }

    /// Store an edited component through the edit path that records undo.
    fn commit_node(&mut self, ui: &Ui, index: usize, original: &Node, mut draft: Node) {
        if draft == *original {
            return;
        }
        if draft.kind == Kind::DipSwitch && draft.bits > 1 {
            // An imported one-bit switch that was widened is saved as a bank.
            draft.original_id = Kind::DipSwitch.id().into();
        }
        if draft.kind == Kind::Rectangle {
            self.edit_rectangle(index, draft);
        } else {
            self.edit_node(index, draft);
        }
        ui.ctx().request_repaint();
    }

    /// Definition and navigation commands for the canvas context menu.
    pub(in crate::workbench) fn module_context_actions(
        &mut self,
        ui: &mut Ui,
        index: usize,
        editable: bool,
    ) -> bool {
        let Some(node) = self.visible_circuit().nodes.get(index) else {
            return false;
        };
        let actions = module_actions(node, editable);
        let shown = !actions.is_empty();
        for action in actions {
            if ui
                .add_enabled(action.enabled, egui::Button::new(action.title))
                .on_hover_text(action.hover)
                .clicked()
            {
                let node = node.clone();
                self.run_request(ui, action.request, index, &node);
                ui.close();
                break;
            }
        }
        shown
    }

    /// Run the request of a clicked button. `node` is the component at
    /// `index` of the visible circuit.
    fn run_request(&mut self, ui: &Ui, request: Request, index: usize, node: &Node) {
        match request {
            Request::InspectModule => {
                self.inspect_module_tab(index);
                ui.ctx().request_repaint();
            }
            Request::OpenModule => self.open_module_group(index, ui.ctx()),
            Request::EditDefinition => {
                if node.module_usable() {
                    self.open_subcircuit_tab(index, ui.ctx());
                } else if let Some(module) = &node.module
                    && let Err(error) = self.open_definition_editor(ui.ctx(), module.clone())
                {
                    self.notice = Some(error);
                }
                ui.ctx().request_repaint();
            }
            Request::MakeUnique => {
                if let Err(error) = self.make_definition_unique(index) {
                    self.notice = Some(error);
                }
            }
            Request::TraceInstructions => self.trace_instructions(index, node),
            Request::BrowseMemory => self.browse_memory(index, node),
            Request::SaveAudio => {
                if let Some(wav) = self.session.runtime().audio_monitor().recent_wav() {
                    self.save_analysis_file("speaker audio", "WAV audio", "wav", |_, output| {
                        output.write_all(&wav)
                    });
                }
            }
            Request::MountSdImage => {
                let image = self.visible_circuit().nodes[index].sd_card.image.clone();
                self.insert_sd_image(image);
            }
            Request::PulseClock => self.pulse_visible_clock(index),
        }
    }
}

fn module_parameters(ui: &mut Ui, edit: &mut Edit<'_>) {
    let Some(module) = edit
        .draft
        .module
        .as_ref()
        .filter(|module| module.parameters().next().is_some())
    else {
        return;
    };
    inspector_section(ui, "PARAMETERS");
    let values = &mut edit.fields.module_values;
    let stored = edit.draft.parameter_overrides();
    let mut apply = false;
    let mut reset = false;
    let mut replacement = None;
    inspector_card(ui, |ui| {
        for (node, id) in module.parameters() {
            let effective = stored
                .and_then(|overrides| overrides.get(&id).copied())
                .unwrap_or(node.initial);
            let input = values.entry(id).or_insert_with(|| effective.to_string());
            ui.push_id(id, |ui| {
                let field = Property::inspector(node.label.as_str()).text(ui, input, "");
                apply |= entered(ui, &field);
            });
        }
        ui.horizontal(|ui| {
            apply |= ui.button("Apply parameters").clicked();
            reset = ui.button("Use defaults").clicked();
        });
        if reset {
            values.clear();
        } else if apply {
            let parsed = module
                .parameters()
                .map(|(node, id)| {
                    crate::circuit::number(&values[&id])
                        .map(|value| (id, value, node.initial))
                        .ok_or_else(|| format!("{} needs an unsigned integer.", node.label))
                })
                .collect::<Result<Vec<_>, _>>()
                .and_then(|values| {
                    let values = values
                        .into_iter()
                        .filter_map(|(id, value, default)| {
                            (value != default).then_some((id, value))
                        })
                        .collect();
                    module.validate_overrides(&values)?;
                    Ok(values)
                });
            match parsed {
                Ok(values) => {
                    replacement = Some((!values.is_empty()).then(|| {
                        std::sync::Arc::new(crate::subcircuit::ModuleSetting::Overrides(values))
                    }))
                }
                Err(error) => warning(ui, &error),
            }
        }
    });
    if let Some(setting) = if reset { Some(None) } else { replacement } {
        edit.draft.module_setting = setting;
    }
}

/// The header of a digital component. A 74xx chip adds its operation and a
/// link to its datasheet.
fn digital_header(ui: &mut Ui, node: &Node, definition: Option<&str>) {
    let chip = node
        .module
        .as_ref()
        .filter(|module| module.built_in)
        .and_then(|_| chips::find(&node.original_id))
        .map(|index| &chips::CATALOG[index]);
    let description = chip.map_or(node.kind.description(), |chip| chip.description);
    node_header(
        ui,
        node.kind,
        node.name(),
        family(node),
        description,
        |ui| {
            if let Some(chip) = chip {
                ui.add_space(5.0);
                section(ui, "OPERATION");
                text(ui, chip.operation(), 12.0, TEXT);
                ui.hyperlink_to("Open datasheet ↗", chip.datasheet())
                    .on_hover_text("Open the Texas Instruments PDF in your browser");
            }
            if let Some(definition) = definition {
                ui.add_space(5.0);
                section(ui, "DEFINITION");
                text(ui, definition, 12.0, TEXT);
            }
        },
    );
}

/// Problems with the definition of a subcircuit instance.
fn module_status(ui: &mut Ui, node: &Node) {
    if let Some(error) = &node.module_error {
        warning(ui, error);
    }
    let Some(module) = &node.module else {
        return;
    };
    if module.generic {
        warning(
            ui,
            "This definition requires Digital’s generic circuit scripts.",
        );
    } else if !node.module_usable() {
        warning(ui, "This subcircuit uses an unsupported pin layout.");
    } else if module.circuit.unsupported() > 0 {
        warning(ui, "The definition contains unsupported parts or settings.");
    }
}

/// One wrapped row of action buttons. Returns the request of a clicked one.
fn action_row(ui: &mut Ui, actions: &[ActionButton]) -> Option<Request> {
    if actions.is_empty() {
        return None;
    }
    ui.add_space(5.0);
    ui.horizontal_wrapped(|ui| {
        let mut clicked = None;
        for action in actions {
            if ui
                .add_enabled(action.enabled, egui::Button::new(action.title))
                .on_hover_text(action.hover)
                .clicked()
            {
                clicked = Some(action.request);
            }
        }
        clicked
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::{Circuit, Point};
    use crate::subcircuit::{Module, component};
    use std::sync::Arc;

    #[test]
    fn definition_note_distinguishes_shared_embedded_and_linked_definitions() {
        let linked = Arc::new(
            Module::from_circuit(
                "library/Level.logicraft".into(),
                Circuit {
                    nodes: vec![Node::new(Kind::Output, Point(80, 0), "Q")],
                    ..Default::default()
                },
            )
            .unwrap(),
        );
        let embedded = Arc::new(Module {
            embedded: true,
            ..(*linked).clone()
        });
        let ctx = egui::Context::default();
        let mut workbench = Workbench::headless(&ctx, None);
        workbench.load(
            Circuit {
                nodes: vec![
                    component(linked, Point(0, 0)),
                    component(embedded.clone(), Point(0, 200)),
                    component(embedded, Point(0, 400)),
                ],
                ..Default::default()
            },
            "Top".into(),
            None,
        );
        let note = |workbench: &Workbench, index| {
            workbench.definition_note(&workbench.circuit().nodes[index])
        };
        assert_eq!(
            note(&workbench, 0).as_deref(),
            Some("Linked file: library/Level.logicraft")
        );
        assert_eq!(
            note(&workbench, 1).as_deref(),
            Some("Stored in this document. Shared by 2 instances.")
        );
        workbench.edit(|circuit| {
            circuit.nodes.pop();
        });
        assert_eq!(
            note(&workbench, 1).as_deref(),
            Some("Stored in this document. This is its only instance.")
        );
    }
}
