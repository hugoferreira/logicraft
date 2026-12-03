use crate::widgets::QuantityProperty as _;
use super::{
    Align2, AnalogPart, Analysis, Arc, BG, BLUE, BORDER, Circuit, Color32, Command, Context, DIM,
    HashMap, Icon, Kind, MINT, MUTED, Node, ORANGE, Painter, Point, Pos2, Rect, Response, RichText,
    Selected, Sense, Stroke, TEXT, Ui, Workbench, csv_writer, egui, format_quantity, icon,
    inspector, label, model_inspector, paint, panel_rows, pos2, scope, section, text, vec2,
};
use crate::analog::{MAX_SWITCH_THROWS, Sample, TRACE_CHANNELS, TraceChannel, TraceTarget};
use crate::storage::model_library::Model;
use crate::widgets::{
    Form, Property, SIGNAL_ROW_HEIGHT, SIGNAL_SECTION_GAP, SignalMarker, SignalRow, SignalValue,
    hint, inspector_card, signal_list, warning,
};
use std::{
    fmt::Write as _,
    io::{self, Write},
    ops::RangeInclusive,
};
mod analog_signals;
pub(super) use analog_signals::SignalList;
pub(super) mod model_libraries;
pub(super) mod model_curves;
mod op_amp_inspector;
mod semiconductor_inspector;

const CHANNEL_COLORS: [Color32; TRACE_CHANNELS] =
    [MINT, BLUE, ORANGE, Color32::from_rgb(200, 151, 250)];
const THROW_NAMES: [&str; MAX_SWITCH_THROWS as usize] = [
    "Throw 1", "Throw 2", "Throw 3", "Throw 4", "Throw 5", "Throw 6", "Throw 7", "Throw 8",
    "Throw 9", "Throw 10",
];

/// A quantity row for a caption such as `Amplitude (V)`. The unit in the
/// parentheses moves into the control.
fn numeric_property(
    ui: &mut Ui,
    form: Form,
    caption: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
) -> bool {
    let (title, unit) = caption
        .strip_suffix(')')
        .and_then(|caption| caption.rsplit_once(" ("))
        .map(|(title, unit)| (title, unit.split_once(',').map_or(unit, |(unit, _)| unit)))
        .filter(|(_, unit)| unit.chars().count() <= 5)
        .unwrap_or((caption, ""));
    Property::new(form, title)
        .hover(caption)
        .quantity(ui, value, unit, range, speed)
        .changed()
}

pub(super) fn source_frequency(ui: &mut Ui, form: Form, source: &mut Node) {
    let mut value = source.analog.frequency();
    if numeric_property(ui, form, "Frequency (Hz)", &mut value, 0.01..=1e6, 1.0) {
        source.analog.set_frequency(value);
    }
}

fn boolean_property(ui: &mut Ui, caption: &str, enabled: &mut bool) -> bool {
    Property::inspector(caption).toggle(ui, enabled)
}

pub(super) const ELECTRON_SPEED: RangeInclusive<f32> = 0.25..=4.0;

pub(super) struct ElectronDisplay {
    pub(super) enabled: bool,
    pub(super) show_voltage: bool,
    pub(super) speed: f32,
    previous: Option<f64>,
    wire_phase: HashMap<(Point, Point), f32>,
    pin_phase: HashMap<(usize, usize), f32>,
}

impl Default for ElectronDisplay {
    fn default() -> Self {
        Self {
            enabled: false,
            show_voltage: false,
            speed: 1.0,
            previous: None,
            wire_phase: HashMap::new(),
            pin_phase: HashMap::new(),
        }
    }
}

impl ElectronDisplay {
    pub(super) fn reset(&mut self) {
        self.previous = None;
        self.wire_phase.clear();
        self.pin_phase.clear();
    }

    pub(super) fn advance(&mut self, sample: &Sample, now: f64, running: bool) -> bool {
        if !self.enabled {
            return false;
        }
        let previous = self.previous.replace(now).unwrap_or(now);
        let elapsed = if running {
            (now - previous).clamp(0.0, 0.05) as f32
        } else {
            0.0
        };
        let mut animated = false;
        for wire in &sample.wire_flow {
            if !crate::analog::wire_flow::moving(wire.current) {
                continue;
            }
            animated = true;
            let phase = self.wire_phase.entry((wire.start, wire.end)).or_insert(5.0);
            *phase = electron_phase(*phase, wire.current, elapsed, self.speed);
        }
        for (node, currents) in sample.pin_currents.iter().enumerate() {
            for (pin, &current) in currents.iter().enumerate() {
                if crate::analog::wire_flow::moving(current) {
                    let phase = self.pin_phase.entry((node, pin)).or_insert(5.0);
                    *phase = electron_phase(*phase, current, elapsed, self.speed);
                    animated = true;
                }
            }
        }
        running && animated
    }

    pub(super) fn wire_phase(&self, start: Point, end: Point) -> f32 {
        self.wire_phase.get(&(start, end)).copied().unwrap_or(5.0)
    }

