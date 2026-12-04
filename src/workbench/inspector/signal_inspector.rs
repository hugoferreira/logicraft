//! The list of the circuit's live signals and the dialog that sets the value
//! of an input.
use super::{
    Command, Context, Key, Kind, LIVE_SIGNALS, MINT, MUTED, ORANGE, Selected, Sense, Signal,
    SignalMarker, SignalRow, SignalValue, Ui, Workbench, egui, fast_clock, mask, number,
    panel_rows, section, signal_color, signal_list, text, toggling_label,
};
use crate::widgets::SIGNAL_ROW_HEIGHT;

impl Workbench {
    pub(in crate::workbench) fn live_input_dialog(&mut self, ctx: &Context) {
        let Some(index) = self.live_input.as_ref().map(|edit| edit.index) else {
            return;
        };
        let node = &self.visible_circuit().nodes[index];
        let width = node.bits;
        let can_float = node.can_float();
        let title = format!("Set {}", node.display_label());
        let edit = self.live_input.as_mut().unwrap();
        let mut result = None;
        let dialog = egui::Modal::new(egui::Id::new("live input value")).show(ctx, |ui| {
            ui.set_min_width(265.0);
            ui.heading(title);
            text(ui, format!("{width}-bit value"), 13.0, MUTED);
            let field = ui.add(
                egui::TextEdit::singleline(&mut edit.value)
                    .hint_text("Decimal, 0x hex, or 0b binary")
                    .desired_width(f32::INFINITY),
            );
            if edit.focus {
                field.request_focus();
                edit.focus = false;
            }
            let value = number(&edit.value).filter(|value| *value <= mask(width));
            if value.is_none() {
                text(
                    ui,
                    format!("Enter a value from 0 to {}.", mask(width)),
                    12.0,
                    ORANGE,
                );
            }
            ui.horizontal(|ui| {
                let confirmed = ui
                    .add_enabled(value.is_some(), egui::Button::new("Set value"))
                    .clicked()
                    || field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if confirmed && let Some(value) = value {
                    result = Some(Some(Signal::Bits(value, width)));
                }
                if can_float && ui.button("Set Z").clicked() {
                    result = Some(Some(Signal::Z));
                }
                if ui.button("Cancel").clicked() {
                    result = Some(None);
                }
            });
        });
        if let Some(signal) = result.flatten() {
            self.set_visible_input(index, signal);
        }
        if result.is_some() || dialog.should_close() {
            self.live_input = None;
        }
    }

    pub(super) fn signal_inspector(&mut self, ui: &mut Ui) {
        section(ui, LIVE_SIGNALS);
        let count = self.scene.signals.len();
        if count == 0 {
            text(ui, "Add inputs or outputs to monitor signals.", 13.0, MUTED);
            return;
        }
        signal_list(ui, |ui| self.signal_rows(ui, count));
        if self.sample.signals.oscillating {
            text(ui, "The circuit is oscillating.", 12.0, ORANGE);
        }
    }

    fn signal_rows(&mut self, ui: &mut Ui, count: usize) {
        panel_rows(
            ui,
            "live signal rows",
            count,
            SIGNAL_ROW_HEIGHT,
            |ui, row| {
                let index = self.scene.signals[row];
                let node = &self.circuit().nodes[index];
                let signal = self.signal(index);
                let toggling = fast_clock(node, self.running);
                let tint = if toggling { MINT } else { signal_color(signal) };
                let clickable = matches!(node.kind, Kind::Input | Kind::DipSwitch)
                    || node.kind == Kind::Clock && !node.realtime;
                let name = node.display_label();
                let signal_text = if toggling {
                    "Toggling".to_owned()
                } else {
                    node.format_signal(signal)
                };
                let response = SignalRow {
                    name,
                    marker: SignalMarker::Level(tint),
                    value: SignalValue::Level(&signal_text, tint),
                    sense: Sense::click(),
                }
                .show(ui)
                .response;
                let tip = if clickable {
                    "Change signal value"
                } else {
                    "Select this component"
                };
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        format!("{name}: {tip}"),
                    )
                });
                let response = if toggling {
                    response.on_hover_text(toggling_label(node))
                } else {
                    response.on_hover_text(format!("{tip} · {signal_text}"))
                };
                if response.clicked() {
                    self.select(Some(Selected::Node(index)));
                    if clickable {
                        self.activate_source(index);
                    }
                }
                response.context_menu(|ui| {
                    if self.circuit().nodes[index].can_float()
                        && ui.button("Disconnect signal (Z)").clicked()
                    {
                        self.command(Command::SetInput(index, Signal::Z));
                        ui.close();
                    }
                });
            },
        );
    }
}
