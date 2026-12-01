mod acquisition;
mod decode;
mod measurements;
mod trigger_panel;

use crate::circuit::Signal;
use crate::render::paint::{self, BG, BLUE, BORDER, DIM, Icon, MUTED, ORANGE, TEXT};
use crate::runtime::{
    HISTORY_LENGTH, MAX_HISTORY_LENGTH, SimulationFrame, TraceChannel, TriggerSpec,
};
use crate::widgets::{bar_button_sized, divider, icon_button};
pub(crate) use acquisition::{Edge, Mode, Persistence, Trigger};
use acquisition::{Acquisition, Sweep};
use eframe::egui::{
    self, Align2, FontId, Painter, Pos2, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2,
};
use std::collections::HashSet;
use std::io::{self, Write};
use std::ops::Range;
use std::sync::Arc;

const WHEEL_ZOOM_OCTAVE_POINTS: f32 = 120.0;
const MAX_WHEEL_ZOOM_OCTAVES: f32 = 2.0;

const CHANNEL_VALUE_WIDTH: f32 = 45.0;
const MIN_VISIBLE_SAMPLES: usize = 4;
const MIN_DIGITAL_ROW_HEIGHT: f32 = 27.0;
const MAX_DIGITAL_ROW_HEIGHT: f32 = 80.0;
const HOVER_GUIDE: Stroke = Stroke {
    width: 1.0,
    color: MUTED,
};
pub(crate) const NO_VISIBLE_SIGNALS: &str = "Choose signals in the scope’s More menu to show waveforms.";
pub(crate) const CURSOR_HELP: &str = "Scroll to zoom · drag to pan · double-click to fit\nClick for A · Shift-click for B · Shift-drag to measure";

pub(crate) trait Capture {
    const TITLE: &'static str;
    const SUPPORTS_VCD: bool;
    const BROWSE_SIGNALS: bool = false;
    const DEFAULT_SWEEP: usize;

    fn event_key(&self, index: usize) -> f64;
    fn event_time(&self, index: usize) -> f64;
    fn trigger_value(&self, index: usize, channel: usize) -> Option<f64>;
    fn trigger_unit(&self, channel: usize) -> Option<&'static str>;
    fn capacity(&self) -> usize;
    /// The latest record the simulation worker retained for its trigger.
    fn triggered(&self) -> Option<&crate::runtime::Triggered<Self>>
    where
        Self: Sized;

    fn sample_count(&self) -> usize;
    fn channels(&self) -> impl Iterator<Item = (usize, &str)>;
}

#[derive(Debug, PartialEq)]
pub(crate) enum ScopeAction {
    Close,
    ToggleDock,
    BrowseSignals,
    ExportCsv,
    ExportVcd,
    TraceDepth(usize),
    RemoveDigitalTrace(usize),
}

impl Capture for SimulationFrame {
    const TITLE: &'static str = "Digital scope";
    const SUPPORTS_VCD: bool = true;
    const DEFAULT_SWEEP: usize = 64;

    fn event_key(&self, index: usize) -> f64 {
        (first_update(self) + index as u64) as f64
    }

    fn event_time(&self, index: usize) -> f64 {
        self.trace_times.get(index).copied().unwrap_or(0.0)
    }

    fn trigger_value(&self, index: usize, channel: usize) -> Option<f64> {
        match self.trace.get(index)?.get(channel)? {
            Signal::Bits(value, 1) => Some(*value as f64),
            _ => None,
        }
    }

    fn trigger_unit(&self, channel: usize) -> Option<&'static str> {
        (self.trace_channels.get(channel)?.bits == 1).then_some("")
    }

    fn sample_count(&self) -> usize {
        self.trace.len()
    }

    fn triggered(&self) -> Option<&crate::runtime::Triggered<Self>> {
        self.triggered.as_ref()
    }

    fn capacity(&self) -> usize {
        self.trace_capacity.max(HISTORY_LENGTH)
    }

    fn channels(&self) -> impl Iterator<Item = (usize, &str)> {
        self.trace_channels
            .iter()
            .enumerate()
            .map(|(i, ch)| (i, ch.label.as_str()))
    }
}

impl Capture for crate::runtime::AnalogFrame {
    const TITLE: &'static str = "Analog scope";
    const SUPPORTS_VCD: bool = false;
    const BROWSE_SIGNALS: bool = true;
    const DEFAULT_SWEEP: usize = 1024;

    fn event_key(&self, index: usize) -> f64 {
        self.event_time(index)
    }

    fn event_time(&self, index: usize) -> f64 {
        self.trace[index].time
    }

    fn trigger_value(&self, index: usize, channel: usize) -> Option<f64> {
        self.trace
            .get(index)?
            .values
            .get(channel)
            .copied()
            .flatten()
    }

    fn trigger_unit(&self, channel: usize) -> Option<&'static str> {
        Some(self.trace_channels.get(channel)?.as_ref()?.target.unit())
    }

    fn sample_count(&self) -> usize {
        self.trace.len()
    }

    fn triggered(&self) -> Option<&crate::runtime::Triggered<Self>> {
        self.triggered.as_ref()
    }

    fn capacity(&self) -> usize {
        crate::analog::TRACE_SAMPLES
    }

    fn channels(&self) -> impl Iterator<Item = (usize, &str)> {
        self.trace_channels
            .iter()
            .enumerate()
            .filter_map(|(slot, ch)| Some((slot, ch.as_ref()?.label.as_str())))
    }
}

pub(crate) type TimingView = ScopeView<SimulationFrame>;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ScopeTool {
    #[default]
    None,
    Measure,
    Decode,
}

enum PlotDrag {
    Pan {
        origin_x: f32,
        end: usize,
        width: usize,
    },
    Measure {
        anchor: usize,
    },
}

#[derive(Default)]
pub(crate) struct ScopeView<T> {
    frozen: Option<Arc<T>>,
    visible_samples: Option<usize>,
    end: Option<usize>,
    markers: [Option<usize>; 2],
    hidden: HashSet<usize>,
    acquisition: Acquisition<T>,
    decoder: decode::Decoder,
    decoded: decode::Cache,
    trigger_open: bool,
    digital_axis: AxisMode,
    tool: ScopeTool,
    select_range: bool,
    plot_drag: Option<PlotDrag>,
}

impl<T: Capture> ScopeView<T> {
    /// The edge trigger the simulation worker should evaluate for this view.
    pub(crate) fn worker_trigger(&self) -> Option<TriggerSpec> {
        self.acquisition.worker_trigger()
    }

    pub(crate) fn frame<'a>(&'a self, live: &'a Arc<T>) -> &'a Arc<T> {
        self.frozen
            .as_ref()
            .or_else(|| self.sweep().map(|sweep| &sweep.frame))
            .unwrap_or(live)
    }