    pub(super) fn pin_phase(&self, sample: &Sample, node: usize, pin: usize) -> Option<f32> {
        let current = *sample.pin_currents.get(node)?.get(pin)?;
        crate::analog::wire_flow::moving(current)
            .then(|| self.pin_phase.get(&(node, pin)).copied().unwrap_or(5.0))
    }
}

fn electron_phase(phase: f32, current: f64, elapsed: f32, speed: f32) -> f32 {
    // Electrons travel opposite the conventional current. Compress the visual
    // speed range so both small and large currents are legible.
    let rate = (5.0 + 27.0 * (current.abs() / 0.001).asinh().min(4.0)) as f32;
    (phase - (current.signum() as f32) * rate * elapsed * speed).rem_euclid(paint::ELECTRON_SPACING)
}

impl Workbench {
    pub(super) fn set_electron_display(&mut self, enabled: bool) {
        if self.electron_display.enabled != enabled {
            self.electron_display.enabled = enabled;
            self.electron_display.reset();
            self.update_analog_flow_sampling(false);
        }
    }

    pub(super) fn analog_signal_display(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Analog signal display").strong());
        let mut enabled = self.electron_display.enabled;
        ui.radio_value(&mut enabled, false, "Voltage colour");
        ui.radio_value(&mut enabled, true, "Moving electrons");
        self.set_electron_display(enabled);
        if self.electron_display.enabled {
            ui.checkbox(
                &mut self.electron_display.show_voltage,
                "Also show voltage colours",
            )
            .on_hover_text("Show voltage on wires even where no current flows");
            ui.add(
                egui::Slider::new(&mut self.electron_display.speed, ELECTRON_SPEED)
                    .logarithmic(true)
                    .suffix("×")
                    .text("Speed"),
            );
        }
    }

    pub(super) fn voltage_at(&self, point: Point) -> String {
        self.sample
            .analog
            .as_ref()
            .and_then(|sample| sample.voltage(point))
            .map_or_else(|| "Voltage unavailable".into(), |v| format_quantity(v, "V"))
    }

    pub(super) fn trace_analog(&mut self, target: TraceTarget, label: String) {
        self.set_analysis_mode(Some(Analysis::Timing));
        if self.analog_trace_slot(target).is_some() {
            return;
        }
        self.queue_analog_trace(TraceChannel { target, label });
    }

    pub(super) fn queue_analog_trace(&mut self, channel: TraceChannel) {
        self.analog_timing_view.channels_changed();
        self.command(Command::AddAnalogTrace(channel));
    }

    pub(super) fn analog_trace_slot(&self, target: TraceTarget) -> Option<usize> {
        let sample = self.sample.analog.as_ref()?;
        sample.trace_channels.iter().position(|channel| {
            channel.as_ref().is_some_and(|channel| {
                channel
                    .target
                    .same_signal(target, Some(sample.voltage_nodes().as_ref()))
            })
        })
    }

    /// One analog reading. `trace` adds the scope toggle to the action slot.
    fn measurement_row(
        &mut self,
        ui: &mut Ui,
        title: &str,
        value: Option<f64>,
        unit: &str,
        trace: Option<(TraceTarget, &str)>,
    ) -> Response {
        let marker = trace
            .and_then(|(target, _)| self.analog_trace_slot(target))
            .map_or(SignalMarker::None, |slot| {
                SignalMarker::Trace(CHANNEL_COLORS[slot])
            });
        let row = SignalRow {
            name: title,
            marker,
            value: SignalValue::Quantity(value, unit),
            sense: Sense::hover(),
        }
        .show(ui);
        if let Some((target, name)) = trace {
            self.plot_button(ui, row.action, row.response.id.with("scope"), target, name);
        }
        row.response
    }

