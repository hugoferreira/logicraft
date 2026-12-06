//! Interactive specimens of the primitives used by the editor.
use super::{library::Library, simulation_settings::execution_kernel_selector};
use crate::render::paint::{BG, BLUE, BORDER, Icon, MINT, MUTED, PALETTE, TEXT, TOP, signal_color};
use crate::widgets::QuantityProperty as _;
use crate::widgets::buttons::{
    BarButtonStyle, primary_button, run_button, styled_bar_button, toolbar_button,
};
use crate::widgets::menus;
use crate::widgets::tables::truth_table;
use crate::widgets::tabs::{TAB_HEIGHT, ViewTab, ViewTabAction, ViewTabState, sidebar_tab};
use crate::widgets::{
    Form, Property, SignalMarker, SignalRow, SignalValue, configure, divider, hint, icon_button,
    inspector_card, menu_field, multiline, panel_frame, reading_row, reading_title, section,
    settings_group, signal_list, text, warning,
};
use crate::{
    analog::{format_quantity, quantity_parts},
    circuit::Signal,
    examples::Example,
    runtime::DEFAULT_DIGITAL_KERNEL,
    sim::{Kernel, TruthTable},
};
use eframe::egui::{self, Align, Color32, Context, Layout, RichText, Sense, Ui, vec2};
use logicraft_ui::waveform::{PlotWindow, Viewport, paint_cursors, paint_samples};

const NUMBER_FORMATS: [&str; 3] = ["Decimal", "Hexadecimal", "Binary"];
const ACTIONS_MENU_WIDTH: f32 = 172.0;
const ACTIONS_MENU: menus::Menu = menus::Menu::with_width(ACTIONS_MENU_WIDTH);

/// The standalone reference for shared Logicraft UI primitives.
pub struct DesignReference {
    name: String,
    bits: u8,
    voltage: f64,
    applied_voltage: Option<f64>,
    enabled: bool,
    format: usize,
    library_filter: Library,
    kernel: Kernel,
    mode: usize,
    selected: bool,
    running: bool,
    checked: bool,
    level: u32,
    words: String,
    views: Vec<(ViewTab, bool)>,
    active_view: usize,
    next_view_id: usize,
    signals_tab: bool,
    selected_icon: Option<usize>,
    truth_table: TruthTable,
    waveform: Viewport,
    waveform_samples: Vec<(f64, f64)>,
}

impl DesignReference {
    pub fn new(ctx: &Context) -> Self {
        configure(ctx);
        Self::default()
    }