    fn sweep(&self) -> Option<&Sweep<T>> {
        self.acquisition.triggered_sweep()
    }

    pub(crate) fn export_range(&self, length: usize) -> Range<usize> {
        self.sweep().map_or(0..length, |sweep| sweep.range.clone())
    }

    pub(crate) fn trigger_index(&self) -> Option<usize> {
        self.sweep().map(|sweep| sweep.edge)
    }

    pub(crate) fn waiting_for_trigger(&self) -> bool {
        self.frozen.is_none()
            && self.sweep().is_none()
            && matches!(self.acquisition.trigger.mode, Mode::Normal | Mode::Single)
    }

    pub(crate) fn trigger(&self) -> Trigger {
        self.acquisition.trigger
    }

    pub(crate) fn set_trigger(&mut self, live: &T, trigger: Trigger, rearm: bool) {
        if trigger == self.acquisition.trigger && !rearm {
            return;
        }
        self.acquisition.trigger = trigger;
        self.follow();
        self.visible_samples = None;
        let arm_after = live
            .sample_count()
            .checked_sub(1)
            .filter(|_| trigger.mode == Mode::Single)
            .map(|index| live.event_key(index));
        self.acquisition.reset(arm_after);
    }

    pub(crate) fn persistence(&self) -> Persistence {
        self.acquisition.persistence
    }

    pub(crate) fn set_persistence(&mut self, mode: Persistence, clear: bool) {
        if mode != self.acquisition.persistence || clear {
            self.acquisition.persistence = mode;
            self.acquisition.clear_persistence();
        }
    }

    pub(crate) fn is_frozen(&self) -> bool {
        self.frozen.is_some()
    }

    pub(crate) fn set_frozen(&mut self, live: &Arc<T>, frozen: bool) {
        if frozen == self.is_frozen() {
            return;
        }
        if frozen {
            self.frozen = Some(Arc::clone(self.frame(live)));
        } else {
            self.follow();
        }
    }

    // O(R) time and O(1) scratch for R samples across the current frames.
    pub(crate) fn update_capture(&mut self, live: &Arc<T>, now: f64) {
        if self.is_frozen() {
            self.acquisition.expire_persistence(now);
        } else {
            self.acquisition.advance(live, now, self.visible_samples);
        }
    }

    pub(crate) fn past_sweeps(&self, now: f64) -> impl Iterator<Item = (&Sweep<T>, f32)> + Clone {
        self.acquisition.past_sweeps(now)
    }

    pub(crate) fn persistence_anchor(&self, range: &Range<usize>) -> usize {
        self.trigger_index().unwrap_or_else(|| {
            if self.acquisition.trigger.mode == Mode::Live {
                range.end - 1
            } else {
                // Auto mode can be rolling while completed triggered records still glow.
                range.start + (range.len() - 1) * self.acquisition.trigger.pretrigger / 100
            }
        })
    }

    pub(crate) fn channels_changed(&mut self) {
        self.follow();
        self.acquisition.reset(None);
    }

    pub(crate) fn maintain_history_depth(&mut self, capacity: usize) {
        self.acquisition.trigger.samples = self.acquisition.trigger.samples.min(capacity);
        self.channels_changed();
    }

    pub(crate) fn visible_range(&self, length: usize) -> Range<usize> {
        let sweep = self.sweep();
        let width = self
            .visible_samples
            .unwrap_or_else(|| sweep.map_or(length, |s| s.range.len()))
            .min(length);
        let end = self
            .end
            .unwrap_or_else(|| {
                sweep.map_or(length, |s| {
                    let before = width * self.acquisition.trigger.pretrigger / 100;
                    s.edge + width - before
                })
            })
            .clamp(width, length);
        end - width..end
    }

    fn freeze(&mut self, frame: &Arc<T>) {
        if self.frozen.is_none() {
            self.frozen = Some(Arc::clone(frame));
        }
    }

    pub(crate) fn follow(&mut self) {
        self.frozen = None;
        self.end = None;
        self.markers = [None; 2];
        self.select_range = false;
        self.plot_drag = None;
    }

    pub(crate) fn move_window(&mut self, frame: &Arc<T>, by: isize) {
        let length = frame.sample_count();
        let range = self.visible_range(length);
        let end = range
            .end
            .saturating_add_signed(by)
            .clamp(range.len(), length);
        if end != range.end {
            self.freeze(frame);
            self.end = Some(end);
        }
    }

    pub(crate) fn zoom(&mut self, length: usize, inward: bool) {
        let before = self.visible_range(length);
        let width = if inward {
            before.len().div_ceil(2).max(MIN_VISIBLE_SAMPLES)
        } else {
            before.len() * 2
        }
        .min(length);
        if self.frozen.is_some() {
            let anchor = self.markers[0]
                .filter(|marker| before.contains(marker))
                .unwrap_or(before.start + before.len() / 2);
            self.end = Some((anchor + width.div_ceil(2)).clamp(width, length));
        }
        self.visible_samples = (self.sweep().is_some() || width < length).then_some(width);
    }

    fn zoom_at(&mut self, frame: &Arc<T>, anchor: usize, fraction: f32, factor: f32) {
        let length = frame.sample_count();
        let before = self.visible_range(length);
        let width = ((before.len() as f32 / factor).round() as usize)
            .clamp(MIN_VISIBLE_SAMPLES.min(length), length);
        if width != before.len() {
            self.freeze(frame);
            let offset = (fraction * width.saturating_sub(1) as f32).round() as usize;
            let start = anchor.saturating_sub(offset).min(length - width);
            self.end = Some(start + width);
            self.visible_samples = Some(width);
        }
    }

    fn tool_button(&mut self, ui: &mut Ui, tool: ScopeTool, compact: bool) {
        let (icon, label, width, hint) = match tool {
            ScopeTool::Measure => (
                Icon::Ruler,
                "Measure",
                86.0,
                "Measure the visible window or the A–B range",
            ),
            ScopeTool::Decode => (Icon::Table, "Decode", 82.0, "Decode UART, I²C, or SPI"),
            ScopeTool::None => return,
        };
        if scope_button(ui, icon, label, width, compact, self.tool == tool, hint).clicked() {
            self.tool = if self.tool == tool {
                ScopeTool::None
            } else {
                tool
            };
            self.select_range = false;
        }
    }

    /// Open the measurement panel.
    pub(crate) fn show_measurements(&mut self) {
        self.tool = ScopeTool::Measure;
    }

