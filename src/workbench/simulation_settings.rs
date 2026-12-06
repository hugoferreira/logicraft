use crate::widgets::QuantityProperty as _;
use super::{
    Align, AnalogPart, Command, Icon, Kernel, Kind, Layout, MUTED, RichText, Tool, Ui, Workbench,
    analog_ui, bar_button_sized, clock_controls, egui, icon_button, pos2, segments, settings_card,
    settings_window, text, toolbar_button, vec2,
};
use crate::analog::{Integration, Settings};
use crate::runtime::SAMPLE_RATES_HZ;
use crate::widgets::{Form, Property, SettingsWindow, settings_group_title, vertical_segments};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Solver,
    Clocks,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Panel {
    open: bool,
    page: Page,
}

pub(super) fn execution_kernel_selector(ui: &mut Ui, kernel: &mut Kernel) -> bool {
    settings_group_title(ui, "Execution kernel");
    vertical_segments(
        ui,
        kernel,
        &[
            (
                Kernel::Dirty,
                "Changed signals",
                "Recompute only the parts affected by signal changes.",
            ),
            (
                Kernel::Planned,
                "Combinational plan",
                "Evaluate supported logic in dependency order.",
            ),
            (
                Kernel::FullScan,
                "Full scan",
                "Evaluate every part on each pass.",
            ),
        ],
    )
}

impl Workbench {
    pub(super) fn solver_button(&mut self, ui: &mut Ui, editable: bool) {
        let mut panel = self.simulation_settings;
        let button = toolbar_button(
            ui,
            Icon::Sliders,
            "Solver",
            76.0,
            panel.open && editable,
            editable,
            "Simulation settings, clocks and timing sources",
        );
        if button.clicked() {
            panel.open = !panel.open;
        }
        if !panel.open || !editable {
            self.simulation_settings = panel;
            return;
        }

        let width = 310.0;
        let origin = pos2(
            (button.rect.right() - width - 12.0).max(ui.ctx().content_rect().left()),
            button.rect.bottom() + 7.0,
        );
        let (_, dismiss) = settings_window(
            ui.ctx(),
            SettingsWindow {
                id: ui.scope_id().with("simulation settings"),
                title: "Simulation settings",
                default_pos: origin,
                width,
            },
            &mut panel.open,
            |_| {},
            |ui| {
                segments(
                    ui,
                    &mut panel.page,
                    &[
                        (Page::Solver, "Solver", "Configure how the simulation runs"),
                        (
                            Page::Clocks,
                            "Clocks & sources",
                            "Place and configure timing sources",
                        ),
                    ],
                );
                match panel.page {
                    Page::Solver => {
                        self.solver_settings(ui);
                        false
                    }
                    Page::Clocks => self.timing_sources(ui),
                }
            },
        )
        .unwrap_or_default();
        panel.open &= !dismiss;
        self.simulation_settings = panel;
    }

    fn solver_settings(&mut self, ui: &mut Ui) {
        if let Some(mut settings) = self.circuit().analog {
            settings_group_title(ui, "Integration method");
            vertical_segments(
                ui,
                &mut settings.integration,
                &[
                    (Integration::Trapezoidal, "Trapezoidal", ""),
                    (Integration::BackwardEuler, "Backward Euler", ""),
                    (
                        Integration::ExactRcRl,
                        "Hybrid",
                        "Uses exact steps for supported circuits and trapezoidal integration for other steps.",
                    ),
                ],
            );
            let mut step = f64::from(settings.step_ns) / 1_000.0;
            let range = Settings::STEP_RANGE;
            if Property::settings("Time step")
                .quantity(
                    ui,
                    &mut step,
                    "µs",
                    f64::from(*range.start()) / 1_000.0..=f64::from(*range.end()) / 1_000.0,
                    0.1,
                )
                .changed()
            {
                settings.step_ns = (step * 1_000.0).round() as u32;
            }
            if Some(settings) != self.circuit().analog {
                self.edit(|circuit| circuit.analog = Some(settings));
            }
        } else {
            let mut kernel = self.kernel;
            if execution_kernel_selector(ui, &mut kernel) {
                self.kernel = kernel;
                self.command(Command::SetKernel(kernel));
            }
        }
        let mut rate = self.sample_rate;
        let rates = SAMPLE_RATES_HZ.map(|hz| (hz, format!("{hz} Hz")));
        let options = rates
            .each_ref()
            .map(|(hz, label)| (*hz, label.as_str(), "Maximum display updates per second"));
        if Property::settings("Display refresh").segments(ui, &mut rate, &options) {
            self.set_display_refresh_rate(rate);
        }
    }