    fn plot_button(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        id: egui::Id,
        target: TraceTarget,
        name: &str,
    ) {
        let channel = self.analog_trace_slot(target);
        let enabled = channel.is_some()
            || !self
                .sample
                .analog
                .as_ref()
                .is_some_and(|sample| sample.trace_channels.iter().all(Option::is_some));
        let response = ui.interact(
            rect,
            id,
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let tint = channel.map_or(
            if enabled {
                MUTED
            } else {
                DIM.gamma_multiply(0.65)
            },
            |index| CHANNEL_COLORS[index],
        );
        if response.hovered() && enabled || channel.is_some() {
            ui.painter()
                .rect_filled(rect, 4.0, tint.gamma_multiply(0.14));
        }
        icon(ui.painter(), rect.center(), 15.0, tint, Icon::Scope);
        let action = if channel.is_some() {
            "Remove from scope"
        } else {
            "Plot on scope"
        };
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                enabled,
                format!("{action}: {name}"),
            )
        });
        if response
            .on_hover_text(if enabled {
                action
            } else {
                "Scope is full. Remove a plotted signal to add another."
            })
            .clicked()
        {
            if let Some(index) = channel {
                self.remove_analog_trace(index);
            } else if enabled {
                self.trace_analog(target, name.into());
            }
        }
    }

    pub(super) fn analog_inspector(&mut self, ui: &mut Ui) {
        self.inspector_tabs(ui);
        if self.signals_tab {
            self.analog_signal_list(ui);
            return;
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some(error) = self.sample.analog.as_ref().and_then(|sample| sample.error) {
                    warning(ui, error);
                }
                match self.selected {
                    Some(Selected::Node(index)) => match self.circuit.nodes[index].kind {
                        Kind::Analog(part) => self.analog_node_inspector(ui, index, part),
                        _ => self.node_inspector(ui, index),
                    },
                    Some(Selected::Wire(index)) => self.wire_inspector(ui, index),
                    None if !self.region.is_empty() => self.region_inspector(ui),
                    None => inspector::empty_state(ui),
                }
            });
    }

    /// The Inspector of an analog part. Its sections follow the order of the
    /// digital Inspector: header, properties, model groups, live readings.
    fn analog_node_inspector(&mut self, ui: &mut Ui, index: usize, part: AnalogPart) {
        let original = self.circuit.nodes[index].clone();
        let mut draft = original.clone();
        let mut fields = self.take_property_draft(index);
        inspector::node_header(
            ui,
            original.kind,
            part.name(),
            inspector::family(&original),
            original.kind.description(),
            |_| {},
        );
        let model = model_curves::model(&draft);
        let mut apply = false;
        ui.push_id(index, |ui| {
            inspector::inspector_section(ui, inspector::PROPERTIES);
            inspector_card(ui, |ui| {
                apply |= fields.label_row(ui, &draft);
                Self::analog_caption(ui, &mut draft);
                if model.is_none() {
                    self.analog_node_properties(ui, index, &mut draft, part);
                }
                apply |= fields.apply_row(ui, &original);
            });
            if let Some(model) = model {
                self.configurable_model(ui, &mut draft, model);
            }
        });
        inspector::inspector_section(ui, inspector::LIVE_MEASUREMENTS);
        signal_list(ui, |ui| self.node_measurements(ui, index, &draft, part));
        if apply {
            fields.apply(&mut draft);
        }
        self.property = Some(fields);
        if draft != original {
            self.edit_node(index, draft);
        }
    }

    /// Where the caption of a part is drawn and whether it shows the value.
    fn analog_caption(ui: &mut Ui, draft: &mut Node) {
        Property::inspector("Caption")
            .hover("Where the name and value are drawn on the canvas")
            .choice(
                ui,
                &mut draft.caption,
                crate::circuit::CaptionSide::ALL.map(|side| (side, side.name())),
            );
        if draft.caption != crate::circuit::CaptionSide::Hidden && paint::captions_value(draft) {
            boolean_property(ui, "Value in caption", &mut draft.caption_value);
        }
    }

    fn configurable_model(&mut self, ui: &mut Ui, draft: &mut Node, original: Model) {
        let mut model = original;
        inspector::inspector_section(ui, "MODEL PROPERTIES");
        inspector_card(ui, |ui| {
            model = self.model_libraries.controls(ui, model);
            if let Model::Semiconductor(settings) = &mut model {
                semiconductor_inspector::base_fields(ui, settings);
            }
        });
        let requested = self
            .model_curve_request
            .as_ref()
            .filter(|request| request.ctx == *ui.ctx());
        let drawn = match model {
            Model::OpAmp(mut settings) => {
                op_amp_inspector::effects(ui, &mut settings);
                let preview = requested.and_then(|request| match &request.preview {
                    model_curves::Preview::OpAmp(preview) => Some((preview, request.reference)),
                    _ => None,
                });
                let drawn = op_amp_inspector::characteristics(ui, settings, preview);
                if Model::OpAmp(settings) != original {
                    draft.analog.set_op_amp(settings);
                }
                drawn
            }
            Model::Semiconductor(mut settings) => {
                semiconductor_inspector::effects(ui, &mut settings);
                let preview = requested.and_then(|request| match &request.preview {
                    model_curves::Preview::Semiconductor(preview) => Some((preview, request.reference)),
                    _ => None,
                });
                let drawn = semiconductor_inspector::characteristics(ui, settings, preview);
                if Model::Semiconductor(settings) != original
                    && let Err(message) = draft.set_semiconductor_settings(settings)
                {
                    warning(ui, message);
                }
                drawn
            }
        };
        if drawn && requested.is_some() {
            self.model_curve_request = None;
        }
    }

    fn analog_node_properties(
        &mut self,
        ui: &mut Ui,
        index: usize,
        draft: &mut Node,
        part: AnalogPart,
    ) {
        use crate::analog::wiring::{AWG_PRESETS, CABLES, Conductor, awg_resistance};
        if part == AnalogPart::PhysicalWire {
            ui.menu_button("Wire presets", |ui| {
                for (material, name) in Conductor::ALL {
                    ui.menu_button(name, |ui| {
                        for gauge in AWG_PRESETS {
                            if ui.button(format!("{gauge} AWG")).clicked() {
                                draft
                                    .analog
                                    .set_extra(part, 0, awg_resistance(gauge, material));
                                ui.close();
                            }
                        }
                    });
                }
            });
        } else if matches!(part, AnalogPart::Cable | AnalogPart::DistributedCable) {
            ui.menu_button("Cable presets", |ui| {
                for preset in &CABLES {
                    if ui.button(preset.name).clicked() {
                        preset.apply(part, &mut draft.analog);
                        ui.close();
                    }
                }
            });
        }
        if let Some((title, _, range)) = part.parameter() {
            let mut value = draft.analog.value();
            let speed = (value.abs() * 0.01).max(0.001);
            if numeric_property(ui, Form::Inspector, title, &mut value, range, speed) {
                draft.analog.set_value(part, value);
            }
        }
        if part.periodic() {
            source_frequency(ui, Form::Inspector, draft);
        }
        if part.has_series_resistance() {
            let mut value = draft.analog.series_resistance();
            if numeric_property(
                ui,
                Form::Inspector,
                "Series resistance (Ω)",
                &mut value,
                0.0..=1e9,
                0.1,
            ) {
                draft.analog.set_series_resistance(value);
            }
        }
        for (index, field) in part.extras().iter().copied().enumerate() {
            let mut value = draft.analog.extra(index);
            let changed = if part == AnalogPart::CrtDisplay && index != 2 {
                let mut count = value.round() as u16;
                let changed = Property::inspector(field.label)
                    .count(ui, &mut count, field.min as u16..=field.max as u16, "")
                    .changed();
                value = f64::from(count);
                changed
            } else if let Some(choices) = field.choices() {
                let mut selected = (value.max(0.0).round() as usize).min(choices.len() - 1);
                let changed = Property::inspector(field.label).choice(
                    ui,
                    &mut selected,
                    choices.iter().copied().enumerate(),
                );
                value = selected as f64;
                changed
            } else if field.is_boolean() {
                let mut enabled = value != 0.0;
                let changed = boolean_property(ui, field.label, &mut enabled);
                value = f64::from(enabled);
                changed
            } else {
                let minimum_speed = if field.min > 0.0 && field.min < 1e-7 {
                    field.default * 0.001
                } else {
                    0.00001
                };
                let speed = (value.abs() * 0.01).max(minimum_speed);
                numeric_property(
                    ui,
                    Form::Inspector,
                    field.label,
                    &mut value,
                    field.min..=field.max,
                    speed,
                )
            };
            if changed {
                draft.analog.set_extra(part, index, value);
            }
        }

        if part == AnalogPart::CrtDisplay {
            let pixel_ns = 1000.0 / draft.analog.extra(2);
            if self
                .circuit
                .analog
                .is_some_and(|settings| f64::from(settings.step_ns) > pixel_ns)
            {
                warning(
                    ui,
                    "Use a solver time step at or below the CRT pixel period.",
                );
            }
        } else if part == AnalogPart::PhysicalWire {
            Property::inspector("Total DC resistance").value(
                ui,
                &format_quantity(draft.analog.value() * draft.analog.extra(0), "Ω"),
                TEXT,
            );
        } else if part == AnalogPart::DistributedCable {
            let delay_ns = draft.analog.value() * draft.analog.extra(1);
            Property::inspector("One-way delay").value(
                ui,
                &format_quantity(delay_ns * 1e-9, "s"),
                TEXT,
            );
            if self
                .circuit
                .analog
                .is_some_and(|settings| delay_ns < f64::from(settings.step_ns))
            {
                warning(
                    ui,
                    "Set the analog time step at or below the one-way delay.",
                );
            }
        }

        if part == AnalogPart::Spdt {
            let mut throws = draft.analog.throw_count();
            Property::inspector("Throws")
                .hover("Number of contacts that the common pin can select")
                .count(ui, &mut throws, 2..=MAX_SWITCH_THROWS, "");
            if throws != draft.analog.throw_count() {
                draft.analog.set_throw_count(throws);
                if draft.initial >= u64::from(throws) {
                    draft.initial = 0;
                }
            }
        }
        if part.is_gate() && part != AnalogPart::NotGate {
            let mut inputs = draft.analog.gate_inputs();
            Property::inspector("Inputs").count(
                ui,
                &mut inputs,
                2..=crate::analog::MAX_GATE_INPUTS,
                "",
            );
            draft.analog.set_gate_inputs(inputs);
        }
        for (index, field) in part.structure().iter().enumerate() {
            use crate::analog::Choice;
            let mut value = draft.analog.structure(part, index);
            match field.choice {
                Choice::Flag => {
                    let mut on = value != 0;
                    boolean_property(ui, field.label, &mut on);
                    value = u8::from(on);
                }
                Choice::Count { min, max, .. } => {
                    Property::inspector(field.label).count(ui, &mut value, min..=max, "");
                }
                Choice::Named(names, _) => {
                    Property::inspector(field.label).choice(
                        ui,
                        &mut value,
                        names
                            .iter()
                            .enumerate()
                            .map(|(choice, name)| (choice as u8, *name)),
                    );
                }
            }
            draft.analog.set_structure(part, index, value);
        }
        if part.is_flip_flop() {
            let mut shown = draft.analog.control_pins(part);
            let mut reset = shown >= 1;
            let mut set = shown >= 2;
            boolean_property(ui, "Reset pin", &mut reset);
            if part.max_control_pins() > 1 {
                boolean_property(ui, "Set pin", &mut set);
                // The set pin comes after the reset pin.
                if set && shown < 2 {
                    reset = true;
                } else if !reset {
                    set = false;
                }
            }
            shown = u8::from(reset) + u8::from(reset && set);
            draft.analog.set_control_pins(part, shown);
        }
        if part == AnalogPart::LogicInput {
            // Leaving three-level mode can strand the middle or high position.
            draft.initial = draft.initial.min(draft.analog.max_switch_position(part));
        }
        let positions: &[&str] = match part {
            AnalogPart::Spdt if draft.analog.throw_count() == 2 => {
                &["Throw 1", "Throw 2", "Disconnected"]
            }
            AnalogPart::Spdt => &THROW_NAMES[..usize::from(draft.analog.throw_count())],
            AnalogPart::Dpdt => &["Throw 1", "Throw 2"],
            AnalogPart::CrossSwitch => &["Straight", "Crossed"],
            AnalogPart::LogicInput if draft.analog.extra(1) != 0.0 => &["Low", "Middle", "High"],
            AnalogPart::LogicInput => &["Low", "High"],
            AnalogPart::MakeBeforeBreak => &["Throw 1", "Both → 2", "Throw 2", "Both → 1"],
            _ => &[],
        };
        let name = |position| {
            positions
                .get(position as usize)
                .copied()
                .unwrap_or("Unavailable")
        };
        if part == AnalogPart::Switch {
            let mut closed = draft.initial != 0;
            if boolean_property(ui, "Start closed", &mut closed) {
                draft.initial = u64::from(closed);
            }
        } else if !positions.is_empty() {
            Property::inspector("Start position")
                .placeholder("Unavailable")
                .choice(
                    ui,
                    &mut draft.initial,
                    positions
                        .iter()
                        .enumerate()
                        .map(|(index, &label)| (index as u64, label)),
                );
        }
        if draft.analog.toggle_positions(part) > 0 {
            let position = self
                .sample
                .analog
                .as_ref()
                .and_then(|sample| sample.switches.get(index))
                .copied()
                .flatten()
                .unwrap_or(draft.initial);
            let (caption, button, tooltip) = if positions.is_empty() {
                let action = if position == 0 { "Close" } else { "Open" };
                ("Live switch", action, "Toggle the live switch")
            } else {
                (
                    "Live position",
                    name(position),
                    "Click to advance to the next switch position",
                )
            };
            if Property::inspector(caption)
                .hover(tooltip)
                .button(ui, button)
                .clicked()
            {
                self.command(Command::ToggleAnalogSwitch(index));
            }
        } else if part == AnalogPart::PushSwitch {
            hint(ui, "Press and hold on the canvas.");
        }
    }

    fn node_measurements(&mut self, ui: &mut Ui, index: usize, node: &Node, part: AnalogPart) {
        for (pin, point) in node.positioned_pins() {
            let name = format!("{} {}", node.display_label(), pin.name);
            self.voltage_row(ui, pin.name, point, &name);
        }

        let sample = self.sample.analog.clone();
        let measure = |target| {
            sample
                .as_ref()
                .and_then(|sample| sample.measurement(target))
        };
        if let Some(direction) = part.current_direction() {
            let target = TraceTarget::Current(index);
            self.measurement_row(
                ui,
                "Current",
                measure(target),
                "A",
                Some((target, node.display_label())),
            )
            .on_hover_text(format!("Current {direction}"));
        }
        if part == AnalogPart::DifferentialProbe {
            let pins = node.pins();
            let target = TraceTarget::VoltageBetween(
                node.transform(pins[0].offset),
                node.transform(pins[1].offset),
            );
            self.measurement_row(
                ui,
                "A − B",
                measure(target),
                "V",
                Some((target, node.display_label())),
            );
        }
        let extra = match part {
            AnalogPart::Ohmmeter => Some(("Resistance", "Ω")),
            AnalogPart::Lamp => Some(("Power", "W")),
            AnalogPart::Battery => Some(("Terminal voltage", "V")),
            _ => None,
        };
        if let Some((title, unit)) = extra {
            let value = sample
                .as_ref()
                .and_then(|sample| sample.part_reading(index, node))
                .map(|(_, value)| value);
            self.measurement_row(ui, title, value, unit, None);
        }
    }

    pub(super) fn voltage_row(&mut self, ui: &mut Ui, terminal: &str, point: Point, name: &str) {
        let value = self
            .sample
            .analog
            .as_ref()
            .and_then(|sample| sample.voltage(point));
        let row = self.measurement_row(
            ui,
            terminal,
            value,
            "V",
            Some((TraceTarget::Voltage(point), name)),
        );
        if row.hovered() || ui.rect_contains_pointer(row.rect) {
            self.inspector_pin = Some(point);
        }
        row.on_hover_text(name);
    }

    pub(super) fn remove_analog_trace(&mut self, slot: usize) {
        self.analog_timing_view.channels_changed();
        self.analog_timing_view.set_signal_visibility(slot, true);
        self.command(Command::RemoveAnalogTrace(slot));
    }

    /// Writes the analog scope capture that Export CSV saves.
    pub(super) fn write_analog_scope_csv(&self, output: &mut dyn Write) -> io::Result<()> {
        let sample = self
            .sample
            .analog
            .as_ref()
            .ok_or_else(|| io::Error::other("The analog capture is empty."))?;
        let capture = self.analog_timing_view.frame(sample);
        let range = self.analog_timing_view.export_range(capture.trace.len());
        scope_csv(output, capture, range)
    }

    pub(super) fn save_analog_scope_csv(&mut self) {
        if self.sample.analog.is_some() {
            self.save_analysis_file(
                "analog scope",
                "CSV spreadsheet",
                "csv",
                |editor, output| {
                    let capture = editor
                        .analog_timing_view
                        .frame(editor.sample.analog.as_ref().unwrap());
                    let range = editor.analog_timing_view.export_range(capture.trace.len());
                    scope_csv(output, capture, range)
                },
            );
        }
    }

    pub(super) fn analog_scope(&mut self, ui: &mut Ui) {
        let Some(live) = self
            .sample
            .analog
            .as_ref()
            .filter(|live| live.trace_channels.iter().any(Option::is_some))
        else {
            if ui.button("Browse signals…").clicked() {
                self.show_analog_signals();
            }
            return;
        };
        let sample = Arc::clone(self.analog_timing_view.frame(live));
        if self.analog_timing_view.waiting_for_trigger() {
            ui.label("Waiting for a trigger and a complete sweep…");
            return;
        }
        let range = self.analog_timing_view.visible_range(sample.trace.len());
        let channels = sample
            .trace_channels
            .iter()
            .enumerate()
            .filter(|(slot, _)| self.analog_timing_view.is_visible(*slot))
            .filter_map(|(slot, channel)| Some((slot, channel.as_ref()?)))
            .collect::<Vec<_>>();
        let markers = self.analog_timing_view.markers();
        ui.horizontal_wrapped(|ui| {
            if markers.iter().any(Option::is_some) {
                let time = |index: usize| format_quantity(sample.trace[index].time, "s");
                for (name, marker) in ["A", "B"].into_iter().zip(markers) {
                    if let Some(index) = marker {
                        ui.label(format!("{name}  {}", time(index)));
                    }
                }
                if let [Some(a), Some(b)] = markers {
                    ui.label(format!(
                        "Δ {}",
                        format_quantity((sample.trace[a].time - sample.trace[b].time).abs(), "s")
                    ));
                }
                if ui
                    .small_button("Clear")
                    .on_hover_text("Clear both cursors")
                    .clicked()
                {
                    self.analog_timing_view.clear_markers();
                }
                ui.separator();
            }
            for &(slot, channel) in &channels {
                let reading = |value: Option<f64>| {
                    value.map_or_else(
                        || "Unavailable".into(),
                        |v| format_quantity(v, channel.target.unit()),
                    )
                };
                let value = if markers.iter().any(Option::is_some) {
                    ["A", "B"]
                        .into_iter()
                        .zip(markers)
                        .filter_map(|(name, marker)| {
                            Some(format!(
                                "{name} {}",
                                reading(sample.trace[marker?].values[slot])
                            ))
                        })
                        .collect::<Vec<_>>()
                        .join("  ")
                } else {
                    reading(
                        range
                            .clone()
                            .last()
                            .and_then(|index| sample.trace[index].values[slot]),
                    )
                };
                let name: String = channel.label.chars().take(20).collect();
                if ui
                    .small_button(
                        RichText::new(format!("{name}  {value}  ×"))
                            .color(CHANNEL_COLORS[slot])
                            .size(11.5),
                    )
                    .on_hover_text(format!("Remove {} from the scope", channel.label))
                    .clicked()
                {
                    self.remove_analog_trace(slot);
                }
            }
        });
        if let Some(error) = sample.error {
            ui.label(error);
        }
        if channels.is_empty() {
            ui.label(scope::NO_VISIBLE_SIGNALS);
            return;
        }
        if range.is_empty() {
            ui.label("Run or step the simulation to collect samples.");
            return;
        }

        let (outer, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let plot = Rect::from_min_max(outer.min + vec2(68., 7.), outer.max - vec2(6., 23.));
        if plot.width() <= 0.0 || plot.height() < 40.0 {
            return;
        }
        let start = sample.trace[range.start].time;
        let end = sample.trace[range.end - 1].time;
        let x = |time| {
            if end > start {
                egui::lerp(plot.x_range(), ((time - start) / (end - start)) as f32)
            } else {
                plot.center().x
            }
        };
        let nearest = |pointer: Pos2| {
            let time = egui::lerp(
                start..=end,
                f64::from((pointer.x - plot.left()) / plot.width()),
            );
            let index = sample.trace.partition_point(|row| row.time < time);
            let before = index.saturating_sub(1).clamp(range.start, range.end - 1);
            let after = index.clamp(range.start, range.end - 1);
            if time - sample.trace[before].time < sample.trace[after].time - time {
                before
            } else {
                after
            }
        };
        let ruler = Rect::from_min_max(
            pos2(plot.left(), plot.bottom() + 3.0),
            pos2(plot.right(), outer.bottom()),
        );
        let response = self.analog_timing_view.cursor_area(
            ui,
            &sample,
            plot,
            ui.id().with("analog waveforms"),
            nearest,
        );
        self.analog_timing_view
            .cursor_area(ui, &sample, ruler, ui.id().with("scope ruler"), nearest)
            .on_hover_text(scope::CURSOR_HELP);

        let painter = ui.painter();
        let voltages = scope_slots(&channels, "V");
        let currents = scope_slots(&channels, "A");
        let trigger_time = self
            .analog_timing_view
            .trigger_index()
            .map(|index| sample.trace[index].time);
        let now = ui.input(|input| input.time);
        let scope = AnalogSweep {
            sample: &sample,
            range: range.clone(),
            anchor: sample.trace[self.analog_timing_view.persistence_anchor(&range)].time,
        };
        let past = self
            .analog_timing_view
            .past_sweeps(now)
            .map(|(sweep, opacity)| {
                (
                    AnalogSweep {
                        sample: &sweep.frame,
                        range: sweep.range.clone(),
                        anchor: sweep.frame.trace[sweep.edge].time,
                    },
                    opacity,
                )
            });
        if !voltages.is_empty() && !currents.is_empty() {
            let middle = plot.center().y;
            let voltage_plot = Rect::from_min_max(plot.min, pos2(plot.right(), middle - 5.0));
            let current_plot = Rect::from_min_max(pos2(plot.left(), middle + 5.0), plot.max);
            draw_scope_band(
                painter,
                voltage_plot,
                &scope,
                &voltages,
                "V",
                x,
                past.clone(),
            );
            draw_scope_band(painter, current_plot, &scope, &currents, "A", x, past);
        } else if currents.is_empty() {
            draw_scope_band(painter, plot, &scope, &voltages, "V", x, past);
        } else {
            draw_scope_band(painter, plot, &scope, &currents, "A", x, past);
        }
        if let Some(time) = trigger_time {
            scope::paint_trigger(painter, plot, x(time));
        }

        for tick in 0..=4 {
            if start == end && tick != 2 {
                continue;
            }
            let position = tick as f32 / 4.0;
            let time = egui::lerp(start..=end, f64::from(position));
            let align = if tick == 0 {
                Align2::LEFT_CENTER
            } else if tick == 4 {
                Align2::RIGHT_CENTER
            } else {
                Align2::CENTER_CENTER
            };
            label(
                painter,
                pos2(egui::lerp(plot.x_range(), position), ruler.center().y),
                align,
                &format_quantity(time - trigger_time.unwrap_or(0.0), "s"),
                10.5,
                MUTED,
            );
        }
        if let Some(time) = trigger_time {
            scope::paint_trigger_badge(painter, ruler, x(time));
        }
        for (area, badges) in [(plot, false), (ruler, true)] {
            scope::paint_cursors(
                painter,
                area,
                &range,
                self.analog_timing_view.markers(),
                |index| x(sample.trace[index].time),
                badges,
            );
        }
        if let Some(pointer) = response.hover_pos() {
            let row = &sample.trace[nearest(pointer)];
            painter.vline(x(row.time), plot.y_range(), Stroke::new(1.0, MUTED));
            response.on_hover_ui_at_pointer(|ui| {
                ui.strong(format_quantity(row.time, "s"));
                for &(slot, channel) in &channels {
                    if let Some(value) = row.values[slot] {
                        ui.colored_label(
                            CHANNEL_COLORS[slot],
                            format!(
                                "{}  {}",
                                channel.label,
                                format_quantity(value, channel.target.unit())
                            ),
                        );
                    }
                }
                ui.label(scope::CURSOR_HELP);
            });
        }
    }
}