    pub(crate) fn measurement_panel(&mut self, ui: &mut Ui, live: &Arc<T>) {
        if self.tool != ScopeTool::Measure || ui.available_width() < 320.0 {
            return;
        }
        let frame = Arc::clone(self.frame(live));
        self.inspection_panel(ui, |scope, ui| {
            ui.horizontal(|ui| {
                crate::widgets::section(ui, "MEASUREMENTS");
                // A framed button at the right edge, apart from the title.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let button = egui::Button::new("Select range").selected(scope.select_range);
                    if ui
                        .add(button)
                        .on_hover_text("Drag across the waveform to place both cursors")
                        .clicked()
                    {
                        scope.select_range = !scope.select_range;
                        ui.ctx().request_repaint();
                    }
                });
            });
            let caption = if scope.select_range {
                "Drag across the waveform".to_owned()
            } else if let [Some(a), Some(b)] = scope.markers {
                let elapsed = (frame.event_time(a) - frame.event_time(b)).abs();
                format!("A–B · {}", crate::analog::format_quantity(elapsed, "s"))
            } else {
                "Visible window".to_owned()
            };
            let range = scope.measurement_range(frame.sample_count());
            let count = range.len();
            let unit = if count == 1 { "sample" } else { "samples" };
            crate::widgets::text(ui, format!("{caption} · {count} {unit}"), 11.5, MUTED);
            if scope.waiting_for_trigger() {
                ui.label("Waiting for a complete sweep.");
            } else {
                measurements::show(ui, frame.as_ref(), range, |column| scope.is_visible(column));
            }
        });
    }

    fn measurement_range(&self, length: usize) -> Range<usize> {
        self.cursor_range(length)
            .unwrap_or_else(|| self.visible_range(length))
    }

    pub(crate) fn cursor_range(&self, length: usize) -> Option<Range<usize>> {
        if let [Some(a), Some(b)] = self.markers
            && a.max(b) < length
        {
            Some(a.min(b)..a.max(b) + 1)
        } else {
            None
        }
    }

    fn inspection_panel(&mut self, ui: &mut Ui, body: impl FnOnce(&mut Self, &mut Ui)) {
        let width = (ui.available_width() * 0.33).clamp(195.0, 300.0);
        egui::Panel::right(ui.id().with("scope tools"))
            .exact_size(width)
            .resizable(false)
            .frame(crate::widgets::panel_frame(BG, 10, 8))
            .show(ui, |ui| {
                body(self, ui);
            });
    }

    pub(crate) fn toolbar(
        &mut self,
        ui: &mut Ui,
        live: &Arc<T>,
        expanded: &mut bool,
        floating: bool,
    ) -> Option<ScopeAction> {
        let mut action = None;
        let now = ui.input(|input| input.time);
        self.update_capture(live, now);
        let frozen = self.is_frozen();
        if let Some(delay) = self.acquisition.repaint_after(now, frozen) {
            ui.ctx().request_repaint_after(delay);
        }
        ui.spacing_mut().item_spacing.y = 3.0;
        let capture_controls = |scope: &mut Self, ui: &mut Ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.label(egui::RichText::new(T::TITLE).size(13.0).strong());
            let (status, color) = if scope.frozen.is_some() {
                ("Frozen", ORANGE)
            } else if scope.sweep().is_some() {
                ("Triggered", paint::MINT)
            } else if scope.waiting_for_trigger() {
                ("Armed", ORANGE)
            } else {
                ("Live", paint::MINT)
            };
            ui.add_space(4.0);
            ui.label(egui::RichText::new(status).size(11.5).color(color));
            divider(ui);
            scope.capture_controls(ui, live);
        };
        let mut tools = |ui: &mut Ui, scope_view: &mut Self| {
            scope_view.toolbar_tools(ui, live, expanded, floating, &mut action);
        };
        if ui.available_width() < 440.0 {
            ui.horizontal(|ui| capture_controls(self, ui));
            tools(ui, self);
        } else {
            ui.horizontal(|ui| {
                capture_controls(self, ui);
                tools(ui, self);
            });
        }
        action
    }

    fn toolbar_tools(
        &mut self,
        ui: &mut Ui,
        live: &Arc<T>,
        expanded: &mut bool,
        floating: bool,
        action: &mut Option<ScopeAction>,
    ) {
        let labeled_width = if T::BROWSE_SIGNALS { 290.0 } else { 265.0 };
        let compact = ui.available_width() < labeled_width;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if !floating && icon_button(ui, Icon::Close, false, true, "Hide scope").clicked() {
                *action = Some(ScopeAction::Close);
            }
            let options = icon_button(
                ui,
                Icon::More,
                self.trigger_open,
                true,
                "More scope actions",
            );
            self.toolbar_menu(ui, live, expanded, floating, action, &options);
            let (icon, hint) = if floating {
                (Icon::Dock, "Dock the scope")
            } else {
                (Icon::Undock, "Undock the scope into a separate window")
            };
            if icon_button(ui, icon, false, true, hint).clicked() {
                *action = Some(ScopeAction::ToggleDock);
            }
            divider(ui);
            if T::SUPPORTS_VCD {
                self.tool_button(ui, ScopeTool::Decode, compact);
            }
            self.tool_button(ui, ScopeTool::Measure, compact);
            if T::BROWSE_SIGNALS
                && scope_button(
                    ui,
                    Icon::Plus,
                    "Add signal…",
                    105.0,
                    compact,
                    false,
                    "Browse voltages and currents",
                )
                .clicked()
            {
                *action = Some(ScopeAction::BrowseSignals);
            }
        });
    }

    fn toolbar_menu(
        &mut self,
        ui: &Ui,
        live: &Arc<T>,
        expanded: &mut bool,
        floating: bool,
        action: &mut Option<ScopeAction>,
        options: &egui::Response,
    ) {
        let capture = Arc::clone(self.frame(live));
        let length = capture.sample_count();
        let range = self.visible_range(length);
        egui::Popup::menu(options).width(205.0).show(|ui| {
            ui.spacing_mut().interact_size.y = 20.0;
            ui.spacing_mut().item_spacing.y = 2.0;
            if ui.button("Trigger settings…").clicked() {
                self.trigger_open = true;
                ui.close();
            }
            ui.menu_button("Signals", |ui| self.signal_picker(ui, capture.channels()));
            ui.menu_button("Persistence", |ui| self.persistence_settings(ui));
            if T::SUPPORTS_VCD {
                ui.menu_button("History depth", |ui| {
                    for depth in [HISTORY_LENGTH, 256, 512, 1024, MAX_HISTORY_LENGTH] {
                        if ui
                            .selectable_label(live.capacity() == depth, format!("{depth} updates"))
                            .clicked()
                        {
                            *action = Some(ScopeAction::TraceDepth(depth));
                            ui.close();
                        }
                    }
                });
                ui.menu_button("Horizontal axis", |ui| {
                    for (mode, name) in [
                        (AxisMode::Auto, "Automatic"),
                        (AxisMode::Time, "Simulation time"),
                        (AxisMode::Updates, "Updates"),
                    ] {
                        if ui.selectable_label(self.digital_axis() == mode, name).clicked() {
                            self.set_digital_axis(mode);
                        }
                    }
                });
            }
            ui.separator();
            let can_export = length > 0 && !self.waiting_for_trigger();
            if ui
                .add_enabled(can_export, egui::Button::new("Export CSV…"))
                .clicked()
            {
                *action = Some(ScopeAction::ExportCsv);
                ui.close();
            }
            if T::SUPPORTS_VCD
                && ui
                    .add_enabled(can_export, egui::Button::new("Export VCD…"))
                    .clicked()
            {
                *action = Some(ScopeAction::ExportVcd);
                ui.close();
            }
            ui.separator();
            let shift = (range.len() / 2).max(1) as isize;
            for (label, enabled, delta) in [
                ("Pan earlier", range.start > 0, -shift),
                ("Pan later", range.end < length, shift),
            ] {
                if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                    self.move_window(&capture, delta);
                    ui.close();
                }
            }
            if floating {
                if ui.button("Hide scope").clicked() {
                    *action = Some(ScopeAction::Close);
                    ui.close();
                }
            } else {
                let label = if *expanded {
                    "Restore dock height"
                } else {
                    "Expand dock"
                };
                if ui.button(label).clicked() {
                    *expanded = !*expanded;
                    ui.close();
                }
            }
        });
        if matches!(action, Some(ScopeAction::Close)) {
            self.trigger_open = false;
        }
        if self.trigger_open {
            self.trigger_settings(ui, live, options.rect);
        }
    }

    fn trigger_settings(&mut self, ui: &Ui, live: &Arc<T>, anchor: Rect) {
        let previous = self.trigger();
        let mut trigger = previous;
        let armed = self.acquisition.latest.is_none();
        let rearm = trigger_panel::show(
            ui.ctx(),
            ui.id().with("trigger settings"),
            anchor,
            &mut self.trigger_open,
            &mut trigger,
            live.as_ref(),
            armed,
        );
        if trigger != previous || rearm {
            self.set_trigger(live.as_ref(), trigger, rearm);
            ui.ctx().request_repaint();
        }
    }

    fn persistence_settings(&mut self, ui: &mut Ui) {
        ui.label("Keep earlier waveforms visible.");
        let previous = self.persistence();
        let mut persistence = previous;
        for (mode, label) in [
            (Persistence::Off, "Off"),
            (Persistence::Fade, "Fade over 750 ms"),
            (Persistence::Hold, "Hold last six"),
        ] {
            ui.selectable_value(&mut persistence, mode, label);
        }
        let clear = ui.button("Clear persistence").clicked();
        if persistence != previous || clear {
            self.set_persistence(persistence, clear);
            ui.ctx().request_repaint();
        }
    }

    fn capture_controls(&mut self, ui: &mut Ui, live: &Arc<T>) {
        let length = self.frame(live).sample_count();
        let frozen = self.is_frozen();
        let (icon, hint) = if frozen {
            (Icon::Play, "Go live and follow new samples")
        } else {
            (
                Icon::Pause,
                "Freeze this capture while simulation continues",
            )
        };
        if icon_button(ui, icon, frozen, length > 0, hint).clicked() {
            self.set_frozen(live, !frozen);
        }
        let length = self.frame(live).sample_count();
        let range = self.visible_range(length);
        if icon_button(
            ui,
            Icon::Minus,
            false,
            range.len() < length,
            "Zoom out on the waveform",
        )
        .clicked()
        {
            self.zoom(length, false);
        }
        if icon_button(
            ui,
            Icon::Plus,
            false,
            range.len() > MIN_VISIBLE_SAMPLES,
            "Zoom in on the waveform",
        )
        .clicked()
        {
            self.zoom(length, true);
        }
        if icon_button(
            ui,
            Icon::Fit,
            false,
            range.len() < length,
            "Fit the full capture",
        )
        .clicked()
        {
            self.fit_capture(length);
        }
    }

    pub(crate) fn fit_capture(&mut self, length: usize) {
        self.visible_samples = self.sweep().is_some().then_some(length);
        self.end = None;
    }

    pub(crate) fn is_visible(&self, column: usize) -> bool {
        !self.hidden.contains(&column)
    }

    pub(crate) fn set_signal_visibility(&mut self, column: usize, visible: bool) {
        if visible {
            self.hidden.remove(&column);
        } else {
            self.hidden.insert(column);
        }
    }

    pub(crate) fn digital_axis(&self) -> AxisMode {
        self.digital_axis
    }

    pub(crate) fn set_digital_axis(&mut self, mode: AxisMode) {
        self.digital_axis = mode;
    }

    fn signal_picker<'a>(&mut self, ui: &mut Ui, channels: impl Iterator<Item = (usize, &'a str)>) {
        if ui.button("Show all signals").clicked() {
            self.hidden.clear();
        }
        ui.separator();
        let channels: Vec<_> = channels.collect();
        egui::ScrollArea::vertical().max_height(250.0).show_rows(
            ui,
            25.0,
            channels.len(),
            |ui, rows| {
                for row in rows {
                    let (column, label) = channels[row];
                    let mut visible = self.is_visible(column);
                    if ui.checkbox(&mut visible, label).changed() {
                        self.set_signal_visibility(column, visible);
                    }
                }
            },
        );
    }

    pub(crate) fn cursor_area(
        &mut self,
        ui: &Ui,
        frame: &Arc<T>,
        rect: Rect,
        id: egui::Id,
        sample_at: impl Fn(Pos2) -> usize,
    ) -> egui::Response {
        use egui::PointerButton::Primary;
        let response = ui.interact(rect, id, Sense::click_and_drag());
        let length = frame.sample_count();
        let range = self.visible_range(length);
        if range.is_empty() || rect.width() <= 0.0 {
            return response;
        }
        if response.drag_started_by(Primary) {
            let (shift, origin) =
                ui.input(|input| (input.modifiers.shift, input.pointer.press_origin()));
            let origin = origin.or(response.interact_pointer_pos());
            self.plot_drag = Some(if std::mem::take(&mut self.select_range) || shift {
                let anchor = origin.map_or(range.start, &sample_at);
                self.place_marker(frame, 0, anchor);
                self.place_marker(frame, 1, anchor);
                PlotDrag::Measure { anchor }
            } else {
                PlotDrag::Pan {
                    origin_x: origin.map_or(rect.center().x, |pos| pos.x),
                    end: range.end,
                    width: range.len(),
                }
            });
        }
        if response.dragged_by(Primary) || response.drag_stopped_by(Primary) {
            match self.plot_drag {
                Some(PlotDrag::Pan {
                    origin_x,
                    end,
                    width,
                }) => {
                    if let Some(pos) = response.interact_pointer_pos() {
                        let shift =
                            ((origin_x - pos.x) * width as f32 / rect.width()).round() as isize;
                        let target = end.saturating_add_signed(shift).clamp(width, length);
                        if target != range.end {
                            self.freeze(frame);
                            self.end = Some(target);
                        }
                    }
                }
                Some(PlotDrag::Measure { anchor }) => {
                    if let Some(pos) = response.interact_pointer_pos() {
                        self.place_marker(frame, 0, anchor);
                        self.place_marker(frame, 1, sample_at(pos));
                    }
                    if response.drag_stopped_by(Primary) {
                        self.tool = ScopeTool::Measure;
                    }
                }
                None => {}
            }
            if response.drag_stopped_by(Primary) {
                self.plot_drag = None;
            }
            ui.ctx().request_repaint();
        }
        if self.select_range || matches!(self.plot_drag, Some(PlotDrag::Measure { .. })) {
            if response.hovered() || response.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
        } else if response.dragged_by(Primary) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if response.hovered()
            && !response.dragged()
            && let Some(pos) = response.hover_pos()
        {
            let (scroll, pinch, pan) = ui.input(|input| {
                (
                    input.smooth_scroll_delta,
                    input.zoom_delta(),
                    input.modifiers.shift,
                )
            });
            if pinch != 1.0 || scroll != Vec2::ZERO {
                let fraction = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                if pinch != 1.0 {
                    self.zoom_at(frame, sample_at(pos), fraction, pinch);
                } else if scroll.x.abs() > scroll.y.abs() || pan {
                    let delta = if scroll.x.abs() > scroll.y.abs() {
                        scroll.x
                    } else {
                        scroll.y
                    };
                    let shift = (-delta * range.len() as f32 / rect.width()).round() as isize;
                    self.move_window(frame, shift);
                } else {
                    self.zoom_at(
                        frame,
                        sample_at(pos),
                        fraction,
                        (scroll.y / WHEEL_ZOOM_OCTAVE_POINTS)
                            .clamp(-MAX_WHEEL_ZOOM_OCTAVES, MAX_WHEEL_ZOOM_OCTAVES)
                            .exp2(),
                    );
                }
                ui.input_mut(|input| input.smooth_scroll_delta = Vec2::ZERO);
                ui.ctx().request_repaint();
            }
        }
        if response.double_clicked_by(Primary) {
            self.fit_capture(length);
            ui.ctx().request_repaint();
            return response;
        }
        if let Some(pos) = response
            .interact_pointer_pos()
            .filter(|_| response.clicked())
        {
            let marker = usize::from(ui.input(|input| input.modifiers.shift));
            self.place_marker(frame, marker, sample_at(pos));
            ui.ctx().request_repaint();
        }
        response
    }

    pub(crate) fn markers(&self) -> [Option<usize>; 2] {
        self.markers
    }

    pub(crate) fn place_marker(&mut self, frame: &Arc<T>, marker: usize, sample: usize) {
        self.freeze(frame);
        self.markers[marker] = Some(sample);
    }

    pub(crate) fn clear_markers(&mut self) {
        self.markers = [None; 2];
    }
}