    pub(super) fn set_display_refresh_rate(&mut self, hz: u32) {
        if hz != self.sample_rate {
            self.sample_rate = hz;
            self.command(Command::SampleRate(hz));
        }
    }

    fn timing_sources(&mut self, ui: &mut Ui) -> bool {
        let analog = self.circuit().analog.is_some();
        let kind = if analog {
            Kind::Analog(AnalogPart::Clock)
        } else {
            Kind::Clock
        };
        if bar_button_sized(
            ui,
            Icon::Plus,
            "Add clock",
            vec2(99.0, 24.0),
            false,
            true,
            "Place a clock on the canvas",
        )
        .clicked()
        {
            self.change_tool(Tool::Place(kind));
            return true;
        }

        let indices: Vec<_> = self
            .circuit()
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| {
                let timing_source = if analog {
                    matches!(node.kind, Kind::Analog(part) if part.periodic())
                } else {
                    node.kind == Kind::Clock
                };
                timing_source.then_some(index)
            })
            .collect();
        if indices.is_empty() {
            text(
                ui,
                if analog {
                    "No periodic sources in this circuit."
                } else {
                    "No clocks in this circuit."
                },
                12.0,
                MUTED,
            );
            return false;
        }

        let mut target = None;
        egui::ScrollArea::vertical()
            .max_height(365.0)
            .show(ui, |ui| {
                for index in indices {
                    ui.push_id(index, |ui| {
                        let mut source = self.circuit().nodes[index].clone();
                        let name = source.display_label().to_owned();
                        let pulse = settings_card(
                            ui,
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if icon_button(
                                            ui,
                                            Icon::Arrow,
                                            false,
                                            true,
                                            "Show on canvas",
                                        )
                                        .clicked()
                                        {
                                            target = Some(index);
                                        }
                                        ui.add_sized(
                                            [ui.available_width(), 24.0],
                                            egui::Label::new(
                                                RichText::new(&name).size(13.0).strong(),
                                            )
                                            .halign(Align::Min)
                                            .truncate(),
                                        )
                                        .on_hover_text(&name);
                                    });
                                });
                            },
                            |ui| {
                                if let Kind::Analog(part) = source.kind {
                                    analog_ui::source_frequency(ui, Form::Settings, &mut source);
                                    if matches!(
                                        part,
                                        AnalogPart::Clock
                                            | AnalogPart::SquareVoltage
                                            | AnalogPart::SquareRail
                                            | AnalogPart::PulseVoltage
                                    ) {
                                        // Pulse-shaped sources share the duty-cycle field.
                                        let duty = part.extras()[2];
                                        let mut value = source.analog.extra(2);
                                        if Property::settings("High time")
                                            .quantity(ui, &mut value, "%", duty.min..=duty.max, 1.0)
                                            .changed()
                                        {
                                            source.analog.set_extra(part, 2, value);
                                        }
                                    }
                                    false
                                } else {
                                    clock_controls(
                                        ui,
                                        Form::Settings,
                                        &mut source,
                                        self.signal(index),
                                        self.running,
                                        (index, self.session.runtime().revision()),
                                    )
                                }
                            },
                        );
                        if source != self.circuit().nodes[index] {
                            self.edit_node(index, source);
                        }
                        if pulse {
                            self.pulse_clock(index);
                        }
                    });
                }
            });
        if let Some(index) = target {
            self.center_node(index);
        }
        target.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::{Circuit, Node, Point};
    use crate::render::paint::{BG, BORDER, SURFACE};
    use crate::workbench::app::TOOLBAR_HEIGHT;
    use eframe::egui::{Context, PointerButton, Pos2, Rect};

    #[test]
    fn toolbar_opens_the_same_settings_and_places_the_correct_clock_in_each_mode() {
        for analog in [false, true] {
            let ctx = Context::default();
            let mut editor = Workbench::new(&ctx, None, None);
            ctx.global_style_mut(|style| style.animation_time = 0.0);
            let (mut circuit, clock) = if analog {
                (Circuit::analog_circuit(), Kind::Analog(AnalogPart::Clock))
            } else {
                (Circuit::default(), Kind::Clock)
            };
            let mut reference = Node::new(clock, Point(0, 0), "Reference clock");
            reference.realtime = !analog;
            circuit.nodes.push(reference);
            if analog {
                circuit.nodes.push(Node::new(
                    Kind::Analog(AnalogPart::AcVoltage),
                    Point(0, 80),
                    "Sine source",
                ));
            }
            editor.load(circuit, "Settings test".into(), None);
            let render = |editor: &mut Workbench, events| {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1352.0, 816.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::Panel::top("test toolbar")
                            .exact_size(TOOLBAR_HEIGHT)
                            .show(ui, |ui| editor.toolbar(ui, None));
                    },
                );
                output.textures_delta.clear();
                output
            };
            let locate = |output: &egui::FullOutput, caption: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|entry| match &entry.shape {
                        egui::Shape::Text(text) if text.galley.text() == caption => {
                            Some(text.visual_bounding_rect().center())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("Missing {caption} in analog={analog}"))
            };
            let click = |editor: &mut Workbench, pos: Pos2| {
                let pointer = |pressed| egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                render(editor, vec![egui::Event::PointerMoved(pos), pointer(true)]);
                render(editor, vec![pointer(false)]);
            };
            render(&mut editor, Vec::new());
            let toolbar = render(&mut editor, Vec::new());
            locate(&toolbar, "Scope");
            click(&mut editor, locate(&toolbar, "Solver"));
            render(&mut editor, Vec::new());
            let solver = render(&mut editor, Vec::new());
            locate(&solver, "Simulation settings");
            let (modes, selected) = if analog {
                locate(&solver, "Time step");
                click(&mut editor, locate(&solver, "Backward Euler"));
                assert_eq!(
                    editor.circuit().analog.unwrap().integration,
                    Integration::BackwardEuler
                );
                (["Trapezoidal", "Backward Euler", "Hybrid"], 1)
            } else {
                locate(&solver, "Execution kernel");
                click(&mut editor, locate(&solver, "Full scan"));
                assert_eq!(editor.kernel, Kernel::FullScan);
                (["Changed signals", "Combinational plan", "Full scan"], 2)
            };
            let solver = render(&mut editor, Vec::new());
            let rows = modes.map(|caption| {
                solver
                    .shapes
                    .iter()
                    .find_map(|entry| match &entry.shape {
                        egui::Shape::Text(text) if text.galley.text() == caption => {
                            assert!(!text.galley.elided);
                            Some((text.pos, text.galley.job.sections[0].format.color))
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("Missing {caption}"))
            });
            assert!(
                rows.windows(2)
                    .all(|pair| pair[0].0.x == pair[1].0.x && pair[0].0.y < pair[1].0.y)
            );
            for (index, (_, color)) in rows.into_iter().enumerate() {
                assert_eq!(color == crate::render::paint::MINT, index == selected);
            }
            let refresh = locate(&solver, "Display refresh");
            let options = SAMPLE_RATES_HZ.map(|hz| locate(&solver, &format!("{hz} Hz")));
            let borders_around = |position| {
                solver
                    .shapes
                    .iter()
                    .filter(|entry| {
                        matches!(
                            &entry.shape,
                            egui::Shape::Rect(rect) if rect.rect.contains(position)
                                && rect.stroke.color == BORDER
                                && (rect.fill == BG || rect.fill == SURFACE)
                        )
                    })
                    .count()
            };
            assert_eq!(borders_around(locate(&solver, modes[selected])), 1);
            assert_eq!(borders_around(options[0]), 1);
            assert!(
                options.iter().all(|option| (option.y - refresh.y).abs() < 1.0)
            );
            let spacing = options[1].x - options[0].x;
            assert!(
                options.windows(2).all(|pair| (pair[1].x - pair[0].x - spacing).abs() < 1.0)
            );
            click(&mut editor, locate(&solver, "30 Hz"));
            assert_eq!(editor.sample_rate, 30);
            let solver = render(&mut editor, Vec::new());
            click(&mut editor, locate(&solver, "Clocks & sources"));
            let clocks = render(&mut editor, Vec::new());
            locate(&clocks, "Reference clock");
            locate(&clocks, "Frequency");
            if analog {
                locate(&clocks, "Sine source");
                locate(&clocks, "High time");
            } else {
                locate(&clocks, "Manual");
            }
            click(&mut editor, locate(&clocks, "Add clock"));
            assert!(editor.tool == Tool::Place(clock));
            assert!(!editor.simulation_settings.open);
        }
    }
}
