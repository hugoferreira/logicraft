//! Workbench analysis modes, scope and truth-table panels, and data encoding.
use super::{Command, Context, MUTED, PANEL, SAMPLE_INTERVAL, TruthTable, Ui, Workbench, egui, panel_frame, scope, text};
use crate::widgets::{analysis_toolbar, tables::truth_table};
use std::io::{self, Write};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Analysis {
    Truth,
    Timing,
}

impl Workbench {
    pub(super) fn set_analysis(&mut self, action: Analysis) {
        let mode = (self.analysis != Some(action)).then_some(action);
        self.set_analysis_mode(mode);
        if mode == Some(Analysis::Timing) && self.circuit.analog.is_some() && !self.has_selection()
        {
            self.show_analog_signals();
        }
    }

    pub(super) fn set_analysis_mode(&mut self, mode: Option<Analysis>) {
        let trace = mode == Some(Analysis::Timing);
        if trace != (self.analysis == Some(Analysis::Timing)) {
            if !trace {
                self.scope_expanded = false;
                self.scope_floating = false;
            }
            if self.circuit.analog.is_none() {
                if !trace {
                    self.timing_view.channels_changed();
                }
                self.command(Command::ShowTrace(trace));
            } else if !trace {
                self.analog_timing_view = scope::ScopeView::default();
                self.command(Command::ClearAnalogTraces);
            }
        }
        self.analysis = mode;
    }

    pub(super) fn write_analysis_csv(
        &self,
        analysis: Analysis,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        match analysis {
            Analysis::Truth => {
                let table = self
                    .table
                    .as_ref()
                    .and_then(|table| table.as_ref().ok())
                    .ok_or_else(|| io::Error::other("The truth table is unavailable."))?;
                write_truth_csv(table, output)
            }
            Analysis::Timing => {
                let frame = self.timing_view.frame(&self.sample);
                if frame.trace_channels.is_empty() || frame.trace.is_empty() {
                    return Err(io::Error::other("The timing capture is empty."));
                }
                let mut csv = csv_writer(output);
                csv.write_record(
                    std::iter::once("Update").chain(
                        frame
                            .trace_channels
                            .iter()
                            .map(|channel| channel.label.as_str()),
                    ),
                )?;
                let range = self.timing_view.export_range(frame.trace.len());
                let first_update = scope::first_update(frame) + range.start as u64;
                for (row, sample) in frame.trace.range(range).enumerate() {
                    csv.write_record(
                        std::iter::once((first_update + row as u64).to_string())
                            .chain(sample.iter().map(|signal| signal.display())),
                    )?;
                }
                csv.flush()
            }
        }
    }

    fn save_analysis_csv(&mut self, analysis: Analysis) {
        let label = match analysis {
            Analysis::Truth if self.table.as_ref().is_some_and(Result::is_ok) => "truth table",
            Analysis::Timing => {
                let frame = self.timing_view.frame(&self.sample);
                if frame.trace_channels.is_empty() || frame.trace.is_empty() {
                    return;
                }
                "timing"
            }
            Analysis::Truth => return,
        };
        self.save_analysis_file(label, "CSV spreadsheet", "csv", |editor, output| {
            editor.write_analysis_csv(analysis, output)
        });
    }

    fn save_timing_vcd(&mut self) {
        let frame = self.timing_view.frame(&self.sample);
        let range = self.timing_view.export_range(frame.trace.len());
        if !range.is_empty()
            && frame.trace.get(range.start).is_some()
            && !frame.trace_channels.is_empty()
        {
            self.save_analysis_file("timing", "VCD waveform", "vcd", |editor, output| {
                scope::write_vcd(output, editor.timing_view.frame(&editor.sample), range)
            });
        }
    }

