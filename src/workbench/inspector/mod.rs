//! The Inspector panel: its tabs, the dispatch on the selection, and the
//! pieces that the digital and analog Inspectors share.
use super::{
    Action, Align, Align2, Analysis, Arc, AudioStatus, BLUE, BORDER, ButtonMode, Circuit, Color32,
    Command, Context, FontId, Frame, HashMap, Icon, Key, KeyboardMode, KeypadMode, Kind, Layout,
    MINT, MINT_BG, MUTED, Margin, Module, Node, NumberFormat, ORANGE, Point, PropertyDraft,
    RECTANGLE_SIZE, RED, Rect, Response, RichText, RomImage, SURFACE, Selected, Sense, Signal,
    SignalView, Splitter, Stroke, TEXT, TOP, Ui, Workbench, bar_button_sized, card_frame, chips,
    egui, format_quantity, keycapture, label, mask, memory, mono, number, paint, panel_rows, pos2,
    section, segments, signal_color, terminal, text, vec2,
};
use crate::widgets::{
    Property, SignalMarker, SignalRow, SignalValue, hint, inspector_card, signal_list, warning,
};

mod chip_inspector;
mod clock_inspector;
mod memory_inspector;
mod node_inspector;
mod signal_inspector;

pub(super) use clock_inspector::{clock_controls, fast_clock, toggling_label};
#[cfg(test)]
pub(super) use node_inspector::{Row, actions, live_value_title};

/// Title of the section that holds the editable rows of a component.
pub(super) const PROPERTIES: &str = "PROPERTIES";
/// Title of the section that holds the live value of a digital selection.
pub(super) const LIVE_SIGNALS: &str = "LIVE SIGNALS";
/// Title of the section that holds the live readings of an analog selection.
pub(super) const LIVE_MEASUREMENTS: &str = "LIVE MEASUREMENTS";
pub(super) const SELECTED_WIRE: &str = "SELECTED WIRE";
pub(super) const DELETE_WIRE: &str = "Delete wire";
/// Title of the button that stores the text fields of a property card.
pub(super) const APPLY: &str = "Apply";
pub(super) const EMPTY_STATE: &str = "Select a component or wire to inspect it.";

/// Gap between two sections of the Inspector.
const SECTION_GAP: f32 = 9.0;

/// A section title with the gap that separates it from the section above.
pub(super) fn inspector_section(ui: &mut Ui, title: &str) {
    ui.add_space(SECTION_GAP);
    section(ui, title);
}

/// Icon, name, family and description of a component. `details` adds rows
/// below the description.
pub(super) fn node_header(
    ui: &mut Ui,
    kind: Kind,
    name: &str,
    family: &str,
    description: &str,
    details: impl FnOnce(&mut Ui),
) {
    box_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (tile, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
            ui.painter().rect_filled(tile, 7.0, MINT_BG);
            paint::component_icon(ui.painter(), tile.center(), kind, MINT);
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.add(egui::Label::new(RichText::new(name).size(16.0).strong()).wrap());
                text(ui, family, 11.5, MUTED);
            });
        });
        ui.add_space(2.0);
        text(ui, description, 12.0, MUTED);
        details(ui);
    });
}

/// The family named under a component's name in its header.
pub(super) fn family(node: &Node) -> &'static str {
    let kind = node.kind;
    if matches!(kind, Kind::Analog(_)) {
        "Analog part"
    } else if node.module.as_ref().is_some_and(|module| module.built_in) {
        "74xx logic"
    } else if kind == Kind::Subcircuit {
        "Subcircuit"
    } else if kind.fan_in() {
        "Logic gate"
    } else if kind.source() {
        "Signal source"
    } else if kind.sink() {
        "Signal monitor"
    } else if kind.stores_data() {
        "Sequential logic"
    } else {
        "Component"
    }
}

/// The message of an Inspector with nothing selected.
pub(super) fn empty_state(ui: &mut Ui) {
    text(ui, EMPTY_STATE, 13.0, MUTED);
}

/// Whether the Inspector edits the stored value of `node` as text.
pub(super) fn has_value_field(node: &Node) -> bool {
    matches!(
        node.kind,
        Kind::Input | Kind::DipSwitch | Kind::Constant | Kind::Demux
    ) || node.kind.initial_storage_value()
}