    fn show(&mut self, ui: &mut Ui) {
        egui::Panel::top("design reference title")
            .exact_size(70.0)
            .resizable(false)
            .frame(panel_frame(TOP, 20, 11))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Logicraft Design Reference")
                                .size(23.0)
                                .strong(),
                        );
                        text(ui, "Shared UI primitives", 12.5, MUTED);
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Reset samples").clicked() {
                            *self = Self::default();
                        }
                    });
                });
            });
        egui::CentralPanel::default()
            .frame(panel_frame(BG, 20, 15))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let widget_spacing = ui.spacing().item_spacing.x;
                        ui.spacing_mut().item_spacing.x = 16.0;
                        ui.columns(2, |columns| {
                            for column in columns.iter_mut() {
                                column.spacing_mut().item_spacing.x = widget_spacing;
                            }
                            self.actions(&mut columns[0]);
                            self.properties(&mut columns[0]);
                            tables(&mut columns[0], &self.truth_table);
                            self.standard_controls(&mut columns[0]);
                            signals(&mut columns[1]);
                            self.waveform(&mut columns[1]);
                            self.tabs(&mut columns[1]);
                            self.selectors(&mut columns[1]);
                            palette(&mut columns[1]);
                            self.icons(&mut columns[1]);
                        });
                    });
            });
    }

    fn actions(&mut self, ui: &mut Ui) {
        section(ui, "BUTTONS AND TEXT");
        inspector_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if toolbar_button(
                    ui,
                    Icon::Arrow,
                    "Select",
                    80.0,
                    self.selected,
                    true,
                    "Select",
                )
                .clicked()
                {
                    self.selected = true;
                }
                let pan = toolbar_button(
                    ui,
                    Icon::Hand,
                    "Pan",
                    68.0,
                    !self.selected,
                    true,
                    "Pan. Right-click for the actions menu.",
                );
                if pan.clicked() {
                    self.selected = false;
                }
                ACTIONS_MENU.context(&pan, |ui| self.menu_actions(ui));
                divider(ui);
                let _ = toolbar_button(
                    ui,
                    Icon::Undo,
                    "Undo",
                    76.0,
                    false,
                    false,
                    "Undo is unavailable",
                );
                if styled_bar_button(
                    ui,
                    Icon::Save,
                    "Apply",
                    vec2(65.0, ui.spacing().interact_size.y),
                    BarButtonStyle::Warning,
                    self.applied_voltage != Some(self.voltage),
                    "Apply pending changes",
                )
                .clicked()
                {
                    self.applied_voltage = Some(self.voltage);
                }
            });
            ui.horizontal(|ui| {
                let more = toolbar_button(
                    ui,
                    Icon::More,
                    "Menu",
                    72.0,
                    false,
                    true,
                    "Open the actions menu",
                );
                ACTIONS_MENU.anchored(&more, |ui| self.menu_actions(ui));
                if run_button(ui, self.running).clicked() {
                    self.running = !self.running;
                }
                if primary_button(ui, self.enabled, "Apply").clicked() {
                    self.applied_voltage = Some(self.voltage);
                }
                let _ = primary_button(ui, false, "Apply");
            });
            ui.label(RichText::new("Section heading").size(17.0).strong());
            let body = self.applied_voltage.map_or_else(
                || "Body text".into(),
                |value| format!("Applied {}", format_quantity(value, "V")),
            );
            text(ui, body, 14.0, TEXT);
            ui.monospace("0x5A");
            hint(ui, "A hint for the current field.");
            warning(ui, "Enter a value within the supported range.");
        });
    }

    fn properties(&mut self, ui: &mut Ui) {
        ui.add_space(10.0);
        section(ui, "PROPERTY CONTROLS");
        inspector_card(ui, |ui| {
            self.form(ui);
        });
        settings_group(ui, "Settings alignment", |ui| {
            Property::settings("Label").text(ui, &mut self.name, "Enter a label");
            self.voltage_field(ui, Form::Settings);
        });
    }

    fn form(&mut self, ui: &mut Ui) {
        let row = |title| Property::new(Form::Inspector, title);
        row("Label").text(ui, &mut self.name, "Enter a label");
        row("Enabled").toggle(ui, &mut self.enabled);
        row("Width")
            .enabled(self.enabled)
            .disabled_hover("Enable the field to edit its width")
            .count(ui, &mut self.bits, 1..=64, " bits");
        self.voltage_field(ui, Form::Inspector);
        row("Format").choice(
            ui,
            &mut self.format,
            [(0, "Decimal"), (1, "Hexadecimal"), (2, "Binary")],
        );
        row("Mode").segments(
            ui,
            &mut self.mode,
            &[(0, "Auto", "Automatic"), (1, "Manual", "Manual")],
        );
        row("Output").value(ui, &format_quantity(self.voltage, "V"), MINT);
        if row("Action")
            .enabled(self.enabled)
            .button(ui, "Apply")
            .clicked()
        {
            self.applied_voltage = Some(self.voltage);
        }
    }

    fn voltage_field(&mut self, ui: &mut Ui, form: Form) {
        Property::new(form, "Voltage")
            .enabled(self.enabled)
            .disabled_hover("Turn on Enabled to edit voltage")
            .quantity(ui, &mut self.voltage, "V", -15.0..=15.0, 0.05);
    }

    fn menu_actions(&mut self, ui: &mut Ui) {
        if menus::icon_action(
            ui,
            Icon::Undo,
            "Reset samples",
            ACTIONS_MENU_WIDTH,
            "Restore all sample controls",
        ) {
            *self = Self::default();
        }
        if let Some(Some(format)) = menus::icon_submenu(
            ui,
            Icon::Sliders,
            "Number format",
            ACTIONS_MENU_WIDTH,
            "Choose how the sample numbers are displayed",
            |ui| {
                for (index, label) in NUMBER_FORMATS.into_iter().enumerate() {
                    let row = ui.selectable_label(self.format == index, label);
                    if menus::close_on_click(ui, row) {
                        return Some(index);
                    }
                }
                None
            },
        ) {
            self.format = format;
            ui.close();
        }
        ui.separator();
        if menus::action(ui, "Copy applied voltage", self.applied_voltage.is_some())
            && let Some(voltage) = self.applied_voltage
        {
            ui.ctx().copy_text(format_quantity(voltage, "V"));
        }
    }

    fn standard_controls(&mut self, ui: &mut Ui) {
        ui.add_space(10.0);
        section(ui, "STANDARD CONTROLS");
        inspector_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.checked, "Show labels");
                ui.radio_value(&mut self.mode, 0, "Automatic");
                ui.radio_value(&mut self.mode, 1, "Manual");
            });
            ui.add(egui::Slider::new(&mut self.level, 0..=100).text("Level"));
            let format_label = ui.label("Number format");
            menu_field(ui, "standalone format", NUMBER_FORMATS[self.format], |ui| {
                for (index, label) in NUMBER_FORMATS.into_iter().enumerate() {
                    ui.selectable_value(&mut self.format, index, label);
                }
            })
            .labelled_by(format_label.id);
            let words_label = ui.label("Hex words");
            multiline(
                ui,
                egui::TextEdit::multiline(&mut self.words)
                    .code_editor()
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(words_label.id);
        });
    }

    fn selectors(&mut self, ui: &mut Ui) {
        ui.add_space(10.0);
        section(ui, "COMPONENT FILTER");
        inspector_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let width = ui.available_width().min(210.0);
            ui.allocate_ui(vec2(width, 0.0), |ui| self.library_filter.selector(ui));
        });
        ui.add_space(10.0);
        let width = ui.available_width().min(310.0);
        ui.allocate_ui(vec2(width, 0.0), |ui| {
            execution_kernel_selector(ui, &mut self.kernel)
        });
    }

    fn waveform(&mut self, ui: &mut Ui) {
        section(ui, "RECORDED RC RESPONSE");
        inspector_card(ui, |ui| {
            let samples = &self.waveform_samples;
            let window = PlotWindow::trailing(samples.len());
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 100.0), Sense::hover());
            let plot = rect.shrink(6.0);
            let id = ui.scope_id().with("reference waveform");
            let range = self.waveform.range(window);
            let first = samples[range.start].0;
            let last = samples[range.end - 1].0;
            let index_at = |pointer: egui::Pos2| {
                let fraction = ((pointer.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
                let time = egui::lerp(first..=last, f64::from(fraction));
                samples
                    .partition_point(|row| row.0 < time)
                    .clamp(range.start, range.end - 1)
            };
            self.waveform.interact(ui, window, plot, id, index_at);
            let range = self.waveform.range(window);
            let first = samples[range.start].0;
            let duration = (samples[range.end - 1].0 - first).max(f64::EPSILON);
            let x = |index: usize| {
                plot.left() + plot.width() * ((samples[index].0 - first) / duration) as f32
            };
            let painter = ui.painter().with_clip_rect(plot);
            painter.rect_filled(plot, 3.0, crate::render::paint::SURFACE);
            let points = range.clone().map(|index| {
                let voltage = (samples[index].1 / 6.0) as f32;
                Some(egui::pos2(
                    x(index),
                    plot.bottom() - voltage * plot.height(),
                ))
            });
            paint_samples(&painter, points, egui::Stroke::new(1.6, MINT));
            paint_cursors(&painter, plot, &range, self.waveform.markers(), x, false);
        });
    }

    fn tabs(&mut self, ui: &mut Ui) {
        ui.add_space(10.0);
        section(ui, "TABS");
        inspector_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let mut action = None;
            ui.horizontal_wrapped(|ui| {
                for (index, (tab, editing_definition)) in self.views.iter_mut().enumerate() {
                    let (rect, _) = ui.allocate_exact_size(vec2(123.0, TAB_HEIGHT), Sense::hover());
                    let state = ViewTabState {
                        active: self.active_view == index,
                        editing_definition: *editing_definition,
                        closable: index != 0,
                    };
                    if let Some(pressed) = tab.show(ui, rect, state) {
                        action = Some((index, pressed));
                    }
                }
                if icon_button(ui, Icon::Plus, false, true, "New view from this tab").clicked() {
                    action = Some((self.active_view, ViewTabAction::Duplicate));
                }
            });
            if let Some((index, action)) = action {
                self.tab_action(index, action);
            }
            ui.horizontal(|ui| {
                if sidebar_tab(ui, "Inspector", !self.signals_tab).clicked() {
                    self.signals_tab = false;
                }
                if sidebar_tab(ui, "Signals", self.signals_tab).clicked() {
                    self.signals_tab = true;
                }
            });
        });
    }

    fn tab_action(&mut self, index: usize, action: ViewTabAction) {
        match action {
            ViewTabAction::Activate => self.active_view = index,
            ViewTabAction::Duplicate => {
                let id = self.next_view_id;
                let view = ViewTab::new(id, format!("View {id}"));
                self.views.push((view, self.views[index].1));
                self.next_view_id += 1;
                self.active_view = self.views.len() - 1;
            }
            ViewTabAction::Close => {
                self.views.remove(index);
                if index <= self.active_view {
                    self.active_view -= 1;
                }
            }
        }
    }

    fn icons(&mut self, ui: &mut Ui) {
        ui.add_space(10.0);
        section(ui, "TOOLBAR ICONS");
        inspector_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                for (index, &symbol) in Icon::ALL.iter().enumerate() {
                    let selected = self.selected_icon == Some(index);
                    if icon_button(ui, symbol, selected, true, &format!("{symbol:?}")).clicked() {
                        self.selected_icon = (!selected).then_some(index);
                    }
                }
            });
        });
    }
}