fn scope_slots(channels: &[(usize, &TraceChannel)], unit: &str) -> Vec<usize> {
    channels
        .iter()
        .filter_map(|&(slot, channel)| (channel.target.unit() == unit).then_some(slot))
        .collect()
}

#[derive(Clone)]
struct AnalogSweep<'a> {
    sample: &'a Sample,
    range: std::ops::Range<usize>,
    anchor: f64,
}

fn draw_scope_band<'a>(
    painter: &Painter,
    plot: Rect,
    scope: &AnalogSweep<'_>,
    slots: &[usize],
    unit: &str,
    x: impl Fn(f64) -> f32,
    past: impl Iterator<Item = (AnalogSweep<'a>, f32)> + Clone,
) {
    let (mut low, mut high) = (0.0_f64, 0.0_f64);
    let current = scope.sample.trace.range(scope.range.clone());
    let history = past
        .clone()
        .flat_map(|(sweep, _)| sweep.sample.trace.range(sweep.range));
    for row in current.chain(history) {
        for &slot in slots {
            if let Some(value) = row.values[slot] {
                low = low.min(value);
                high = high.max(value);
            }
        }
    }
    let margin = ((high - low) * 0.08).max(1e-9);
    low -= margin;
    high += margin;
    let y = |value| {
        egui::lerp(
            plot.bottom()..=plot.top(),
            ((value - low) / (high - low)) as f32,
        )
    };
    painter.rect_filled(plot, 4.0, BG);
    for tick in 0..=4 {
        let column = egui::lerp(plot.x_range(), tick as f32 / 4.0);
        painter.vline(column, plot.y_range(), Stroke::new(1.0, BORDER));
    }
    for tick in 0..=2 {
        let value = egui::lerp(low..=high, f64::from(tick) / 2.0);
        let row = y(value);
        painter.hline(plot.x_range(), row, Stroke::new(1.0, BORDER));
        label(
            painter,
            pos2(plot.left() - 6., row),
            Align2::RIGHT_CENTER,
            &format_quantity(value, unit),
            10.5,
            MUTED,
        );
    }
    if low < 0.0 && high > 0.0 {
        painter.hline(plot.x_range(), y(0.0), Stroke::new(1.0, DIM));
    }
    let painter = painter.with_clip_rect(plot);
    let paint_rows = |sweep: &AnalogSweep<'_>, opacity: f32, width: f32| {
        let offset = scope.anchor - sweep.anchor;
        for &slot in slots {
            let stroke = Stroke::new(width, CHANNEL_COLORS[slot].gamma_multiply(opacity));
            let mut line = Vec::new();
            for row in sweep.sample.trace.range(sweep.range.clone()) {
                if let Some(value) = row.values[slot] {
                    line.push(pos2(x(row.time + offset), y(value)));
                } else if !line.is_empty() {
                    paint_scope_line(&painter, std::mem::take(&mut line), stroke);
                }
            }
            paint_scope_line(&painter, line, stroke);
        }
    };
    for (sweep, opacity) in past {
        paint_rows(&sweep, opacity, 2.4);
    }
    paint_rows(scope, 1.0, 1.6);
}

