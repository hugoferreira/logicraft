//! Pins of a subcircuit instance and the dialog that assigns a circuit's
//! signals to the pins of a chip package.
use super::{
    Align2, BLUE, Color32, Context, FontId, HashMap, MINT, MINT_BG, MUTED, Module, Node, ORANGE,
    Point, Property, Rect, SURFACE, Sense, SignalView, TEXT, Ui, Workbench, egui, mono, paint,
    pos2, section, signal_color, text, vec2,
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

/// The pins of a subcircuit instance with their live values. Returns the
/// pin under the pointer.
pub(super) fn subcircuit_pin_table(
    ui: &mut Ui,
    node: &Node,
    module: &Module,
    sim: &SignalView,
) -> Option<Point> {
    let numbered = node.module_chip();
    let mut highlight = None;
    egui::CollapsingHeader::new(format!("Pins ({})", module.ports.len()))
        .id_salt("subcircuit pin table")
        .default_open(true)
        .show(ui, |ui| {
            let mut ports: Vec<_> = module.ports.iter().zip(node.pins()).collect();
            if numbered {
                ports.sort_by_key(|(port, _)| port.number);
            }

            let row_size = vec2(ui.available_width(), 22.0);
            let (header, _) = ui.allocate_exact_size(row_size, Sense::hover());
            let columns = |rect: Rect| {
                [
                    rect.left() + 5.0,
                    rect.left() + if numbered { 28.0 } else { 5.0 },
                    rect.right() - 89.0,
                    rect.right() - 52.0,
                    rect.right() - 6.0,
                ]
            };
            let headers = [
                if numbered { "#" } else { "" },
                "SIGNAL",
                "TYPE",
                "BITS",
                "VALUE",
            ];
            for (index, (x, header_text)) in columns(header).into_iter().zip(headers).enumerate() {
                let align = if index < 2 {
                    Align2::LEFT_CENTER
                } else {
                    Align2::RIGHT_CENTER
                };
                mono(
                    ui.painter(),
                    pos2(x, header.center().y),
                    align,
                    header_text,
                    9.0,
                    MUTED,
                );
            }
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                for (row, (port, pin)) in ports.into_iter().enumerate() {
                    let (rect, response) = ui.allocate_exact_size(row_size, Sense::hover());
                    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                    let [number, name, direction, width, value] = columns(rect);
                    let y = rect.center().y;
                    let point = node.transform(pin.offset);
                    let signal = sim.at(point);
                    let reading = module.circuit.nodes[port.node].format_signal(signal);
                    let supply = module.built_in && matches!(port.name.as_str(), "VCC" | "GND");
                    let (role, tint) = if supply {
                        ("PWR", ORANGE)
                    } else {
                        pin_role(port.output, port.bidirectional)
                    };
                    if response.hovered() {
                        painter.rect_filled(rect, 4.0, MINT_BG);
                        highlight = Some(point);
                    } else if row % 2 == 0 {
                        painter.rect_filled(rect, 4.0, SURFACE);
                    }
                    if numbered {
                        mono(
                            &painter,
                            pos2(number, y),
                            Align2::LEFT_CENTER,
                            &port.number.to_string(),
                            11.0,
                            MUTED,
                        );
                    }
                    for (x, alignment, label, font, color, available) in [
                        (
                            name,
                            Align2::LEFT_CENTER,
                            port.name.as_str(),
                            FontId::proportional(11.5),
                            TEXT,
                            direction - name - 32.0,
                        ),
                        (
                            value,
                            Align2::RIGHT_CENTER,
                            reading.as_str(),
                            FontId::monospace(10.5),
                            signal_color(signal),
                            value - width - 6.0,
                        ),
                    ] {
                        let galley =
                            paint::one_line(&painter, label, font, color, available.max(6.0));
                        painter.galley(
                            alignment.anchor_size(pos2(x, y), galley.size()).min,
                            galley,
                            color,
                        );
                    }
                    mono(
                        &painter,
                        pos2(direction, y),
                        Align2::RIGHT_CENTER,
                        role,
                        9.5,
                        tint,
                    );
                    mono(
                        &painter,
                        pos2(width, y),
                        Align2::RIGHT_CENTER,
                        &port.bits.to_string(),
                        10.5,
                        MUTED,
                    );
                    let number = if numbered {
                        format!("Pin {} · ", port.number)
                    } else {
                        String::new()
                    };
                    let details = format!(
                        "{number}{} · {role} · {} bit · {reading}",
                        port.name, port.bits
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &details)
                    });
                    response.on_hover_text(details);
                }
            });
        });
    highlight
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