impl Default for DesignReference {
    fn default() -> Self {
        Self {
            name: "CLK".into(),
            bits: 8,
            voltage: 3.3,
            applied_voltage: None,
            enabled: true,
            format: 0,
            library_filter: Library::default(),
            kernel: DEFAULT_DIGITAL_KERNEL,
            mode: 0,
            selected: true,
            running: false,
            checked: true,
            level: 35,
            words: "A9 01 8D 00 02\n4C 00 80".into(),
            views: vec![
                (ViewTab::new(0, "Schematic"), false),
                (ViewTab::new(1, "Definition"), true),
            ],
            active_view: 0,
            next_view_id: 2,
            signals_tab: false,
            selected_icon: None,
            truth_table: TruthTable::analyze(&Example::HalfAdder.circuit())
                .expect("the built-in half-adder has a truth table"),
            waveform: Viewport::default(),
            waveform_samples: include_str!("../../website/evidence/rc-samples.csv")
                .lines()
                .filter_map(|line| {
                    let row = line.strip_prefix("trapezoidal,")?;
                    let (time, volts) = row.split_once(',')?;
                    Some((time.parse().ok()?, volts.parse().ok()?))
                })
                .collect(),
        }
    }
}

impl eframe::App for DesignReference {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

fn signals(ui: &mut Ui) {
    section(ui, "SIGNALS AND READINGS");
    inspector_card(ui, |ui| {
        signal_list(ui, |ui| {
            for (name, level) in [
                ("Low", Signal::Bits(0, 1)),
                ("High", Signal::Bits(1, 1)),
                ("Bus", Signal::Bits(0x5a, 8)),
                ("High impedance", Signal::Z),
                ("Unknown", Signal::Unknown),
                ("Conflict", Signal::Conflict),
                (
                    "Partially driven",
                    Signal::PartialBus {
                        value: 1,
                        driven: 3,
                        width: 4,
                    },
                ),
            ] {
                let color = signal_color(level);
                let value = level.display();
                let action = format!("Copy {name} value");
                let row = SignalRow {
                    name,
                    marker: SignalMarker::Level(color),
                    value: SignalValue::Level(&value, color),
                    sense: Sense::click(),
                }
                .show(ui)
                .response;
                row.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, row.enabled(), &action)
                });
                if row.on_hover_text(action).clicked() {
                    ui.ctx().copy_text(value);
                }
            }
            let _ = reading_title(ui, "Analog trace");
            for (name, value, marker) in [
                ("Input", Some(3.3), SignalMarker::Trace(MINT)),
                ("Output", Some(0.012), SignalMarker::Trace(BLUE)),
                ("Unmeasured", None, SignalMarker::None),
            ] {
                SignalRow {
                    name,
                    marker,
                    value: SignalValue::Quantity(value, "V"),
                    sense: Sense::hover(),
                }
                .show(ui);
            }
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
                crate::scope::paint_trigger_badge(ui.painter(), rect, rect.center().x);
                text(ui, "Trigger marker", 12.0, MUTED);
            });
        });
    });
}