impl PropertyDraft {
    fn new(circuit: &Circuit, index: usize) -> Self {
        let node = &circuit.nodes[index];
        Self {
            label: node.label.clone(),
            value: node.initial.to_string(),
            stored: (node.label.clone(), node.initial),
            splitter: node.splitter.as_deref().cloned(),
            rom_text: None,
            rom_error: None,
            module_values: Default::default(),
            inferred_inout: node.kind == Kind::Input
                && node.bidirectional.is_none()
                && node.high_z
                && node.three_state
                && crate::circuit::topology::bidirectional_ports(circuit).contains(&index),
        }
    }

    /// Refill a text field whose stored value changed outside the field.
    fn sync(&mut self, node: &Node) {
        if node.label != self.stored.0 {
            self.label.clone_from(&node.label);
            self.stored.0.clone_from(&node.label);
        }
        if node.initial != self.stored.1 {
            if number(&self.value) != Some(node.initial) {
                self.value = node.initial.to_string();
            }
            self.stored.1 = node.initial;
        }
    }

    /// The label row of a component. Returns whether Return was pressed in
    /// it.
    pub(super) fn label_row(&mut self, ui: &mut Ui, node: &Node) -> bool {
        let row = if node.kind == Kind::Tunnel {
            Property::inspector("Net name")
                .hover("Tunnels with the same name are connected.")
                .text(ui, &mut self.label, "Shared name")
        } else {
            Property::inspector("Label")
                .hover("Name shown on the canvas and in signal lists.")
                .text(ui, &mut self.label, "Optional")
        };
        entered(ui, &row)
    }

    /// The typed value of a component that has a value field. The inner
    /// `None` is text that is no number.
    fn typed_value(&self, node: &Node) -> Option<Option<u64>> {
        has_value_field(node).then(|| number(&self.value))
    }

    /// Whether every text field holds something that can be stored.
    fn valid(&self, node: &Node) -> bool {
        self.typed_value(node) != Some(None)
            && self
                .splitter
                .as_ref()
                .is_none_or(|splitter| splitter.ports.is_ok())
    }

    /// Whether a text field differs from what `node` stores.
    fn pending(&self, node: &Node) -> bool {
        self.label != node.label
            || self
                .typed_value(node)
                .is_some_and(|value| value != Some(node.initial))
            || self.splitter.as_ref() != node.splitter.as_deref()
    }

    /// The Apply button, shown while a text field differs from `node`.
    /// Returns whether it was clicked.
    pub(super) fn apply_row(&self, ui: &mut Ui, node: &Node) -> bool {
        if !self.pending(node) {
            return false;
        }
        ui.horizontal(|ui| {
            let apply = ui
                .add_enabled(self.valid(node), egui::Button::new(APPLY))
                .on_hover_text("Store the typed values. You can also press Return.")
                .clicked();
            if self.typed_value(node) == Some(None) {
                warning(ui, "Enter a valid number.");
            }
            apply
        })
        .inner
    }

    /// Copy the text fields into `draft`. Nothing is copied while one of
    /// them is invalid.
    pub(super) fn apply(&self, draft: &mut Node) {
        if !self.valid(draft) {
            return;
        }
        draft.label.clone_from(&self.label);
        if let Some(Some(value)) = self.typed_value(draft) {
            draft.initial = value;
        }
        if let Some(splitter) = &self.splitter {
            draft.splitter = Some(Box::new(splitter.clone()));
        }
    }
}

/// Whether Return ended the edit of a text field.
pub(super) fn entered(ui: &Ui, field: &Response) -> bool {
    field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter))
}