    pub(super) fn analyze_visible_truth_table(&self) -> Result<TruthTable, &'static str> {
        if self.circuit.analog.is_some() {
            return Err("Truth tables apply to digital circuits.");
        }
        match self.module_view() {
            Some(view) => {
                TruthTable::analyze_module(&view.module, view.parameter_overrides(&self.circuit))
            }
            None => TruthTable::analyze(&self.circuit),
        }
    }

    pub(super) fn truth_panel(&mut self, ui: &mut Ui) {
        if self.table.is_none() {
            let revision = self.runtime.revision();
            let tab = self.active_view_id();
            self.table = match self.module_view().cloned() {
                Some(view) => self.truth_task.poll_module(
                    revision,
                    tab,
                    &view.module,
                    view.parameter_overrides(&self.circuit),
                ),
                None => self.truth_task.poll(revision, &self.circuit),
            };
            if self.table.is_none() {
                ui.ctx().request_repaint_after(SAMPLE_INTERVAL);
            }
        }
        let can_export = self.table.as_ref().is_some_and(Result::is_ok);
        analysis_toolbar::show(ui, "Truth table", None, 0.0, |ui, section| {
            if matches!(section, analysis_toolbar::Section::Actions) {
                let (close, options) = analysis_toolbar::end_buttons(
                    ui,
                    Some("Hide truth table"),
                    "More truth table actions",
                    false,
                );
                if close {
                    self.set_analysis_mode(None);
                }
                analysis_toolbar::more_menu(&options, |ui| {
                    if ui
                        .add_enabled(can_export, egui::Button::new("Export CSV…"))
                        .clicked()
                    {
                        self.save_analysis_csv(Analysis::Truth);
                        ui.close();
                    }
                });
            }
        });
        match self.table.as_ref() {
            Some(Ok(table)) => truth_table(ui, table),
            Some(Err(message)) => text(ui, *message, 13.0, MUTED),
            None => text(ui, "Generating truth table…", 13.0, MUTED),
        }
    }

    pub(super) fn scope_panel(&mut self, ui: &mut Ui) {
        let height = ui.available_height().max(0.0);
        let max = height * 0.75;
        let min = 205.0_f32.min(height * 0.45);
        let panel = if self.scope_expanded {
            egui::Panel::bottom("scope expanded")
                .exact_size(max)
                .resizable(false)
        } else {
            egui::Panel::bottom("scope")
                .default_size((height * 0.44).clamp(min, max))
                .size_range(min..=max)
                .resizable(true)
        };
        panel.frame(panel_frame(PANEL, 13, 5)).show(ui, |ui| {
            // Keep the chosen height even before the first sample arrives.
            ui.take_available_space();
            self.scope_contents(ui);
        });
    }

    pub(super) fn scope_window(&mut self, ctx: &Context) {
        let title = if self.circuit.analog.is_some() {
            "Logicraft · Analog scope"
        } else {
            "Logicraft · Digital scope"
        };
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("Logicraft scope"),
            egui::ViewportBuilder::default()
                .with_title(title)
                .with_inner_size([1060.0, 540.0])
                .with_min_inner_size([580.0, 280.0]),
            |ui, class| {
                if class != egui::ViewportClass::EmbeddedWindow
                    && ui.input(|input| input.viewport().close_requested())
                {
                    self.scope_floating = false;
                    return;
                }
                egui::CentralPanel::default()
                    .frame(panel_frame(PANEL, 13, 8))
                    .show(ui, |ui| self.scope_contents(ui));
            },
        );
        if !self.scope_floating {
            ctx.request_repaint();
        }
    }

    fn scope_contents(&mut self, ui: &mut Ui) {
        self.scope_toolbar(ui);
        if self.analysis != Some(Analysis::Timing) {
            return;
        }
        if self.circuit.analog.is_some() {
            if let Some(live) = &self.sample.analog {
                self.analog_timing_view.measurement_panel(ui, live);
            }
            self.analog_scope(ui);
        } else {
            self.timing_view.tools_panel(ui, &self.sample);
            if let Some(scope::ScopeAction::RemoveDigitalTrace(column)) =
                self.timing_view.show(ui, &self.sample)
            {
                let _ = self.remove_digital_trace(column);
            }
        }
    }

    pub(super) fn scope_toolbar(&mut self, ui: &mut Ui) {
        use scope::ScopeAction;

        let analog = self.circuit.analog.is_some();
        let action = if analog {
            let live = self.sample.analog.clone().unwrap_or_default();
            self.analog_timing_view.toolbar(
                ui,
                &live,
                &mut self.scope_expanded,
                self.scope_floating,
            )
        } else {
            self.timing_view.toolbar(
                ui,
                &self.sample,
                &mut self.scope_expanded,
                self.scope_floating,
            )
        };
        match action {
            Some(ScopeAction::Close) => self.set_analysis_mode(None),
            Some(ScopeAction::ToggleDock) => {
                self.set_scope_floating(ui.ctx(), !self.scope_floating);
            }
            Some(ScopeAction::BrowseSignals) => self.show_analog_signals(),
            Some(ScopeAction::ExportCsv) if analog => self.save_analog_scope_csv(),
            Some(ScopeAction::ExportCsv) => self.save_analysis_csv(Analysis::Timing),
            Some(ScopeAction::ExportVcd) => self.save_timing_vcd(),
            Some(ScopeAction::TraceDepth(depth)) => {
                self.timing_view.maintain_history_depth(depth);
                self.command(Command::TraceDepth(depth));
            }
            // Trace removal is reported by the scope rows, not the toolbar.
            Some(ScopeAction::RemoveDigitalTrace(_)) => {}
            None => {}
        }
    }

    pub(super) fn set_scope_floating(&mut self, ctx: &Context, floating: bool) {
        self.scope_floating = floating;
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }

    /// Removes one custom digital trace, through the same operation the
    /// window and `scope_configure` call. The trace's column leaves every
    /// recorded row; the other channels keep their data and timestamps, and
    /// the trigger and decoder follow the surviving channels.
    pub(super) fn remove_digital_trace(&mut self, channel: usize) -> Result<(), String> {
        self.validate_digital_trace_removal(channel)?;
        self.queue_digital_trace_removal(channel);
        Ok(())
    }

    pub(super) fn validate_digital_trace_removal(&self, channel: usize) -> Result<(), String> {
        let count = self.sample.trace_channels.len();
        let Some(traced) = self.sample.trace_channels.get(channel) else {
            return Err(format!(
                "channel {channel} does not exist; the digital scope has {count} channels"
            ));
        };
        if !traced.is_added_net() {
            return Err(format!(
                "channel {channel} ({}) follows the circuit; only added nets can be removed",
                traced.label
            ));
        }
        Ok(())
    }

    pub(super) fn queue_digital_trace_removal(&mut self, channel: usize) {
        self.timing_view.remove_channel(channel);
        self.command(Command::RemoveDigitalTrace(channel));
        // The worker remaps its current trigger with the trace. Track that
        // change so the next GUI sync only sends new trigger settings.
        if let Some(trigger) = &mut self.worker_trigger {
            if trigger.channel == channel {
                self.worker_trigger = None;
            } else if trigger.channel > channel {
                trigger.channel -= 1;
            }
        }
    }
}