fn tables(ui: &mut Ui, table: &TruthTable) {
    ui.add_space(10.0);
    section(ui, "TABLES");
    inspector_card(ui, |ui| {
        reading_title(ui, "Truth table");
        truth_table(ui, table);
    });
    inspector_card(ui, |ui| {
        signal_list(ui, |ui| {
            reading_title(ui, "Channel measurements");
            reading_row(
                ui,
                [
                    ("Min", quantity_parts(0.012, "V")),
                    ("Max", quantity_parts(3.3, "V")),
                ],
            );
            reading_row(
                ui,
                [
                    ("Frequency", quantity_parts(1_250.0, "Hz")),
                    ("Period", None),
                ],
            );
        });
    });
}

fn palette(ui: &mut Ui) {
    ui.add_space(10.0);
    section(ui, "PALETTE");
    inspector_card(ui, |ui| {
        ui.spacing_mut().interact_size.y = 16.0;
        ui.spacing_mut().item_spacing.y = 3.0;
        let (left, right) = PALETTE.split_at(PALETTE.len().div_ceil(2));
        ui.columns(2, |columns| {
            for (column, colors) in columns.iter_mut().zip([left, right]) {
                for &(name, color) in colors {
                    swatch(column, name, color);
                }
            }
        });
    });
}