pub(crate) fn paint_cursors(
    painter: &Painter,
    plot: Rect,
    range: &Range<usize>,
    markers: [Option<usize>; 2],
    x: impl Fn(usize) -> f32,
    badges: bool,
) {
    if let [Some(a), Some(b)] = markers
        && !range.is_empty()
        && a.min(b) < range.end
        && a.max(b) >= range.start
    {
        let left = if a.min(b) < range.start {
            plot.left()
        } else {
            x(a.min(b))
        };
        let right = if a.max(b) >= range.end {
            plot.right()
        } else {
            x(a.max(b))
        };
        painter.rect_filled(
            Rect::from_min_max(pos2(left, plot.top()), pos2(right, plot.bottom())).intersect(plot),
            0.0,
            BLUE.gamma_multiply(0.13),
        );
    }
    for ((name, color), marker) in [("A", ORANGE), ("B", BLUE)].into_iter().zip(markers) {
        if let Some(marker) = marker.filter(|marker| range.contains(marker)) {
            let x = x(marker);
            if badges {
                let badge = Rect::from_center_size(pos2(x, plot.center().y), vec2(14.0, 15.0));
                painter.rect_filled(badge, 3.0, color);
                paint::mono(
                    painter,
                    badge.center(),
                    Align2::CENTER_CENTER,
                    name,
                    10.0,
                    BG,
                );
            } else {
                painter.vline(x, plot.y_range(), Stroke::new(1.25, color));
            }
        }
    }
}