// Streams B CSV bytes in O(B) time. Each formatted signal uses constant
// scratch space because signal widths are bounded, and the writer buffers a fixed block.
pub(super) fn write_truth_csv(table: &TruthTable, output: &mut dyn Write) -> io::Result<()> {
    let mut csv = csv_writer(output);
    csv.write_record(table.inputs.iter().chain(&table.outputs))?;
    for (inputs, outputs) in &table.rows {
        csv.write_record(inputs.iter().chain(outputs).map(|signal| signal.display()))?;
    }
    csv.flush()
}

pub(super) fn csv_writer(output: &mut dyn Write) -> csv::Writer<&mut dyn Write> {
    csv::WriterBuilder::new()
        .terminator(csv::Terminator::CRLF)
        .from_writer(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::{Circuit, Signal};
    use eframe::egui::{Pos2, Rect, vec2};

    #[test]
    fn analysis_toolbars_share_alignment_and_truth_exports_from_more() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let render = |editor: &mut Workbench, width, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 420.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    if editor.analysis == Some(Analysis::Truth) {
                        editor.truth_panel(ui);
                    } else {
                        editor.scope_toolbar(ui);
                    }
                },
            );
            output.textures_delta.clear();
            output
        };
        let locate = |output: &egui::FullOutput, label: &str| {
            output.shapes.iter().find_map(|entry| match &entry.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect())
                }
                _ => None,
            })
        };
        let more = |output: &egui::FullOutput| {
            let dots: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|entry| match &entry.shape {
                    egui::Shape::Circle(circle) if (circle.radius - 1.36).abs() < 0.01 => {
                        Some(circle.center)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(dots.len(), 3);
            dots[1]
        };
        let click = |editor: &mut Workbench, pos| {
            for pressed in [true, false] {
                render(
                    editor,
                    780.0,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        };

        editor.table = Some(TruthTable::analyze(&editor.circuit));
        editor.set_analysis_mode(Some(Analysis::Truth));
        render(&mut editor, 780.0, vec![]);
        let truth = render(&mut editor, 780.0, vec![]);
        let truth_heading = locate(&truth, "Truth table").unwrap();
        let truth_more = more(&truth);
        assert!(locate(&truth, "Export CSV…").is_none());
        click(&mut editor, truth_more);
        let menu = render(&mut editor, 780.0, vec![]);
        assert!(locate(&menu, "Export CSV…").is_some());

        editor.set_analysis_mode(Some(Analysis::Timing));
        let digital = render(&mut editor, 780.0, vec![]);
        editor.load(Circuit::analog_circuit(), "Analog toolbar".into(), None);
        editor.set_analysis_mode(Some(Analysis::Timing));
        let analog = render(&mut editor, 780.0, vec![]);
        for (frame, title, action) in [
            (&digital, "Digital scope", "Decode"),
            (&analog, "Analog scope", "Add signal…"),
        ] {
            let heading = locate(frame, title).unwrap();
            assert!((heading.left() - truth_heading.left()).abs() <= 1.0);
            assert!((heading.center().y - truth_heading.center().y).abs() <= 1.0);
            assert_eq!(more(frame), truth_more);
            let measure = locate(frame, "Measure").unwrap();
            assert!(measure.right() < locate(frame, action).unwrap().left());
        }
        assert_eq!(
            locate(&digital, "Measure").unwrap(),
            locate(&analog, "Measure").unwrap(),
        );
    }

    #[test]
    fn csv_exports_quote_labels_and_keep_the_retained_update_numbers() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = editor.circuit.clone();
        circuit.nodes[0].label = r#"A,"left""#.into();
        editor.load(circuit, "CSV test".into(), None);
        editor.table = Some(TruthTable::analyze(&editor.circuit));
        let capture = |editor: &Workbench, analysis| {
            let mut bytes = Vec::new();
            editor.write_analysis_csv(analysis, &mut bytes).unwrap();
            String::from_utf8(bytes).unwrap()
        };
        let header = concat!(r#""A,""left""",B,SUM,CARRY"#, "\r\n");
        assert_eq!(
            capture(&editor, Analysis::Truth),
            format!("{header}0,0,0,0\r\n0,1,1,0\r\n1,0,1,0\r\n1,1,0,1\r\n")
        );

        editor.set_analysis_mode(Some(Analysis::Timing));
        for _ in 0..98 {
            editor.command(Command::SetInput(1, Signal::Bits(1, 1)));
        }
        let timing = capture(&editor, Analysis::Timing);
        assert!(timing.starts_with(&format!("Update,{header}3,1,1,0,1\r\n")));
        assert!(timing.ends_with("98,1,1,0,1\r\n"));
        assert_eq!(timing.lines().count(), 97);
    }
}