fn swatch(ui: &mut Ui, name: &str, color: Color32) {
    ui.horizontal(|ui| {
        let [r, g, b, _] = color.to_array();
        let (rect, _) = ui.allocate_exact_size(vec2(16.0, 15.0), Sense::hover());
        ui.painter().rect_filled(rect, 3.0, color);
        ui.painter().rect_stroke(
            rect,
            3.0,
            egui::Stroke::new(1.0, BORDER),
            egui::StrokeKind::Inside,
        );
        text(ui, name, 12.0, TEXT);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.monospace(format!("#{r:02X}{g:02X}{b:02X}"));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_DIGITAL_KERNEL, DesignReference, Kernel, Library, PALETTE, ViewTabAction};
    use eframe::egui::{
        self, Context, Event, FullOutput, Modifiers, PointerButton, Pos2, Rect, vec2,
    };

    fn frame(
        ctx: &Context,
        reference: &mut DesignReference,
        width: f32,
        events: Vec<Event>,
    ) -> FullOutput {
        frame_at_size(ctx, reference, vec2(width, 920.0), events)
    }

    fn frame_at_size(
        ctx: &Context,
        reference: &mut DesignReference,
        size: egui::Vec2,
        events: Vec<Event>,
    ) -> FullOutput {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| reference.show(ui),
        );
        output.textures_delta.clear();
        output
    }

    fn label_positions<'a>(
        output: &'a FullOutput,
        label: &'a str,
    ) -> impl Iterator<Item = Pos2> + 'a {
        output.shapes.iter().filter_map(move |entry| {
            let egui::Shape::Text(text) = &entry.shape else {
                return None;
            };
            let center = text.visual_bounding_rect().center();
            (text.galley.text() == label && entry.clip_rect.contains(center)).then_some(center)
        })
    }

    fn label_position(output: &FullOutput, label: &str) -> Option<Pos2> {
        label_positions(output, label).next()
    }

    fn click(ctx: &Context, reference: &mut DesignReference, pos: Pos2) -> FullOutput {
        pointer_click(ctx, reference, pos, PointerButton::Primary)
    }

    fn pointer_click(
        ctx: &Context,
        reference: &mut DesignReference,
        pos: Pos2,
        button: PointerButton,
    ) -> FullOutput {
        let pointer = |pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(
            ctx,
            reference,
            1020.0,
            vec![Event::PointerMoved(pos), pointer(true)],
        );
        frame(ctx, reference, 1020.0, vec![pointer(false)])
    }

    #[test]
    fn primitive_groups_fit_in_the_reference_pane() {
        for width in [700.0, 1020.0] {
            let ctx = Context::default();
            let mut reference = DesignReference::new(&ctx);
            let output = frame_at_size(&ctx, &mut reference, vec2(width, 1240.0), vec![]);
            for heading in [
                "TABLES",
                "Truth table",
                "Channel measurements",
                "Frequency",
                "Number format",
                "Hex words",
                "BUTTONS AND TEXT",
                "PROPERTY CONTROLS",
                "Execution kernel",
                "STANDARD CONTROLS",
                "SIGNALS AND READINGS",
                "TABS",
                "COMPONENT FILTER",
                "PALETTE",
                "TOOLBAR ICONS",
            ] {
                assert!(
                    label_position(&output, heading).is_some(),
                    "{heading} at {width}"
                );
            }
            for name in reference
                .truth_table
                .inputs
                .iter()
                .chain(&reference.truth_table.outputs)
            {
                assert!(
                    label_position(&output, name).is_some(),
                    "table column {name} at {width}"
                );
            }
            let (left, right) = PALETTE.split_at(PALETTE.len().div_ceil(2));
            for column in [left, right] {
                let [first, second] = [column[0], column[1]].map(|(_, color)| {
                    let [r, g, b, _] = color.to_array();
                    label_position(&output, &format!("#{r:02X}{g:02X}{b:02X}")).unwrap()
                });
                assert!(
                    (first.x - second.x).abs() < 1.0,
                    "unaligned hex values at {width}"
                );
            }
        }
    }

    #[test]
    fn button_and_tab_corners_match_across_states() {
        fn assert_radius(output: &FullOutput, position: Pos2) {
            let rect = output
                .shapes
                .iter()
                .filter_map(|entry| match &entry.shape {
                    egui::Shape::Rect(rect)
                        if rect.rect.contains(position)
                            && rect.rect.height() <= 35.0
                            && rect.fill != egui::Color32::TRANSPARENT =>
                    {
                        Some(rect)
                    }
                    _ => None,
                })
                .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
                .expect("control frame");
            assert_eq!(rect.corner_radius, crate::widgets::CONTROL_RADIUS.into());
        }

        let ctx = Context::default();
        let mut reference = DesignReference::new(&ctx);
        let output = frame(&ctx, &mut reference, 1020.0, vec![]);
        let apply: Vec<_> = label_positions(&output, "Apply").collect();
        assert!(
            apply.len() >= 3,
            "enabled, disabled, and property Apply buttons"
        );
        for position in apply {
            assert_radius(&output, position);
            frame(
                &ctx,
                &mut reference,
                1020.0,
                vec![Event::PointerMoved(position)],
            );
            let hovered = frame(&ctx, &mut reference, 1020.0, vec![]);
            assert_radius(&hovered, position);
        }
        for label in ["Select", "Paused", "Schematic", "Inspector"] {
            assert_radius(&output, label_position(&output, label).unwrap());
        }
    }

    #[test]
    fn execution_kernel_selector_stacks_the_editor_choices_and_updates_selection() {
        let ctx = Context::default();
        let mut reference = DesignReference::new(&ctx);
        let output = frame(&ctx, &mut reference, 1020.0, vec![]);
        let [changed, planned, full] = ["Changed signals", "Combinational plan", "Full scan"]
            .map(|title| label_position(&output, title).unwrap());
        assert!(changed.y < planned.y && planned.y < full.y);
        assert_eq!(reference.kernel, DEFAULT_DIGITAL_KERNEL);
        click(&ctx, &mut reference, planned);
        assert_eq!(reference.kernel, Kernel::Planned);
        click(&ctx, &mut reference, full);
        assert_eq!(reference.kernel, Kernel::FullScan);
    }

    #[test]
    fn component_filter_shows_all_five_options_and_selects_a_category() {
        let ctx = Context::default();
        let mut reference = DesignReference::new(&ctx);
        let output = frame(&ctx, &mut reference, 1020.0, vec![]);
        for option in ["All", "I/O", "Gates", "Circuits", "74xx"] {
            assert!(
                label_position(&output, option).is_some(),
                "missing {option}"
            );
        }
        assert!(reference.library_filter == Library::All);
        let chips = label_position(&output, "74xx").unwrap();
        click(&ctx, &mut reference, chips);
        assert!(reference.library_filter == Library::Chips);
    }

    #[test]
    fn clickable_toolbar_and_segment_controls_share_a_pointer() {
        let ctx = Context::default();
        let mut reference = DesignReference::new(&ctx);
        let output = frame(&ctx, &mut reference, 1020.0, vec![]);
        for (label, cursor) in [
            ("Select", egui::CursorIcon::PointingHand),
            ("Manual", egui::CursorIcon::PointingHand),
            ("Undo", egui::CursorIcon::Default),
        ] {
            let pos = label_position(&output, label).unwrap();
            frame(&ctx, &mut reference, 1020.0, vec![Event::PointerMoved(pos)]);
            let hovered = frame(&ctx, &mut reference, 1020.0, vec![]);
            assert_eq!(hovered.platform_output.cursor_icon, cursor);
        }
    }

    #[test]
    fn actions_menu_handles_anchored_and_secondary_clicks() {
        for (caption, button) in [
            ("Menu", PointerButton::Primary),
            ("Pan", PointerButton::Secondary),
        ] {
            let ctx = Context::default();
            let mut reference = DesignReference::new(&ctx);
            reference.level = 79;
            let closed = frame(&ctx, &mut reference, 1020.0, vec![]);
            assert!(label_position(&closed, "Copy applied voltage").is_none());
            let trigger = label_position(&closed, caption).unwrap();
            pointer_click(&ctx, &mut reference, trigger, button);
            let open = frame(&ctx, &mut reference, 1020.0, vec![]);
            let disabled = label_position(&open, "Copy applied voltage").unwrap();
            let output = click(&ctx, &mut reference, disabled);
            assert!(
                !output
                    .platform_output
                    .commands
                    .iter()
                    .any(|command| { matches!(command, egui::OutputCommand::CopyText(_)) })
            );
            let open = frame(&ctx, &mut reference, 1020.0, vec![]);
            let reset = label_position(&open, "Reset samples").unwrap();
            click(&ctx, &mut reference, reset);
            assert_eq!(reference.level, DesignReference::default().level);
            let closed = frame(&ctx, &mut reference, 1020.0, vec![]);
            assert!(label_position(&closed, "Copy applied voltage").is_none());
        }
    }

    #[test]
    fn run_control_changes_the_sample_state() {
        let ctx = Context::default();
        let mut reference = DesignReference::new(&ctx);
        let output = frame(&ctx, &mut reference, 1020.0, vec![]);
        let pos = label_position(&output, "Paused").unwrap();
        click(&ctx, &mut reference, pos);
        assert!(reference.running);
        let output = frame(&ctx, &mut reference, 1020.0, vec![]);
        assert!(label_position(&output, "Running").is_some());
    }

    #[test]
    fn apply_records_the_sample_and_signal_rows_copy_their_values() {
        let ctx = Context::default();
        let mut reference = DesignReference::new(&ctx);
        let output = frame(&ctx, &mut reference, 1020.0, vec![]);
        let apply = label_position(&output, "Apply").unwrap();
        let bus = label_position(&output, "Bus").unwrap();
        click(&ctx, &mut reference, apply);
        assert_eq!(reference.applied_voltage, Some(3.3));

        let output = click(&ctx, &mut reference, bus);
        assert!(output.platform_output.commands.iter().any(|command| {
            matches!(command, egui::OutputCommand::CopyText(value) if value == "0x5A")
        }));
    }

    #[test]
    fn both_voltage_fields_disable_and_match_the_si_readout() {
        let ctx = Context::default();
        let mut reference = DesignReference::new(&ctx);
        reference.voltage = 0.001;
        let output = frame(&ctx, &mut reference, 1020.0, vec![]);
        click(
            &ctx,
            &mut reference,
            label_position(&output, "Enabled").unwrap(),
        );
        assert!(
            !reference.enabled,
            "clicking the switch label should flip it"
        );
        let output = frame(&ctx, &mut reference, 1020.0, vec![]);
        let mut values: Vec<_> = label_positions(&output, "1.00 mV").collect();
        values.sort_by(|a, b| a.y.total_cmp(&b.y));
        assert_eq!(values.len(), 3);
        for pos in [values[0], values[2]] {
            click(&ctx, &mut reference, pos);
            frame(&ctx, &mut reference, 1020.0, vec![Event::Text("2".into())]);
            assert_eq!(reference.voltage, 0.001);
        }
    }

    #[test]
    fn sidebar_tabs_match_canvas_tabs_and_have_no_close_control() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let mut reference = DesignReference::new(&ctx);
        let output = frame(&ctx, &mut reference, 1020.0, vec![]);
        let font = |title: &str| {
            output
                .shapes
                .iter()
                .find_map(|entry| match &entry.shape {
                    egui::Shape::Text(text) if text.galley.text() == title => {
                        Some(text.galley.job.sections[0].format.font_id.clone())
                    }
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(font("Inspector"), font("Schematic"));
        let close_buttons = output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .filter(|(_, node)| node.label() == Some("Close view"))
            .count();
        assert_eq!(
            close_buttons, 1,
            "only the secondary canvas view is closable"
        );
        let signals = label_position(&output, "Signals").unwrap();
        click(&ctx, &mut reference, signals);
        assert!(reference.signals_tab);
        assert_eq!(reference.views.len(), 2);
    }

    #[test]
    fn duplicate_creates_a_new_closable_tab() {
        let ctx = Context::default();
        let mut reference = DesignReference::new(&ctx);
        reference.tab_action(1, ViewTabAction::Duplicate);
        let output = frame(&ctx, &mut reference, 1020.0, vec![]);
        assert!(label_position(&output, "Definition").is_some());
        assert!(label_position(&output, "View 2").is_some());
        assert_eq!(reference.views.len(), 3);
        assert_eq!(reference.active_view, 2);
        assert!(reference.views[2].1);

        reference.tab_action(2, ViewTabAction::Close);
        assert_eq!(reference.views.len(), 2);
        assert_eq!(reference.active_view, 1);
    }
}