impl TimingView {
    /// Drops one channel from the view after the worker removed it: hidden
    /// flags, the decoder and the trigger follow the surviving channels. A
    /// trigger armed on the removed channel is disarmed, and a decoder that
    /// needed it turns off. The retained sweep is cleared with the channel
    /// set because its frame still lists the removed channel. The worker
    /// can supply the surviving trigger's remapped record.
    pub(crate) fn remove_channel(&mut self, column: usize) {
        self.hidden = self
            .hidden
            .iter()
            .filter_map(|&hidden| {
                if hidden == column {
                    None
                } else if hidden > column {
                    Some(hidden - 1)
                } else {
                    Some(hidden)
                }
            })
            .collect();
        self.decoder.remove_channel(column);
        if self.acquisition.trigger.channel == column {
            self.acquisition.trigger.mode = Mode::Live;
        } else if self.acquisition.trigger.channel > column {
            self.acquisition.trigger.channel -= 1;
        }
        self.follow();
        self.acquisition.clear_channel_capture();
    }

    pub(crate) fn tools_panel(&mut self, ui: &mut Ui, live: &Arc<SimulationFrame>) {
        if self.tool != ScopeTool::Decode {
            self.measurement_panel(ui, live);
        } else if ui.available_width() >= 320.0 {
            let frame = Arc::clone(self.frame(live));
            let range = self.visible_range(frame.sample_count());
            let origin = self
                .trigger_index()
                .map_or(0.0, |index| frame.event_time(index));
            self.inspection_panel(ui, |scope, ui| {
                ui.strong("Protocol analysis");
                decode::protocol_picker(ui, &mut scope.decoder);
                if scope.decoder.enabled() {
                    egui::CollapsingHeader::new("Analyzer settings")
                        .default_open(true)
                        .show(ui, |ui| {
                            let channels = frame
                                .channels()
                                .filter(|(column, _)| frame.trigger_unit(*column).is_some());
                            decode::settings(ui, &mut scope.decoder, channels);
                        });
                }
                ui.separator();
                if let Some(index) = decode::events_panel(
                    ui,
                    &frame,
                    &range,
                    origin,
                    scope.decoder,
                    &mut scope.decoded,
                ) {
                    scope.freeze(&frame);
                    scope.markers = [Some(index), None];
                    ui.ctx().request_repaint();
                }
            });
        }
    }

    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        live: &Arc<SimulationFrame>,
    ) -> Option<ScopeAction> {
        if self.waiting_for_trigger() {
            ui.label("Waiting for a trigger and a complete sweep…");
            return None;
        }
        let frame = Arc::clone(self.frame(live));
        let range = self.visible_range(frame.trace.len());
        let channels = &frame.trace_channels;
        if range.is_empty() || channels.is_empty() {
            ui.label(if channels.is_empty() {
                "Add a signal source, output, or stateful component to record a waveform."
            } else {
                "Waiting for simulation updates…"
            });
            return None;
        }
        let first = first_update(&frame);
        let trigger_index = self.trigger_index();
        let persistence_anchor = self.persistence_anchor(&range);
        let now = ui.input(|input| input.time);
        let trigger_time = trigger_index.map(|index| frame.event_time(index));
        let use_time = match self.digital_axis {
            AxisMode::Auto => trigger_index.is_some() || self.decoder.enabled(),
            AxisMode::Time => true,
            AxisMode::Updates => false,
        };
        let mut axis_scale = DigitalAxis::new(&frame, &range, use_time);
        if axis_scale.time.is_some()
            && self.visible_samples.is_none()
            && self.end.is_none()
            && let (Some(trigger), Some(span)) = (trigger_time, self.acquisition.digital_time_span)
        {
            let fraction = self.acquisition.trigger.pretrigger as f64 * 0.01;
            axis_scale.time =
                Some((trigger - span * fraction)..=(trigger + span * (1.0 - fraction)));
        }
        decode::show(
            ui,
            &frame,
            &axis_scale,
            trigger_time,
            self.decoder,
            &mut self.decoded,
        );

        // Reserve the same scrollbar space on the fixed ruler and waveform rows.
        let width = ui.available_width();
        let (ruler, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
        let axis = waveform_rect(ruler);
        let ruler_response = self
            .cursor_area(ui, &frame, axis, ui.id().with("scope ruler"), |pos| {
                axis_scale.index_at(axis, pos)
            })
            .on_hover_text(CURSOR_HELP);
        let cursor_label = |name, index| format!("{name} #{}", first + index as u64);
        let [a, b] = self.markers;
        let measurement = match (a, b) {
            (Some(a), Some(b)) => Some((
                if axis_scale.time.is_some() {
                    format!(
                        "Δ {}",
                        crate::analog::format_quantity(
                            (frame.event_time(a) - frame.event_time(b)).abs(),
                            "s"
                        )
                    )
                } else {
                    format!("Δ {} updates", a.abs_diff(b))
                },
                format!("{} · {}", cursor_label("A", a), cursor_label("B", b)),
            )),
            (Some(a), None) => Some((cursor_label("A", a), CURSOR_HELP.to_owned())),
            (None, Some(b)) => Some((cursor_label("B", b), CURSOR_HELP.to_owned())),
            (None, None) => None,
        };
        if let Some((caption, details)) = measurement {
            let clear_left = axis.left() - 56.0;
            ui.place(
                Rect::from_min_max(ruler.min, pos2(clear_left - 6.0, ruler.bottom())),
                egui::Label::new(egui::RichText::new(caption).color(MUTED).size(11.5))
                    .truncate()
                    .halign(egui::Align::Min),
            )
            .on_hover_text(details);
            let clear = Rect::from_min_max(
                pos2(clear_left, ruler.top()),
                pos2(axis.left() - 8.0, ruler.bottom()),
            );
            if ui
                .place(clear, egui::Button::new("Clear").small())
                .on_hover_text("Clear both cursors")
                .clicked()
            {
                self.clear_markers();
            }
        }
        let ruler_label = |x, label: &str| {
            paint::mono(
                ui.painter(),
                pos2(x + 2.0, axis.center().y),
                Align2::LEFT_CENTER,
                label,
                10.5,
                MUTED,
            )
        };
        let mut grid = Vec::new();
        if let Some(time) = &axis_scale.time {
            let origin = trigger_time.unwrap_or(0.0);
            let divisions = (axis.width() / 85.0).floor().max(1.0);
            let mut labeled = false;
            for tick in time_ticks((time.start() - origin)..=(time.end() - origin), divisions) {
                let x = axis_scale.time_x(axis, tick + origin);
                grid.push(x);
                if x + 55.0 > axis.right() {
                    continue;
                }
                labeled = true;
                ruler_label(x, &crate::analog::format_quantity(tick, "s"));
            }
            if !labeled {
                ruler_label(
                    axis.left(),
                    &crate::analog::format_quantity(time.start() - origin, "s"),
                );
            }
        } else {
            let dx = axis.width() / range.len() as f32;
            let labels_every = (62.0 / dx).ceil().max(1.0) as usize;
            let stride = labels_every as u64;
            let origin = trigger_index.map_or(0, |index| first + index as u64);
            let phase = (stride + (first + range.start as u64) % stride - origin % stride) % stride;
            let first_tick = range.start + ((stride - phase) % stride) as usize;
            for index in (first_tick..range.end).step_by(labels_every) {
                let x = axis_scale.x(axis, index);
                grid.push(x);
                if x + 32.0 <= axis.right() || index == first_tick {
                    let label = trigger_index.map_or_else(
                        || format!("#{}", first + index as u64),
                        |trigger| format!("{:+}", index as isize - trigger as isize),
                    );
                    ruler_label(x, &label);
                }
            }
        }
        let ruler_painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(axis));
        for &x in &grid {
            ruler_painter.vline(
                x,
                axis.bottom() - 4.0..=axis.bottom(),
                Stroke::new(1.0, BORDER),
            );
        }
        if let Some(index) = trigger_index.filter(|index| range.contains(index)) {
            paint_trigger_badge(ui.painter(), axis, axis_scale.x(axis, index));
        }
        paint_cursors(
            ui.painter(),
            axis,
            &range,
            self.markers(),
            |index| axis_scale.cursor_x(axis, index),
            true,
        );
        let columns: Vec<_> = (0..channels.len())
            .filter(|&column| self.is_visible(column))
            .collect();
        if columns.is_empty() {
            ui.label(NO_VISIBLE_SIGNALS);
            return None;
        }
        let row_gap = ui.spacing().item_spacing.y;
        let row_height = (ui.available_height() / columns.len() as f32 - row_gap)
            .clamp(MIN_DIGITAL_ROW_HEIGHT, MAX_DIGITAL_ROW_HEIGHT);
        let rows_height = (row_height + row_gap) * columns.len() as f32 - row_gap;
        let waveform_area = waveform_rect(Rect::from_min_size(
            ui.cursor().min,
            vec2(width, rows_height.min(ui.available_height())),
        ));
        let hover_x = ruler_response
            .hover_pos()
            .or_else(|| {
                ui.rect_contains_pointer(waveform_area.intersect(ui.clip_rect()))
                    .then(|| ui.input(|input| input.pointer.hover_pos()))
                    .flatten()
            })
            .map(|position| position.x);
        let hover_index = hover_x.map(|x| axis_scale.index_at(axis, pos2(x, axis.center().y)));
        if let Some(x) = hover_x {
            ruler_painter.vline(x, axis.y_range(), HOVER_GUIDE);
        }
        let mut action = None;
        egui::ScrollArea::vertical().show_rows(ui, row_height, columns.len(), |ui, rows| {
            for row in rows {
                let column = columns[row];
                let node = &channels[column];
                let (rect, _) = ui.allocate_exact_size(vec2(width, row_height), Sense::hover());
                let plot = waveform_rect(rect);
                let response = self.cursor_area(
                    ui,
                    &frame,
                    plot,
                    ui.id().with(("waveform", column)),
                    |pos| axis_scale.index_at(plot, pos),
                );
                let hover = response
                    .hover_pos()
                    .map(|pos| axis_scale.index_at(plot, pos));
                let value_at = self.markers[0]
                    .or(self.markers[1])
                    .or(hover_index)
                    .unwrap_or(range.end - 1);
                let value = frame.trace[value_at][column];
                let value_text = node.value(value);
                let value = paint::one_line(
                    ui.painter(),
                    &value_text,
                    FontId::monospace(10.5),
                    paint::signal_color(value),
                    CHANNEL_VALUE_WIDTH - 8.0,
                );
                let font = FontId::proportional(12.5);
                let name_width = channel_gutter(width) - value.size().x - 14.0;
                let title = paint::one_line(ui.painter(), &node.label, font, TEXT, name_width);
                let name_area = Rect::from_min_max(rect.min, pos2(plot.left(), rect.bottom()));
                ui.interact(
                    name_area,
                    ui.id().with(("channel actions", column)),
                    Sense::click(),
                )
                .on_hover_text(format!("{}  ·  {value_text}", node.label))
                .context_menu(|ui| {
                    if ui.button("Hide signal").clicked() {
                        self.hidden.insert(column);
                        ui.close();
                    }
                    if ui.button("Show all signals").clicked() {
                        self.hidden.clear();
                        ui.close();
                    }
                    if node.is_added_net() && ui.button("Remove trace").clicked() {
                        action = Some(ScopeAction::RemoveDigitalTrace(column));
                        ui.close();
                    }
                });
                let label_width = title.size().x;
                ui.painter().galley(
                    pos2(rect.left(), rect.center().y - title.size().y / 2.0),
                    title,
                    TEXT,
                );
                ui.painter().galley(
                    pos2(
                        rect.left() + label_width + 6.0,
                        rect.center().y - value.size().y / 2.0,
                    ),
                    value,
                    TEXT,
                );

                let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(plot));
                painter.rect_filled(plot, 3.0, BG);
                for &x in &grid {
                    painter.vline(
                        x,
                        plot.y_range(),
                        Stroke::new(1.0, BORDER.gamma_multiply(0.65)),
                    );
                }
                for (past, opacity) in self.past_sweeps(now) {
                    if let Some(channel) = past.frame.trace_channels.get(column)
                        && channel.label == node.label
                    {
                        draw_trace(
                            &painter,
                            plot,
                            &past.frame,
                            &past.range,
                            column,
                            channel,
                            |index| axis_scale.aligned_x(plot, past, index, persistence_anchor),
                            Some(opacity),
                        );
                    }
                }
                draw_trace(
                    &painter,
                    plot,
                    &frame,
                    &range,
                    column,
                    node,
                    |index| axis_scale.x(plot, index),
                    None,
                );
                if let Some(index) = trigger_index.filter(|index| range.contains(index)) {
                    paint_trigger(&painter, plot, axis_scale.x(plot, index));
                }
                paint_cursors(
                    &painter,
                    plot,
                    &range,
                    self.markers(),
                    |index| axis_scale.cursor_x(plot, index),
                    false,
                );
                if let Some(x) = hover_x {
                    painter.vline(x, plot.y_range(), HOVER_GUIDE);
                }
                if let Some(index) = hover {
                    response.on_hover_text(format!(
                        "{} · Update #{} · {}\n{CURSOR_HELP}",
                        node.label,
                        first + index as u64,
                        node.value(frame.trace[index][column])
                    ));
                }
            }
        });
        action
    }
}

