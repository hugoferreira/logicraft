//! Pins of a subcircuit instance and the dialog that assigns a circuit's
//! signals to the pins of a chip package.
use super::{
    Align2, BLUE, Color32, Context, HashMap, MINT, MUTED, Module, Node, ORANGE, Point, Property,
    Sense, SignalMarker, SignalRow, SignalValue, SignalView, TEXT, Ui, Workbench, egui, mono,
    section, signal_color, signal_list, text, vec2,
};
use crate::package::{MAX_PACKAGE_PINS, MAX_PIN_SPACING};

fn pin_role(output: bool, bidirectional: bool) -> (&'static str, Color32) {
    if bidirectional {
        ("INOUT", TEXT)
    } else if output {
        ("OUT", BLUE)
    } else {
        ("IN", MINT)
    }
}

/// Draws the live pins in package order when numbered and returns the point under
/// the pointer. O(P log P + L) time for P pins and L rendered text characters,
/// with O(P + L) auxiliary space.
pub(super) fn subcircuit_pin_rows(
    ui: &mut Ui,
    node: &Node,
    module: &Module,
    sim: &SignalView,
) -> Option<Point> {
    let numbered = node.module_chip();
    let mut ports: Vec<_> = module.ports.iter().zip(node.pins()).collect();
    if numbered {
        ports.sort_by_key(|(port, _)| port.number);
    }
    let mut highlighted = None;
    signal_list(ui, |ui| {
        for (port, pin) in ports {
            let point = node.transform(pin.offset);
            let signal = sim.at(point);
            let tint = signal_color(signal);
            let value = module.circuit.nodes[port.node].format_signal(signal);
            let numbered_name;
            let name = if numbered {
                numbered_name = format!("{} · {}", port.number, port.name);
                &numbered_name
            } else {
                &port.name
            };
            let direction = if module.built_in && matches!(port.name.as_str(), "VCC" | "GND") {
                "PWR"
            } else {
                pin_role(port.output, port.bidirectional).0
            };
            let row = SignalRow {
                name,
                marker: SignalMarker::Level(tint),
                value: SignalValue::Level(&value, tint),
                sense: Sense::hover(),
            }
            .show(ui)
            .response;
            if row.hovered() {
                highlighted = Some(point);
            }
            let bits = if port.bits == 1 { "bit" } else { "bits" };
            let details = format!("{name} · {direction} · {} {bits} · {value}", port.bits);
            row.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &details));
            row.on_hover_text(details);
        }
    });
    highlighted
}

impl Workbench {
    pub(in crate::workbench) fn chip_layout_dialog(&mut self, ctx: &Context) {
        let Some(editor) = &mut self.chip_editor else {
            return;
        };
        let mut accept = false;
        let mut cancel = false;
        let dialog = egui::Modal::new(egui::Id::new("chip pin layout")).show(ctx, |ui| {
            ui.set_width(526.0);
            ui.heading("Chip pin layout");
            text(
                ui,
                "Set the symbol used when this circuit is inserted into another one.",
                12.5,
                MUTED,
            );
            let form = |ui: &mut Ui, rows: &mut dyn FnMut(&mut Ui)| {
                ui.allocate_ui(vec2(260.0, 0.0), |ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    rows(ui);
                });
            };
            form(ui, &mut |ui| {
                Property::settings("Chip package")
                    .hover("Use a chip package for this circuit")
                    .toggle(ui, &mut editor.enabled);
            });
            if editor.enabled {
                form(ui, &mut |ui| {
                    Property::settings("Total pins").step(2.0).count(
                        ui,
                        &mut editor.package.count,
                        2..=MAX_PACKAGE_PINS,
                        "",
                    );
                    Property::settings("Package width").count(
                        ui,
                        &mut editor.package.width,
                        logicraft_circuit::Symbol::WIDTH,
                        " grid steps",
                    );
                    Property::settings("Pin spacing")
                        .hover("Distance between neighboring pins along each row")
                        .count(
                            ui,
                            &mut editor.package.spacing,
                            1..=MAX_PIN_SPACING,
                            " grid steps",
                        );
                });
                ui.separator();
                ui.columns(2, |columns| {
                    let [left, right] = columns else {
                        return;
                    };
                    section(left, "CIRCUIT SIGNALS");
                    egui::ScrollArea::vertical()
                        .id_salt("assignment")
                        .max_height(276.0)
                        .show(left, |ui| {
                            for port in &mut editor.ports {
                                ui.horizontal(|ui| {
                                    ui.add_sized(
                                        [34.0, 20.0],
                                        egui::DragValue::new(&mut port.number)
                                            .range(1..=MAX_PACKAGE_PINS)
                                            .clamp_existing_to_range(false),
                                    );
                                    let (role, color) = pin_role(port.output, port.bidirectional);
                                    text(ui, role, 10.0, color);
                                    let name = if port.name.is_empty() {
                                        "Unlabeled"
                                    } else {
                                        &port.name
                                    };
                                    ui.add(egui::Label::new(name).truncate())
                                        .on_hover_text(name);
                                });
                            }
                        });
                    if left
                        .button("Auto-number")
                        .on_hover_text("Assign pins in signal order starting at pin 1")
                        .clicked()
                    {
                        editor.auto_number();
                    }
                    section(right, "PIN ROWS · NOTCH AT TOP");
                    let count = editor.package.count;
                    let rows = count / 2;
                    let mut assigned = HashMap::new();
                    for port in &editor.ports {
                        assigned.entry(port.number).or_insert(port.name.as_str());
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("package preview")
                        .max_height(276.0)
                        .show_rows(right, 22.0, usize::from(rows), |ui, visible| {
                            for row in visible {
                                ui.columns(2, |columns| {
                                    let left = row as u16 + 1;
                                    let right = count - row as u16;
                                    for (ui, number) in columns.iter_mut().zip([left, right]) {
                                        ui.horizontal(|ui| {
                                            mono(
                                                ui.painter(),
                                                ui.next_widget_position() + vec2(0.0, 9.0),
                                                Align2::LEFT_CENTER,
                                                &number.to_string(),
                                                10.0,
                                                BLUE,
                                            );
                                            ui.add_space(30.0);
                                            let name =
                                                assigned.get(&number).copied().unwrap_or("—");
                                            ui.add(egui::Label::new(name).truncate())
                                                .on_hover_text(name);
                                        });
                                    }
                                });
                            }
                        });
                });
            }
            let issue = editor.issue();
            if let Some(issue) = issue {
                text(ui, issue, 12.0, ORANGE);
            }
            ui.separator();
            ui.horizontal(|ui| {
                accept = ui
                    .add_enabled(issue.is_none(), egui::Button::new("Apply layout"))
                    .clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if accept {
            let editor = self.chip_editor.take().unwrap();
            self.edit(|circuit| editor.apply(circuit));
        } else if cancel || dialog.should_close() {
            self.chip_editor = None;
        }
    }
}