fn paint_scope_line(painter: &Painter, line: Vec<Pos2>, stroke: Stroke) {
    match line.as_slice() {
        [] => {}
        [point] => {
            painter.circle_filled(*point, 2.0, stroke.color);
        }
        _ => {
            painter.add(egui::Shape::line(line, stroke));
        }
    }
}

fn scope_csv(
    output: &mut dyn Write,
    sample: &Sample,
    range: std::ops::Range<usize>,
) -> io::Result<()> {
    let channels = sample
        .trace_channels
        .iter()
        .enumerate()
        .filter_map(|(slot, channel)| channel.as_ref().map(|channel| (slot, channel)))
        .collect::<Vec<_>>();
    let mut csv = csv_writer(output);
    csv.write_record(
        std::iter::once("Time (s)".to_owned()).chain(channels.iter().map(|(_, channel)| {
            let unit = channel.target.unit();
            let name = if unit == "V" { "Voltage" } else { "Current" };
            format!("{name} {} ({unit})", channel.label)
        })),
    )?;
    let mut field = String::new();
    for row in sample.trace.range(range) {
        field.clear();
        write!(field, "{}", row.time).unwrap();
        csv.write_field(&field)?;
        for &(slot, _) in &channels {
            field.clear();
            if let Some(value) = row.values[slot] {
                write!(field, "{value}").unwrap();
            }
            csv.write_field(&field)?;
        }
        csv.write_record(None::<&str>)?;
    }
    csv.flush()
}