fn scope_button(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    width: f32,
    compact: bool,
    selected: bool,
    hint: &str,
) -> egui::Response {
    if compact {
        icon_button(ui, icon, selected, true, hint)
    } else {
        bar_button_sized(ui, icon, label, vec2(width, 24.0), selected, true, hint)
    }
}

fn time_ticks(range: std::ops::RangeInclusive<f64>, divisions: f32) -> impl Iterator<Item = f64> {
    let raw_step = (range.end() - range.start()) / f64::from(divisions);
    let scale = 10_f64.powf(raw_step.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|factor| factor * scale)
        .find(|step| *step >= raw_step)
        .unwrap_or(raw_step);
    let first = (range.start() / step).ceil();
    let count = (((range.end() / step).floor() - first + 1.0) as usize).min(divisions as usize + 1);
    (0..count).map(move |offset| (first + offset as f64) * step)
}

pub(crate) fn first_update(frame: &SimulationFrame) -> u64 {
    frame
        .updates
        .saturating_add(1)
        .saturating_sub(frame.trace.len() as u64)
}

fn waveform_rect(rect: Rect) -> Rect {
    let left = rect.left() + channel_gutter(rect.width());
    Rect::from_min_max(
        pos2(left, rect.top()),
        pos2((rect.right() - 14.0).max(left + 1.0), rect.bottom()),
    )
}

