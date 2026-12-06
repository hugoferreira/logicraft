//! Clock settings shared by the Inspector, the simulation settings and the
//! canvas.
use super::{
    Align, Align2, FontId, Frame, Icon, Key, Kind, Layout, MINT, MUTED, Margin, Node, Property,
    Rect, RichText, Sense, Signal, Ui, bar_button_sized, egui, format_quantity, pos2, segments,
    signal_color, text, vec2, warning,
};
use crate::circuit::MAX_PACED_CLOCK_HZ;
use crate::widgets::{CONTROL_NUMBER, CONTROL_PADDING, Form, control_frame_shape};

pub(in crate::workbench) fn fast_clock(clock: &Node, running: bool) -> bool {
    clock.kind == Kind::Clock && clock.realtime && running && clock.frequency > 30
}

pub(in crate::workbench) fn toggling_label(clock: &Node) -> String {
    if clock.clock_unpaced() {
        "Toggling (maximum speed)".to_owned()
    } else {
        format!(
            "Toggling ({})",
            format_quantity(f64::from(clock.frequency), "Hz")
        )
    }
}

/// The settings of a clock, a divider, then its level and the step button.
/// Returns whether the step button was clicked.
pub(in crate::workbench) fn clock_controls(
    ui: &mut Ui,
    form: Form,
    clock: &mut Node,
    signal: Signal,
    running: bool,
    identity: (usize, u64),
) -> bool {
    clock_settings(ui, form, clock, identity);
    ui.separator();
    clock_status(ui, clock, signal, running)
}

/// Mode, speed, frequency and duty cycle of a clock. `identity` is the
/// clock's index and the circuit revision, which scope the typed entries.
pub(super) fn clock_settings(ui: &mut Ui, form: Form, clock: &mut Node, identity: (usize, u64)) {
    segments(
        ui,
        &mut clock.realtime,
        &[
            (
                true,
                "Automatic",
                "Tick at the configured frequency when the simulation runs",
            ),
            (false, "Manual", "Advance this clock one edge at a time"),
        ],
    );
    if !clock.realtime {
        return;
    }
    let mut unpaced = clock.clock_unpaced();
    if Property::new(form, "Maximum speed")
        .hover("Advance as fast as the simulator can settle each edge")
        .toggle(ui, &mut unpaced)
    {
        clock.frequency = if unpaced { i32::MAX as u32 } else { 1_000 };
    }
    if !unpaced {
        clock.frequency = clock_number(
            ui,
            form,
            identity,
            "Frequency",
            "Hz",
            clock.frequency,
            MAX_PACED_CLOCK_HZ,
        );
        clock.duty = clock_number(
            ui,
            form,
            identity,
            "High time",
            "%",
            u32::from(clock.duty),
            99,
        ) as u8;
    }
}

/// The live level of a clock and the button that steps one edge. Returns
/// whether the button was clicked.
pub(super) fn clock_status(ui: &mut Ui, clock: &Node, signal: Signal, running: bool) -> bool {
    ui.horizontal(|ui| {
        if fast_clock(clock, running) {
            text(ui, toggling_label(clock), 12.0, MINT);
        } else {
            let level = match signal {
                Signal::Bits(1, 1) => "High (1)",
                Signal::Bits(0, 1) => "Low (0)",
                _ => "Level unavailable",
            };
            text(ui, level, 12.0, signal_color(signal));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            bar_button_sized(
                ui,
                Icon::Step,
                "Step edge",
                vec2(91.0, 24.0),
                false,
                true,
                "Flip this clock once, even while paused",
            )
            .clicked()
        })
        .inner
    })
    .inner
}

/// A whole number that is applied with Return or the Set button. The Set
/// button takes the place of the unit while the entry differs from `current`.
fn clock_number(
    ui: &mut Ui,
    form: Form,
    (index, revision): (usize, u64),
    caption: &'static str,
    unit: &'static str,
    mut current: u32,
    max: u32,
) -> u32 {
    const SET_WIDTH: f32 = 30.0;
    let id = ui.scope_id().with((caption, index));
    let mut entry = ui
        .data_mut(|data| data.get_temp::<(u64, String)>(id))
        .filter(|(saved_revision, _)| *saved_revision == revision)
        .map_or_else(|| current.to_string(), |(_, entry)| entry);
    let invalid = Property::new(form, caption).show(ui, |ui| {
        let candidate = |entry: &str| {
            entry
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|value| (1..=max).contains(value))
        };
        let pending = candidate(&entry).is_some_and(|value| value != current);
        let (field, _) = ui.allocate_exact_size(ui.spacing().interact_size, Sense::hover());
        let hint = if unit == "%" {
            "Percentage of each clock cycle spent high."
        } else {
            "Complete high-low cycles per second."
        };
        let frame = ui.painter().add(egui::Shape::Noop);
        let font = FontId::monospace(CONTROL_NUMBER);
        let content = field.shrink2(vec2(CONTROL_PADDING, 0.0));
        let trailing = if pending {
            SET_WIDTH
        } else {
            let unit = ui.painter().text(
                content.right_center(),
                Align2::RIGHT_CENTER,
                unit,
                font.clone(),
                MUTED,
            );
            unit.width()
        };
        let inner = content.with_max_x(content.right() - trailing - 4.0);
        let response = ui.place(
            inner,
            egui::TextEdit::singleline(&mut entry)
                .id(id)
                .frame(Frame::NONE)
                .desired_width(inner.width())
                .min_size(inner.size())
                .align(egui::Align2::RIGHT_CENTER)
                .margin(Margin::ZERO)
                .font(font),
        );
        ui.painter().set(
            frame,
            control_frame_shape(field, response.hovered(), response.has_focus()),
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("{caption} ({unit})"))
        });
        let response = response.on_hover_text(hint);
        let enter = (response.has_focus() || response.lost_focus())
            && ui.input(|input| input.key_pressed(Key::Enter));
        let set = pending
            && ui
                .place(
                    Rect::from_min_max(
                        pos2(content.right() - SET_WIDTH, field.top() + 4.0),
                        pos2(content.right(), field.bottom() - 4.0),
                    ),
                    egui::Button::new(RichText::new("Set").size(11.0).color(MINT)).small(),
                )
                .on_hover_text("Apply the value. You can also press Return.")
                .clicked();
        let candidate = candidate(&entry);
        if (enter || set)
            && let Some(value) = candidate
        {
            current = value;
        }
        candidate.is_none()
    });
    if invalid {
        warning(ui, format!("Enter a whole number from 1 to {max} {unit}."));
    }
    ui.data_mut(|data| data.insert_temp(id, (revision, entry)));
    current
}