pub(super) fn voltage_color(voltage: f64) -> Color32 {
    let accent = if voltage >= 0.0 { MINT } else { ORANGE };
    DIM.lerp_to_gamma(accent, (voltage.abs() / 5.0).clamp(0.0, 1.0) as f32)
}

pub(super) fn rc_example() -> (Circuit, Point, Point) {
    use crate::circuit::Wire;
    let mut circuit = Circuit::analog_circuit();
    let add = |part, x, y, rotation, label| {
        let mut node = Node::new(Kind::Analog(part), Point(x, y), label);
        node.rotation = rotation;
        node
    };
    let probe = Point(260, 20);
    circuit.nodes = vec![
        add(AnalogPart::AcVoltage, 0, 20, 3, "V1"),
        add(AnalogPart::Resistor, 80, 20, 0, "R1"),
        add(AnalogPart::Capacitor, 200, 20, 3, "C1"),
        add(AnalogPart::Ground, 200, 140, 0, ""),
        add(AnalogPart::Probe, probe.0, probe.1, 0, "Vout"),
    ];
    circuit.wires = vec![
        Wire(Point(0, 20), Point(80, 20)),
        Wire(Point(160, 20), Point(200, 20)),
        Wire(Point(200, 20), probe),
        Wire(Point(0, 100), Point(200, 100)),
        Wire(Point(200, 100), Point(200, 140)),
    ];
    (circuit, Point(0, 20), probe)
}

#[cfg(test)]
mod tests;
