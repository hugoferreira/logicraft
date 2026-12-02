//! Desktop window integration and frame layout.
use super::subcircuits::{DefinitionAction, DefinitionControls, WorkspaceGroups};
use super::{
    Action, Align, Align2, Analysis, BG, BORDER, ComponentFinder, Context, Example, ExampleLibrary,
    FontId, Frame, Icon, Key, Kind, Layout, MINT, MINT_BG, MUTED, ORANGE, PANEL, PointerButton,
    Response, RichText, SAMPLE_INTERVAL, SURFACE, Sense, Stroke, StrokeKind, TEXT, TOP, Tool, Ui,
    Workbench, bar_button_sized, divider, egui, focus_outline, format_quantity, icon, label,
    panel_frame, text, vec2,
};

use crate::widgets::{BarButtonStyle, CONTROL_RADIUS, styled_bar_button};

impl eframe::App for Workbench {
    fn logic(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        self.poll_snapshot(ctx, frame);
        if let Some(inbox) = self.mcp_inbox.take() {
            let gpu = frame.wgpu_render_state().map(|state| super::mcp::Gpu {
                device: state.device.clone(),
                queue: state.queue.clone(),
            });
            inbox.answer(self, ctx, gpu);
            self.mcp_inbox = Some(inbox);
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.draw(ui);
        self.model_libraries.show(ui.ctx());
        self.capture_frame(ui.ctx(), frame);
    }
}

impl Workbench {
    pub(super) fn draw(&mut self, ui: &mut Ui) {
        let mut groups = self.workspace_groups();
        if self.definition_tabs.active().is_some() {
            self.draw_definition_editor(ui, &mut groups);
        } else {
            self.draw_workspace(ui, None, &mut groups);
        }
        if let Some(path) = groups.selected_path() {
            self.activate_workspace_group(path);
            ui.ctx().request_repaint();
        }
        super::shortcuts::show(ui.ctx());
    }