fn channel_gutter(width: f32) -> f32 {
    (width * 0.16).clamp(85.0, 112.0)
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum AxisMode {
    #[default]
    Auto,
    Time,
    Updates,
}

struct DigitalAxis<'a> {
    frame: &'a SimulationFrame,
    range: &'a Range<usize>,
    time: Option<std::ops::RangeInclusive<f64>>,
}

impl<'a> DigitalAxis<'a> {
    fn new(frame: &'a SimulationFrame, range: &'a Range<usize>, use_time: bool) -> Self {
        let time = if use_time && frame.trace_times.len() == frame.trace.len() && range.len() > 1 {
            let start = frame.event_time(range.start);
            let last = frame.event_time(range.end - 1);
            (last > start).then(|| start..=Self::end_time(frame, range))
        } else {
            None
        };
        Self { frame, range, time }
    }

    fn end_time(frame: &SimulationFrame, range: &Range<usize>) -> f64 {
        let last = frame.event_time(range.end - 1);
        let tail =
            (last - frame.event_time(range.start)) / range.len().saturating_sub(1).max(1) as f64;
        if let Some(&next) = frame.trace_times.get(range.end)
            && next > last
        {
            next
        } else {
            last + tail
        }
    }

    fn time_x(&self, plot: Rect, at: f64) -> f32 {
        let time = self.time.as_ref().unwrap();
        let fraction = (at - time.start()) / (time.end() - time.start());
        egui::lerp(plot.x_range(), fraction as f32)
    }