impl Workbench {
    pub(super) fn inspector_tabs(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for (title, signals) in [("Inspector", false), ("Signals", true)] {
                let active = self.signals_tab == signals;
                let (rect, res) = ui.allocate_exact_size(
                    vec2(if signals { 70.0 } else { 83.0 }, 28.0),
                    Sense::click(),
                );
                label(
                    ui.painter(),
                    rect.left_center() + vec2(2.0, -2.0),
                    Align2::LEFT_CENTER,
                    title,
                    15.0,
                    if active { TEXT } else { MUTED },
                );
                if active {
                    ui.painter().hline(
                        rect.left()..=rect.right() - 10.0,
                        rect.bottom(),
                        Stroke::new(2.0, MINT),
                    );
                }
                res.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title)
                });
                if res.clicked() {
                    self.signals_tab = signals;
                }
                res.context_menu(|ui| {
                    if ui.button("Hide inspector").clicked() {
                        self.panels.inspector = false;
                        ui.close();
                    }
                });
            }
        });
        ui.separator();
    }

    pub(super) fn inspector(&mut self, ui: &mut Ui) {
        if self.circuit.analog.is_some() {
            self.analog_inspector(ui);
            return;
        }
        self.inspector_tabs(ui);
        let conflicts = self
            .prepare_conflict_scope()
            .map_or(0, |scope| self.conflict_points(scope).count());
        if conflicts > 0 {
            ui.horizontal(|ui| {
                text(ui, format!("{conflicts} conflicting net(s)"), 12.0, RED);
                if ui.small_button("Next conflict").clicked() {
                    self.next_conflict();
                }
            });
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.signals_tab {
                    self.signal_inspector(ui);
                    ui.add_space(10.0);
                    if ui.button("Open timing view").clicked() {
                        self.set_analysis(Analysis::Timing);
                    }
                    return;
                }
                match self.selected {
                    Some(Selected::Node(index)) => self.node_inspector(ui, index),
                    Some(Selected::Wire(index)) => self.wire_inspector(ui, index),
                    None if !self.region.is_empty() => self.region_inspector(ui),
                    None => {
                        empty_state(ui);
                        // The circuit's signals belong to the Signals tab.
                        // The Inspector lists them only while nothing is
                        // selected.
                        ui.add_space(SECTION_GAP);
                        self.signal_inspector(ui);
                    }
                }
            });
    }

    /// Take the text fields of the selected component, creating them on the
    /// first frame of a selection. The caller stores them back in
    /// `self.property` once the form is drawn.
    pub(super) fn take_property_draft(&mut self, index: usize) -> PropertyDraft {
        let mut fields = self
            .property
            .take()
            .unwrap_or_else(|| PropertyDraft::new(&self.circuit, index));
        fields.sync(&self.circuit.nodes[index]);
        fields
    }

    /// The Inspector of a selected wire in either domain and in a subcircuit
    /// view: end points, edit actions, then the live reading.
    pub(super) fn wire_inspector(&mut self, ui: &mut Ui, index: usize) {
        let wire = self.visible_circuit().wires[index];
        section(ui, SELECTED_WIRE);
        inspector_card(ui, |ui| {
            for (title, Point(x, y)) in [("From", wire.0), ("To", wire.1)] {
                Property::inspector(title).value(ui, &format!("{x}, {y}"), TEXT);
            }
        });
        if self.module_view().is_none() {
            ui.add_space(5.0);
            if self.circuit.analog.is_some() && ui.button("Convert to physical wire").clicked() {
                if let Err(error) = self.convert_physical_wire(index) {
                    self.notice = Some(error.into());
                }
                return;
            }
            if ui.button(DELETE_WIRE).clicked() {
                self.delete();
                return;
            }
        }
        let point = wire.0;
        if self.circuit.analog.is_some() {
            inspector_section(ui, LIVE_MEASUREMENTS);
            signal_list(ui, |ui| {
                self.voltage_row(
                    ui,
                    "Voltage",
                    point,
                    &format!("Wire {},{}", point.0, point.1),
                );
            });
            return;
        }
        inspector_section(ui, LIVE_SIGNALS);
        let signal = self.visible_signal(point);
        signal_list(ui, |ui| {
            self.level_row(ui, "Signal", Some(point), signal, NumberFormat::Automatic);
        });
        let width = self
            .module_view()
            .is_none()
            .then(|| self.sample.signals.width_at(point))
            .flatten();
        if let Some(issue) = self.visible_issue(point) {
            warning(ui, issue);
        } else if let Some(width) = width {
            hint(
                ui,
                format!("{width} bit{}", if width == 1 { "" } else { "s" }),
            );
        }
    }

    pub(super) fn convert_physical_wire(&mut self, index: usize) -> Result<usize, &'static str> {
        const SPLIT: &str = "Split this segment before converting it to a physical wire.";
        if self.circuit.analog.is_none() {
            return Err("Physical wires are available only in analog circuits.");
        }
        let wire = *self
            .circuit
            .wires
            .get(index)
            .ok_or("No wire at that index.")?;
        let dx = wire.1.0.checked_sub(wire.0.0).ok_or(SPLIT)?;
        let dy = wire.1.1.checked_sub(wire.0.1).ok_or(SPLIT)?;
        let grid = crate::circuit::GRID;
        let anchor = wire.0 + Point(dx / (2 * grid) * grid, dy / (2 * grid) * grid);
        let part = crate::analog::Part::PhysicalWire;
        let mut node = Node::new(Kind::Analog(part), anchor, "");
        node.analog
            .set_geometry(part, &[wire.0 - anchor, wire.1 - anchor]);
        if node.analog.geometry().is_none() {
            return Err(SPLIT);
        }
        let component = self.circuit.nodes.len();
        self.edit(|circuit| {
            circuit.wires.remove(index);
            circuit.nodes.push(node);
        });
        self.select(Some(Selected::Node(component)));
        Ok(component)
    }

    /// One live digital value. Hovering the row marks `point` on the canvas.
    pub(super) fn level_row(
        &mut self,
        ui: &mut Ui,
        name: &str,
        point: Option<Point>,
        signal: Signal,
        format: NumberFormat,
    ) {
        let value = signal.display_as(format);
        let tint = signal_color(signal);
        let row = SignalRow {
            name,
            marker: SignalMarker::Level(tint),
            value: SignalValue::Level(&value, tint),
            sense: Sense::hover(),
        }
        .show(ui)
        .response;
        if row.hovered() && point.is_some() {
            self.inspector_pin = point;
        }
        row.on_hover_text(format!("{name} · {value}"));
    }

    /// The read-only Inspector of a subcircuit view.
    pub(super) fn module_inspector(&mut self, ui: &mut Ui) {
        let view = self.module_view().unwrap().clone();
        let name = view
            .module
            .path
            .file_stem()
            .filter(|_| !view.module.embedded)
            .unwrap_or(view.module.path.as_os_str())
            .to_string_lossy();
        ui.add(
            egui::Label::new(RichText::new(name).heading())
                .truncate()
                .sense(Sense::click()),
        )
        .context_menu(|ui| {
            if ui.button("Hide inspector").clicked() {
                self.panels.inspector = false;
                ui.close();
            }
        });
        text(ui, "Subcircuit · live signals of one instance", 12.0, MUTED);
        if view.module.built_in {
            hint(ui, "This view is read-only.");
        } else if view.module.embedded {
            hint(
                ui,
                "This view is read-only. Edit the definition to change every instance.",
            );
        } else {
            hint(
                ui,
                format!(
                    "This view is read-only. The definition is the file {}.",
                    view.module.path.display()
                ),
            );
        }
        let mut show_parent = false;
        ui.horizontal_wrapped(|ui| {
            if view.module.embedded
                && ui.button("Edit definition").clicked()
                && let Err(error) = self.open_definition_editor(ui.ctx(), view.module.clone())
            {
                self.notice = Some(error);
            }
            show_parent = self.parent_view().is_some()
                && ui
                    .button("Show in parent")
                    .on_hover_text("Switch to the view that contains this instance and select it.")
                    .clicked();
        });
        if show_parent {
            // The selection now indexes the parent, not the circuit of `view`.
            self.show_in_parent();
            ui.ctx().request_repaint();
            return;
        }
        ui.separator();
        if self.view_scope().is_none() {
            warning(ui, "This instance is outside the simulated hierarchy.");
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                match self.selected {
                    Some(Selected::Node(index)) => {
                        let node = &view.module.circuit.nodes[index];
                        self.module_node_inspector(ui, index, node);
                    }
                    Some(Selected::Wire(index)) => self.wire_inspector(ui, index),
                    None if !self.region.is_empty() => self.region_inspector(ui),
                    None => empty_state(ui),
                }
                inspector_section(ui, "PUBLIC PINS");
                signal_list(ui, |ui| {
                    for port in &view.module.ports {
                        let node = &view.module.circuit.nodes[port.node];
                        let signal = self.visible_signal(node.pos);
                        self.level_row(ui, &port.name, Some(node.pos), signal, node.number_format);
                    }
                });
            });
    }
}

fn box_frame() -> Frame {
    card_frame(SURFACE, 7, Margin::same(10))
}

#[cfg(test)]
mod tests;