    pub(super) fn draw_workspace(
        &mut self,
        ui: &mut Ui,
        definition: Option<DefinitionControls>,
        groups: &mut WorkspaceGroups,
    ) -> Option<DefinitionAction> {
        let ctx = ui.ctx().clone();
        if self.held_control.is_some() && !ctx.input(|input| input.focused) {
            self.release_control();
        }
        if definition.is_none()
            && !self.allow_close
            && ctx.input(|i| i.viewport().close_requested())
        {
            if self.has_dirty_subcircuit_tabs() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.notice = Some("Save or discard changes in the open subcircuit groups before closing.".into());
            } else if self.dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.pending = Some(Action::Quit);
            }
        }
        if !self.keyboard_input(&ctx) {
            self.shortcuts(&ctx);
        }
        let now = ctx.input(|input| input.time);
        self.sync_scope_trigger();
        #[cfg(test)]
        self.advance_clocks(now);
        self.sample_simulation();
        let animate_electrons = self
            .sample
            .analog
            .as_ref()
            .is_some_and(|sample| self.electron_display.advance(sample, now, self.running));
        if self.running {
            self.rate.observe(now, self.sample.updates);
        }
        let definition_action = egui::Panel::top("toolbar")
            .exact_size(TOOLBAR_HEIGHT)
            .resizable(false)
            .frame(panel_frame(TOP, 13, 0))
            .show(ui, |ui| self.toolbar(ui, definition))
            .inner;
        if self.panels.status {
            egui::Panel::bottom("status")
                .exact_size(32.0)
                .resizable(false)
                .frame(panel_frame(TOP, 17, 0))
                .show(ui, |ui| {
                    self.status(ui);
                    ui.interact(
                        ui.max_rect(),
                        ui.id().with("status options"),
                        Sense::click(),
                    )
                    .context_menu(|ui| {
                        if ui.button("Hide status bar").clicked() {
                            self.panels.status = false;
                            ui.close();
                        }
                    });
                });
        }
        let left = if ui.available_width() < 1100.0 {
            212.0
        } else {
            238.0
        };
        let right = if ui.available_width() < 1100.0 {
            245.0
        } else {
            276.0
        };
        if self.panels.library && self.module_view().is_none() {
            egui::Panel::left("library")
                .exact_size(left)
                .resizable(false)
                .frame(panel_frame(PANEL, 15, 16))
                .show(ui, |ui| self.library(ui));
        }
        self.inspector_pin = None;
        if self.panels.inspector {
            egui::Panel::right("inspector")
                .exact_size(right)
                .resizable(false)
                .frame(panel_frame(PANEL, 16, 15))
                .show(ui, |ui| {
                    if self.module_view().is_some() {
                        self.module_inspector(ui);
                    } else {
                        self.inspector(ui);
                    }
                });
        }
        if self.analysis == Some(Analysis::Timing) {
            if self.scope_floating {
                self.scope_window(&ctx);
            } else {
                self.scope_panel(ui);
            }
        } else if self.analysis == Some(Analysis::Truth) {
            egui::Panel::bottom("analysis")
                .default_size(235.0)
                .min_size(160.0)
                .max_size(355.0)
                .frame(panel_frame(PANEL, 13, 5))
                .show(ui, |ui| self.truth_panel(ui));
        }
        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show(ui, |ui| {
                // The canvas starts directly under the tab strip.
                ui.spacing_mut().item_spacing.y = 0.0;
                self.view_tabs(ui, groups);
                self.canvas(ui);
            });
        self.save_changes_dialog(&ctx);
        if self.pending.is_none() {
            if let Some(index) = self.example_browser.show(&ctx) {
                self.action(
                    Action::InstalledExample {
                        library: ExampleLibrary::Digital,
                        index,
                        revision: self.example_browser.revision(),
                    },
                    &ctx,
                );
            }
            if let Some(index) = self.circuitjs_browser.show(&ctx) {
                self.action(
                    Action::InstalledExample {
                        library: ExampleLibrary::CircuitJs,
                        index,
                        revision: self.circuitjs_browser.revision(),
                    },
                    &ctx,
                );
            }
            self.live_input_dialog(&ctx);
            self.chip_layout_dialog(&ctx);
            self.extraction_dialog(&ctx);
            self.subcircuit_library_dialog(&ctx);
            self.finder_dialog(&ctx);
            self.import_report_dialog(&ctx);
            self.memory_dialog(&ctx);
            self.instruction_dialog(&ctx);
        }
        // New simulation snapshots wake the UI. Only visual animation needs a frame timer.
        if animate_electrons {
            ctx.request_repaint_after(SAMPLE_INTERVAL);
        }
        if self.running
            && self.panels.status
            && let Some(delay) = self.rate.next_sample(now, self.sample.updates)
        {
            ctx.request_repaint_after(delay);
        }
        definition_action
    }
}

pub(super) fn configure(ctx: &Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = PANEL;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = BG;
    visuals.override_text_color = Some(TEXT);
    visuals.widgets.inactive.bg_fill = SURFACE;
    visuals.widgets.inactive.weak_bg_fill = SURFACE;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.hovered.bg_fill = BORDER;
    visuals.widgets.active.bg_fill = MINT_BG;
    visuals.selection.bg_fill = MINT_BG;
    visuals.selection.stroke = Stroke::new(1.0, MINT);
    let widgets = &mut visuals.widgets;
    for state in [
        &mut widgets.noninteractive,
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        state.corner_radius = CONTROL_RADIUS.into();
    }
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals(visuals);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.spacing.item_spacing = vec2(6.0, 7.0);
        style.spacing.interact_size.y = 28.0;
        style
            .text_styles
            .insert(egui::TextStyle::Body, FontId::proportional(14.0));
    });
}

pub(super) const TOOLBAR_HEIGHT: f32 = if cfg!(target_os = "macos") {
    34.0
} else {
    46.0
};
const TOOLBAR_BUTTON_HEIGHT: f32 = if cfg!(target_os = "macos") {
    28.0
} else {
    33.0
};
#[cfg(target_os = "macos")]
const WINDOW_CONTROLS_GUTTER: f32 = 76.0;

pub(super) fn toolbar_button(
    ui: &mut Ui,
    symbol: Icon,
    title: &str,
    width: f32,
    selected: bool,
    enabled: bool,
    tip: &str,
) -> Response {
    bar_button_sized(
        ui,
        symbol,
        title,
        vec2(width, TOOLBAR_BUTTON_HEIGHT),
        selected,
        enabled,
        tip,
    )
}