    fn x(&self, plot: Rect, index: usize) -> f32 {
        if self.time.is_some() {
            let at = if index == self.range.end {
                Self::end_time(self.frame, self.range)
            } else {
                self.frame.event_time(index)
            };
            self.time_x(plot, at)
        } else {
            egui::lerp(
                plot.x_range(),
                (index - self.range.start) as f32 / self.range.len() as f32,
            )
        }
    }

    fn cursor_x(&self, plot: Rect, index: usize) -> f32 {
        if self.time.is_some() {
            self.x(plot, index)
        } else {
            (self.x(plot, index) + self.x(plot, index + 1)) * 0.5
        }
    }

    fn index_at(&self, plot: Rect, pointer: Pos2) -> usize {
        let ratio = ((pointer.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
        if let Some(time) = &self.time {
            let at = egui::lerp(time.clone(), f64::from(ratio));
            let index = self.frame.trace_times.partition_point(|time| *time <= at);
            index
                .saturating_sub(1)
                .clamp(self.range.start, self.range.end - 1)
        } else {
            self.range.start
                + ((ratio * self.range.len() as f32) as usize).min(self.range.len() - 1)
        }
    }

    fn aligned_x(
        &self,
        plot: Rect,
        past: &Sweep<SimulationFrame>,
        index: usize,
        anchor: usize,
    ) -> f32 {
        if self.time.is_some() && past.frame.trace_times.len() == past.frame.trace.len() {
            let at = if index == past.range.end {
                Self::end_time(&past.frame, &past.range)
            } else {
                past.frame.event_time(index)
            };
            self.time_x(
                plot,
                self.frame.event_time(anchor) + (at - past.frame.event_time(past.edge)),
            )
        } else {
            let offset =
                (anchor as f32 - self.range.start as f32) + (index as f32 - past.edge as f32);
            plot.left() + offset * plot.width() / self.range.len() as f32
        }
    }
}

pub(crate) fn paint_trigger_badge(painter: &Painter, plot: Rect, x: f32) {
    if plot.x_range().contains(x) {
        let badge = Rect::from_center_size(pos2(x, plot.center().y), vec2(14.0, 15.0));
        painter.rect_filled(badge, 3.0, ORANGE);
        paint::mono(
            painter,
            badge.center(),
            Align2::CENTER_CENTER,
            "T",
            10.0,
            BG,
        );
    }
}

pub(crate) fn paint_trigger(painter: &Painter, plot: Rect, x: f32) {
    if plot.x_range().contains(x) {
        painter.vline(
            x,
            plot.y_range(),
            Stroke::new(1.0, ORANGE.gamma_multiply(0.75)),
        );
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "The trace, viewport, coordinate transform, and persistence remain explicit at the call sites"
)]
fn draw_trace(
    painter: &Painter,
    plot: Rect,
    frame: &SimulationFrame,
    range: &Range<usize>,
    column: usize,
    node: &TraceChannel,
    x_at: impl Fn(usize) -> f32,
    persistence: Option<f32>,
) {
    let opacity = persistence.unwrap_or(1.0);
    let trace_width = if persistence.is_some() { 2.65 } else { 1.75 };
    let value = |index: usize| frame.trace[index][column];
    let bus = node.bits > 1
        || range
            .clone()
            .any(|index| matches!(value(index), Signal::Bits(_, 2..)));
    if bus {
        let mut start = range.start;
        for end in range.start + 1..=range.end {
            if end < range.end && value(end) == value(start) {
                continue;
            }
            let signal = value(start);
            draw_bus(
                painter,
                plot,
                x_at(start),
                x_at(end),
                signal,
                node,
                persistence,
            );
            start = end;
        }
    } else {
        let mut previous = None;
        let mut start = range.start;
        for end in range.start + 1..=range.end {
            let signal = value(start);
            if end < range.end && value(end) == signal {
                continue;
            }
            let x = x_at(start);
            let y = match signal {
                Signal::Bits(0, _) => plot.bottom() - 6.0,
                Signal::Bits(_, _) => plot.top() + 6.0,
                _ => plot.center().y,
            };
            let stroke = Stroke::new(
                trace_width,
                paint::signal_color(signal).gamma_multiply(opacity),
            );
            if let Some(old_y) = previous {
                painter.line_segment([pos2(x, old_y), pos2(x, y)], stroke);
            }
            painter.hline(x..=x_at(end), y, stroke);
            previous = Some(y);
            start = end;
        }
    }
}

fn draw_bus(
    painter: &Painter,
    plot: Rect,
    left: f32,
    right: f32,
    signal: Signal,
    node: &TraceChannel,
    persistence: Option<f32>,
) {
    let y = plot.center().y;
    let edge = ((right - left) * 0.3).min(4.0);
    let top = plot.top() + 5.0;
    let bottom = plot.bottom() - 5.0;
    let color = match signal {
        Signal::Bits(_, _) => BLUE,
        Signal::Z => DIM,
        _ => paint::signal_color(signal),
    };
    let color = color.gamma_multiply(persistence.unwrap_or(1.0));
    painter.add(egui::Shape::convex_polygon(
        vec![
            pos2(left, y),
            pos2(left + edge, top),
            pos2(right - edge, top),
            pos2(right, y),
            pos2(right - edge, bottom),
            pos2(left + edge, bottom),
        ],
        color.gamma_multiply(0.13),
        Stroke::new(if persistence.is_some() { 1.8 } else { 1.15 }, color),
    ));
    if persistence.is_some() {
        return;
    }
    let text = node.value(signal);
    if right - left > text.len() as f32 * 6.4 + 10.0 {
        paint::mono(
            painter,
            pos2((left + right) / 2.0, y),
            Align2::CENTER_CENTER,
            &text,
            10.5,
            color,
        );
    }
}

pub(crate) fn write_vcd(
    destination: &mut dyn Write,
    frame: &SimulationFrame,
    range: Range<usize>,
) -> io::Result<()> {
    logicraft_trace::vcd::write(
        destination,
        &frame.trace,
        &frame.trace_times,
        first_update(frame),
        frame
            .trace_channels
            .iter()
            .map(|channel| (channel.label.as_str(), channel.bits)),
        range,
    )
}

#[cfg(test)]
fn vcd(frame: &SimulationFrame, range: Range<usize>) -> Option<String> {
    let mut bytes = Vec::new();
    write_vcd(&mut bytes, frame, range).ok()?;
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests;