pub(super) fn run_button(ui: &mut Ui, running: bool) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(88.0, TOOLBAR_BUTTON_HEIGHT), Sense::click());
    let (tint, icon_kind, title, action) = if running {
        (MINT, Icon::Pause, "Running", "Pause simulation (Space)")
    } else {
        (ORANGE, Icon::Play, "Paused", "Resume simulation (Space)")
    };
    let emphasis = if response.hovered() { 0.25 } else { 0.15 };
    ui.painter().rect(
        rect,
        CONTROL_RADIUS,
        tint.gamma_multiply(emphasis),
        Stroke::new(1.0, tint.gamma_multiply(0.53)),
        StrokeKind::Inside,
    );
    icon(
        ui.painter(),
        rect.left_center() + vec2(16.0, 0.0),
        16.0,
        tint,
        icon_kind,
    );
    label(
        ui.painter(),
        rect.left_center() + vec2(30.0, 0.0),
        Align2::LEFT_CENTER,
        title,
        13.0,
        tint,
    );
    focus_outline(ui.painter(), rect, &response);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), title)
    });
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(action)
}

impl Workbench {
    pub(super) fn toolbar(
        &mut self,
        ui: &mut Ui,
        definition: Option<DefinitionControls>,
    ) -> Option<DefinitionAction> {
        let editable = self.module_view().is_none();
        let width = ui.available_width();
        #[cfg(target_os = "macos")]
        let width = width - WINDOW_CONTROLS_GUTTER;
        let compact = width < 1160.0;
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            #[cfg(target_os = "macos")]
            {
                let (_, drag) = ui.allocate_exact_size(
                    vec2(WINDOW_CONTROLS_GUTTER, TOOLBAR_BUTTON_HEIGHT),
                    Sense::drag(),
                );
                if drag.drag_started_by(PointerButton::Primary) {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
            }
            if compact {
                ui.spacing_mut().item_spacing.x = 4.0;
            }
            self.file_menu(ui);
            divider(ui);
            let title_width = if compact { 104.0 } else { 148.0 };
            let definition_action = if let Some(definition) = definition {
                ui.allocate_ui_with_layout(
                    vec2(title_width, TOOLBAR_BUTTON_HEIGHT),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_min_width(title_width);
                        self.definition_toolbar(ui, compact, definition)
                    },
                )
                .inner
            } else {
                self.document_title(ui, title_width);
                None
            };
            divider(ui);
            for (tool, symbol, title, width, tip) in [
                (
                    Tool::Select,
                    Icon::Arrow,
                    "Select",
                    79.0,
                    "Select or move items. Drag empty space to select a region (V)",
                ),
                (
                    Tool::Wire,
                    Icon::Wire,
                    "Wire",
                    68.0,
                    "Draw wires and connect pins (W)",
                ),
                (Tool::Pan, Icon::Hand, "Pan", 63.0, "Pan the canvas (H)"),
            ] {
                if toolbar_button(
                    ui,
                    symbol,
                    if compact { "" } else { title },
                    if compact { 30.0 } else { width },
                    self.tool == tool,
                    editable || tool != Tool::Wire,
                    tip,
                )
                .clicked()
                {
                    self.change_tool(tool);
                }
            }
            divider(ui);
            if toolbar_button(
                ui,
                Icon::Undo,
                "",
                32.0,
                false,
                self.history.can_undo(),
                "Undo last edit",
            )
            .clicked()
            {
                self.undo(false);
            }
            if toolbar_button(
                ui,
                Icon::Redo,
                "",
                32.0,
                false,
                self.history.can_redo(),
                "Redo last edit",
            )
            .clicked()
            {
                self.undo(true);
            }
            divider(ui);
            if toolbar_button(
                ui,
                Icon::Rotate,
                "",
                32.0,
                false,
                editable && (self.has_selection() || matches!(self.tool, Tool::Place(_))),
                "Rotate part (R · Shift+R reverses)",
            )
            .clicked()
            {
                self.rotate(false);
            }
            if toolbar_button(
                ui,
                Icon::Delete,
                "",
                32.0,
                false,
                editable && self.has_selection(),
                "Delete selection",
            )
            .clicked()
            {
                self.delete();
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let analog = self.circuit.analog.is_some();
                if toolbar_button(
                    ui,
                    Icon::Step,
                    "",
                    32.0,
                    false,
                    true,
                    if analog {
                        "Pause and advance one time step (.)"
                    } else {
                        "Pause and advance all clocks by one edge (.)"
                    },
                )
                .clicked()
                {
                    self.step();
                }
                if run_button(ui, self.running).clicked() {
                    self.toggle_run();
                    ui.ctx().request_repaint();
                }
                if toolbar_button(
                    ui,
                    Icon::Reset,
                    "",
                    32.0,
                    false,
                    true,
                    if analog {
                        "Reset simulated time and stored charge"
                    } else {
                        "Reset inputs, clocks and memory"
                    },
                )
                .clicked()
                {
                    self.rebuild(false, None);
                }
                self.solver_button(ui, editable);
                divider(ui);
                let concise = compact || ui.available_width() < 96.0;
                if toolbar_button(
                    ui,
                    Icon::Scope,
                    if concise { "" } else { "Scope" },
                    if concise { 32.0 } else { 86.0 },
                    self.analysis == Some(Analysis::Timing),
                    editable,
                    "Open the signal scope (F6)",
                )
                .clicked()
                {
                    self.set_analysis(Analysis::Timing);
                }
                let compact_table = compact || ui.available_width() < 109.0;
                if !analog
                    && toolbar_button(
                        ui,
                        Icon::Table,
                        if compact_table { "" } else { "Truth table" },
                        if compact_table { 32.0 } else { 109.0 },
                        self.analysis == Some(Analysis::Truth),
                        true,
                        "Generate a truth table (F9)",
                    )
                    .clicked()
                {
                    self.set_analysis(Analysis::Truth);
                }
            });
            definition_action
        })
        .inner
    }

    fn definition_toolbar(
        &self,
        ui: &mut Ui,
        compact: bool,
        definition: DefinitionControls,
    ) -> Option<DefinitionAction> {
        let dirty = self.dirty();
        let (label, tip) = match definition {
            DefinitionControls::Apply => ("Apply", "Apply changes to the shared definition"),
            DefinitionControls::Save => ("Save", "Save the subcircuit document"),
        };
        let close = toolbar_button(
            ui,
            Icon::Close,
            "Close",
            65.0,
            false,
            true,
            "Close subcircuit editor",
        );
        let apply = styled_bar_button(
            ui,
            Icon::Save,
            if compact { "" } else { label },
            vec2(if compact { 32.0 } else { 65.0 }, TOOLBAR_BUTTON_HEIGHT),
            BarButtonStyle::Warning,
            dirty,
            tip,
        );
        if apply.clicked() {
            Some(DefinitionAction::Apply)
        } else if close.clicked() {
            Some(DefinitionAction::Close)
        } else {
            None
        }
    }

    fn finder_dialog(&mut self, ctx: &Context) {
        let target = self.module_view().cloned();
        let circuit = target
            .as_ref()
            .map_or(&self.circuit, |target| &target.module.circuit);
        let Some(finder) = &mut self.finder else {
            return;
        };
        let mut found = None;
        let response = egui::Modal::new(egui::Id::new("find component")).show(ctx, |ui| {
            ui.set_width(388.0);
            ui.heading("Find component");
            let field = ui.add(
                egui::TextEdit::singleline(&mut finder.query)
                    .hint_text("Search by label or component type")
                    .desired_width(f32::INFINITY),
            );
            if std::mem::take(&mut finder.focus) {
                field.request_focus();
            }
            let matches: Vec<_> = ComponentFinder::matching(&circuit.nodes, &finder.query).collect();
            if matches.is_empty() {
                text(ui, "No matching components.", 12.0, MUTED);
            } else {
                egui::ScrollArea::vertical().max_height(290.0).show_rows(
                    ui,
                    27.0,
                    matches.len(),
                    |ui, rows| {
                        for row in rows {
                            let (index, node) = matches[row];
                            ui.push_id(index, |ui| {
                                let response = ui
                                    .add_sized(
                                        [ui.available_width(), 27.0],
                                        egui::Button::new(node.display_label())
                                            .truncate()
                                            .frame(false),
                                    )
                                    .on_hover_text(format!(
                                        "{} · {}, {}",
                                        node.name(),
                                        node.pos.0,
                                        node.pos.1
                                    ));
                                if response.clicked() {
                                    found = Some(index);
                                }
                            });
                        }
                    },
                );
                if field.lost_focus() && ctx.input(|input| input.key_pressed(Key::Enter)) {
                    found = Some(matches[0].0);
                }
            }
            ui.button("Close").clicked()
        });
        if let Some(index) = found {
            self.finder = None;
            self.center_node(index);
            ctx.request_repaint();
        } else if response.inner || response.should_close() {
            self.finder = None;
        }
    }

    pub(super) fn status(&self, ui: &mut Ui) {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let failed = self.sample.analog.as_ref().is_some_and(|sample| sample.error.is_some());
            let active = self.running && !failed;
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 14.0), Sense::hover());
            ui.painter()
                .circle_filled(dot.center(), 3.7, if active { MINT } else { ORANGE });
            text(
                ui,
                if failed {
                    "Analog solver stopped"
                } else if active {
                    "Simulation running"
                } else {
                    "Simulation paused"
                },
                12.0,
                if active { MINT } else { ORANGE },
            );
            let analog = self.circuit.analog.is_some();
            if active
                && self.rate.hz > 0.0
                && (!analog || self.sample.analog.as_ref().is_some_and(|sample| sample.active))
            {
                ui.label(RichText::new(self.rate.label()).size(12.0).monospace().color(MINT))
                    .on_hover_text(if analog { "Estimated integration steps per second" }
                        else { "Estimated simulation updates per second. Each batch of clock edges or input change counts as one update." });
            }
            divider(ui);
            if let Some(sample) = &self.sample.analog {
                text(ui, format!("Analog  ·  t = {}", format_quantity(sample.time, "s")), 12.0, MUTED);
                if let Some(error) = sample.error {
                    text(ui, error, 12.0, ORANGE);
                } else if let Some(notice) = &self.notice {
                    text(ui, notice, 12.0, ORANGE);
                } else if sample.floating > 0 {
                    text(ui, format!("{} floating reference(s)", sample.floating), 12.0, ORANGE);
                }
            } else if self.sample.signals.hierarchy_truncated {
                text(
                    ui,
                    "This circuit exceeds the simulator’s nested component limit",
                    12.0,
                    ORANGE,
                );
            } else if self.sample.clock_limited {
                text(
                    ui,
                    "Clocks are running below the requested rate",
                    12.0,
                    ORANGE,
                );
            } else if let Some(notice) = &self.notice {
                text(ui, notice, 12.0, ORANGE);
            } else if self.subcircuit_document {
                text(
                    ui,
                    if self.dirty() { "Unapplied changes" } else { "No changes" },
                    12.0,
                    MUTED,
                );
            } else if self.module_view().is_some() {
                text(
                    ui,
                    "Live instance view · Double-click a subcircuit to open it",
                    12.0,
                    MUTED,
                );
            } else {
                let hint = match self.tool {
                    Tool::Select if self.running => self.example.filter(|_| !self.dirty()).map_or(
                        "Click an input to change it  ·  Double-click a subcircuit to open it",
                        Example::hint,
                    ),
                    Tool::Select => "Drag to move components  ·  Double-click a subcircuit to open it",
                    Tool::Wire if self.wire_start.is_some() => {
                        "Click to route  ·  Double-click to end  ·  F to flip the bend"
                    }
                    Tool::Wire => "Click a pin, wire, or grid point to start a connection",
                    Tool::Pan => "Drag the canvas to pan  ·  Scroll to zoom",
                    Tool::Place(Kind::Clock) => "Click the grid to place an automatic clock",
                    Tool::Place(Kind::Subcircuit) => {
                        "Click the grid to place the selected subcircuit"
                    }
                    Tool::Place(kind) => kind.description(),
                };
                text(ui, hint, 12.0, MUTED);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                text(
                    ui,
                    format!(
                        "{} components   ·   {} wire segments",
                        self.visible_circuit().nodes.len(),
                        self.visible_circuit().wires.len()
                    ),
                    12.0,
                    MUTED,
                );
            });
        });
    }
}
