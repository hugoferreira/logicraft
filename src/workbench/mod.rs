use crate::analog::{Part as AnalogPart, TraceTarget as AnalogTraceTarget, format_quantity};
use crate::audio::AudioStatus;
use crate::bus::Splitter;
use crate::chips;
use crate::circuit::{
    ButtonMode, Circuit, CircuitEdit, GRID, Kind, Node, NumberFormat, Point, RECTANGLE_SIZE,
    Signal, mask, number,
};
use crate::examples::Example;
use crate::keypad::KeypadMode;
use crate::package::{MAX_PACKAGE_PINS, MAX_PIN_SPACING, Package};
use crate::render::paint::{
    self, BG, BLUE, BORDER, CanvasBackground, DIM, Icon, MINT, MINT_BG, MUTED, ORANGE, PANEL, RED,
    SURFACE, TEXT, TOP, View, icon, label, mono, signal_color,
};
use crate::rom::RomImage;
use crate::runtime::{
    Command, DEFAULT_DIGITAL_KERNEL, MAX_SAMPLE_RATE_HZ, Runtime, SAMPLE_INTERVAL, SimulationFrame,
    TruthTask,
};
use crate::scene::{Scene, world_pos};
use crate::scope::{self, TimingView};
use crate::sim::{Kernel, SignalView, TruthTable};
use crate::snapshot;
use crate::subcircuit::{self, Module};
use crate::terminal::{self, KeyboardMode};
use crate::widgets::buttons::toolbar_button;
use crate::widgets::{
    bar_button, bar_button_sized, card_frame, configure, divider, icon_button, panel_frame,
    panel_rows, section, segments, settings_card, settings_window, text, visible_rows,
};
use eframe::egui::{
    self, Align, Align2, Color32, Context, FontId, Frame, Key, Layout, Margin, Painter,
    PointerButton, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use logicraft_formats::example_catalog::Library as ExampleLibrary;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use logicraft_schematic::{lint, routing};

mod analysis;
mod arrange;
mod app;
use analysis::{Analysis, csv_writer};

mod analog_ui;

mod canvas;
use canvas::{Gestures, MatrixTexture};

mod design_reference;
pub use design_reference::DesignReference;

mod document;
use document::Action;

mod example_browser;
mod history;
use history::History;

mod inspector;
use inspector::{clock_controls, fast_clock, toggling_label};

mod library;

mod keycapture;
pub mod mcp;
mod memory;
mod model_inspector;
use canvas::region::{self, Region, Transform};
mod screenshot;
use screenshot::Snapshot;
mod shortcuts;
mod simulation_settings;
mod subcircuit_library;
mod subcircuits;
mod tabs;
use tabs::Tabs;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Select,
    Wire,
    Pan,
    Place(Kind),
}

#[derive(Clone, Copy)]
enum Selected {
    Node(usize),
    Wire(usize),
}

enum HeldControl {
    Button {
        index: usize,
        instance: Option<Vec<usize>>,
        hold: bool,
    },
    AnalogButton(usize),
    ToneKey {
        index: usize,
        instance: Option<Vec<usize>>,
    },
}

struct LiveInput {
    index: usize,
    value: String,
    focus: bool,
}

/// Text fields of the Inspector that are applied on Return or with Apply.
struct PropertyDraft {
    label: String,
    value: String,
    /// The stored label and value that the two fields were last filled from.
    stored: (String, u64),
    splitter: Option<Splitter>,
    rom_text: Option<String>,
    rom_error: Option<&'static str>,
    inferred_inout: bool,
    module_values: std::collections::BTreeMap<u64, String>,
}

struct ChipPort {
    index: usize,
    name: String,
    output: bool,
    bidirectional: bool,
    number: u16,
}

struct ChipEditor {
    enabled: bool,
    package: Package,
    ports: Vec<ChipPort>,
}

impl ChipEditor {
    fn new(circuit: &Circuit) -> Self {
        let (enabled, package) = circuit.chip_settings();
        let bidirectional = crate::circuit::topology::bidirectional_ports(circuit);
        let mut ports: Vec<_> = circuit
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.kind.public_port())
            .map(|(index, node)| ChipPort {
                index,
                name: node.label.trim().to_owned(),
                output: node.kind == Kind::Output,
                bidirectional: bidirectional.contains(&index),
                number: node.pin_number.unwrap_or(0),
            })
            .collect();
        ports.sort_by_key(|port| port.output);
        let (package, numbers) = package.assign(ports.iter().map(|port| Some(port.number)));
        for (port, number) in ports.iter_mut().zip(numbers) {
            port.number = number;
        }
        Self {
            enabled,
            package,
            ports,
        }
    }

    /// Numbers P ports in signal order in O(P) time and O(1) extra space.
    fn auto_number(&mut self) {
        for (index, port) in self.ports.iter_mut().enumerate() {
            port.number = (index + 1).min(usize::from(MAX_PACKAGE_PINS)) as u16;
        }
        self.package.count = self
            .package
            .count
            .max(self.ports.len().min(usize::from(MAX_PACKAGE_PINS)) as u16)
            .next_multiple_of(2);
    }

    fn apply(&self, circuit: &mut Circuit) {
        let pins = if self.enabled {
            self.ports
                .iter()
                .map(|port| (port.index, port.number))
                .collect()
        } else {
            Vec::new()
        };
        circuit.configure_chip(self.enabled, self.package, &pins);
    }

    fn issue(&self) -> Option<&'static str> {
        if !self.enabled {
            return None;
        }
        if !logicraft_circuit::Symbol::WIDTH.contains(&self.package.width) {
            return Some("Package width must be between 2 and 100 grid steps.");
        }
        if !(1..=MAX_PIN_SPACING).contains(&self.package.spacing) {
            return Some("Pin spacing must be between 1 and 16 grid steps.");
        }
        if !(2..=MAX_PACKAGE_PINS).contains(&self.package.count) {
            return Some("The package must have between 2 and 2048 pins.");
        }
        if !self
            .ports
            .iter()
            .any(|port| port.output || port.bidirectional)
        {
            return Some(
                "Add a labeled output or bidirectional pin to use this circuit as a chip.",
            );
        }
        if self.ports.len() > 1024 {
            return Some("A subcircuit can have up to 1024 connected pins.");
        }
        let mut names = std::collections::HashSet::new();
        if self
            .ports
            .iter()
            .any(|port| port.name.is_empty() || !names.insert(&port.name))
        {
            return Some("Give each input, output, and clock a distinct label.");
        }
        if !self.package.count.is_multiple_of(2) {
            return Some("Use an even pin count for the two rows.");
        }
        let mut numbers = std::collections::HashSet::new();
        if self
            .ports
            .iter()
            .any(|port| port.number == 0 || port.number > self.package.count)
        {
            return Some("Pin numbers must fit within the package.");
        }
        if self.ports.iter().any(|port| !numbers.insert(port.number)) {
            return Some("Each signal needs its own pin number.");
        }
        None
    }
}

#[derive(Default)]
struct ComponentFinder {
    query: String,
    focus: bool,
}

impl ComponentFinder {
    // For a Q-byte query with T terms and N nodes with L total description
    // bytes, a full scan takes O(Q + N + (T + 1) * L + N * Q) time
    // assuming linear substring searches. Scratch is O(Q + D) for the
    // longest description D, excluding results retained by the caller.
    fn matching<'a>(
        nodes: &'a [Node],
        query: &str,
    ) -> impl Iterator<Item = (usize, &'a Node)> + use<'a> {
        let query = query.to_lowercase();
        let blank = query.trim().is_empty();
        nodes.iter().enumerate().filter(move |(_, node)| {
            if blank {
                return true;
            }
            let description = format!("{} {}", node.label, node.name()).to_lowercase();
            query
                .split_whitespace()
                .all(|word| description.contains(word))
        })
    }
}

#[derive(Clone, Copy)]
struct WorkspacePanels {
    library: bool,
    inspector: bool,
    status: bool,
    map: bool,
    controls: bool,
    show_symbol_labels: bool,
    thick_bus_wires: bool,
    show_bus_widths: bool,
    background: CanvasBackground,
}

impl Default for WorkspacePanels {
    fn default() -> Self {
        Self {
            library: true,
            inspector: true,
            status: true,
            map: true,
            controls: true,
            show_symbol_labels: true,
            thick_bus_wires: false,
            show_bus_widths: false,
            background: CanvasBackground::default(),
        }
    }
}

struct ScopeNetPoints {
    scope: usize,
    revision: u64,
    points: Vec<Point>,
}

pub struct Workbench {
    electron_display: analog_ui::ElectronDisplay,
    analog_flow_sampling: bool,
    circuit: Circuit,
    saved: Circuit,
    dirty_cache: Cell<Option<bool>>,
    runtime: Runtime,
    sample: Arc<SimulationFrame>,
    title: String,
    example: Option<Example>,
    path: Option<PathBuf>,
    running: bool,
    kernel: Kernel,
    /// Simulation frames shown per second.
    sample_rate: u32,
    tool: Tool,
    selected: Option<Selected>,
    region: Region,
    component_library: library::Panel,
    property: Option<PropertyDraft>,
    placing_module: Option<Arc<Module>>,
    extraction: Option<subcircuits::ExtractionDialog>,
    definition_tabs: subcircuits::DefinitionTabs,
    subcircuit_document: Option<subcircuits::DefinitionDocument>,
    subcircuit_library: subcircuit_library::Library,
    editing_definition: bool,
    last_definition_id: u64,
    /// Definition replacements recorded by edits within this draft, in edit
    /// order. Applying the draft selects the replacements it still contains.
    definition_revisions: Vec<subcircuits::DefinitionRevision>,
    placement_rotation: u8,
    wire_start: Option<Point>,
    wire_flip: bool,
    gestures: Gestures,
    canvas_bounds: Option<Rect>,
    read_clipboard: Option<Rc<dyn Fn() -> Option<String>>>,
    pan: Vec2,
    zoom: f32,
    fit: bool,
    history: History,
    table: Option<Result<TruthTable, &'static str>>,
    truth_task: TruthTask,
    analysis: Option<Analysis>,
    timing_view: TimingView,
    analog_timing_view: scope::ScopeView<crate::runtime::AnalogFrame>,
    /// The scope trigger last sent to the simulation worker.
    worker_trigger: Option<crate::runtime::TriggerSpec>,
    scope_expanded: bool,
    scope_floating: bool,
    signals_tab: bool,
    analog_signals: analog_ui::SignalList,
    inspector_pin: Option<Point>,
    conflict_cursor: Option<Point>,
    scope_net_points: Option<ScopeNetPoints>,
    finder: Option<ComponentFinder>,
    tabs: Tabs,
    scene: Scene,
    matrix_textures: RefCell<HashMap<(usize, usize), MatrixTexture>>,
    keyboard_capture: Option<keycapture::Capture>,
    held_control: Option<HeldControl>,
    panels: WorkspacePanels,
    rate: SimulationRate,
    notice: Option<String>,
    /// Source format and report lines of the last import, while its dialog is open.
    import_report: Option<(&'static str, Vec<String>)>,
    pending: Option<Action>,
    example_browser: example_browser::Browser,
    circuitjs_browser: example_browser::Browser,
    live_input: Option<LiveInput>,
    memory_viewer: Option<memory::Viewer>,
    instruction_window: Option<(u64, String)>,
    chip_editor: Option<ChipEditor>,
    allow_close: bool,
    /// When an MCP `quit` request was acknowledged, so the window can close
    /// once the reply has been delivered.
    mcp_quit_armed: Option<Instant>,
    simulation_settings: simulation_settings::Panel,
    model_libraries: analog_ui::model_libraries::Panel,
    model_curve_request: Option<analog_ui::model_curves::DisplayRequest>,
    shot: Option<Snapshot>,
    mcp_inbox: Option<crate::mcp::Inbox>,
}

#[derive(Default)]
struct SimulationRate {
    baseline: Option<(f64, u64)>,
    hz: f64,
}

impl SimulationRate {
    const WINDOW: f64 = 2.0;

    fn observe(&mut self, now: f64, steps: u64) {
        let (start, initial) = *self.baseline.get_or_insert((now, steps));
        if steps < initial || now < start {
            *self = Self {
                baseline: Some((now, steps)),
                hz: 0.0,
            };
        } else if now - start >= Self::WINDOW {
            self.hz = (steps - initial) as f64 / (now - start);
            self.baseline = Some((now, steps));
        }
    }

    fn next_sample(&self, now: f64, steps: u64) -> Option<Duration> {
        let (start, initial) = self.baseline?;
        (self.hz > 0.0 || steps != initial)
            .then(|| Duration::from_secs_f64((start + Self::WINDOW - now).max(0.0)))
    }

    fn label(&self) -> String {
        format!("≈{}", format_quantity(self.hz, "Hz"))
    }
}

impl Workbench {
    pub fn new(ctx: &Context, screenshot: Option<PathBuf>, file: Option<PathBuf>) -> Self {
        let audio = screenshot.is_none();
        Self::with_audio(ctx, screenshot, file, audio)
    }

    /// A workbench that no window draws, for a session driven through MCP.
    pub fn headless(ctx: &Context, file: Option<PathBuf>) -> Self {
        Self::with_audio(ctx, None, file, false)
    }

    /// Lets the tools of an MCP endpoint act on this window.
    pub fn attach_mcp(&mut self, inbox: crate::mcp::Inbox, notice: String) {
        self.mcp_inbox = Some(inbox);
        self.notice = Some(notice);
    }

    /// Shares the desktop clipboard connection with this window's editors.
    pub fn attach_clipboard(&mut self, window: &eframe::CreationContext<'_>) {
        use egui_winit::winit::raw_window_handle::HasDisplayHandle;

        let display = window.display_handle().ok().map(|handle| handle.as_raw());
        let clipboard = RefCell::new(egui_winit::clipboard::Clipboard::new(display));
        self.read_clipboard = Some(Rc::new(move || clipboard.borrow_mut().get()));
    }

    fn with_audio(
        ctx: &Context,
        screenshot: Option<PathBuf>,
        file: Option<PathBuf>,
        audio: bool,
    ) -> Self {
        configure(ctx);
        let example = Example::HalfAdder;
        let circuit = example.circuit();
        #[cfg(not(test))]
        let runtime = {
            let repaint = ctx.clone();
            Runtime::spawn(circuit.clone(), audio, move || repaint.request_repaint())
        };
        #[cfg(test)]
        let runtime = {
            let _ = audio;
            Runtime::manual(circuit.clone())
        };
        let sample = runtime.sample().unwrap_or_default();
        let scene = Scene::new(&circuit);
        let mut editor = Self {
            runtime,
            sample,
            saved: circuit.clone(),
            dirty_cache: Cell::new(Some(false)),
            circuit,
            title: example.title().into(),
            example: Some(example),
            path: None,
            running: true,
            kernel: DEFAULT_DIGITAL_KERNEL,
            sample_rate: MAX_SAMPLE_RATE_HZ,
            tool: Tool::Select,
            selected: Some(Selected::Node(2)),
            region: Region::default(),
            component_library: library::Panel::default(),
            property: None,
            placing_module: None,
            extraction: None,
            definition_tabs: Default::default(),
            subcircuit_document: None,
            subcircuit_library: subcircuit_library::Library::default(),
            editing_definition: false,
            last_definition_id: 0,
            definition_revisions: Vec::new(),
            placement_rotation: 0,
            wire_start: None,
            wire_flip: false,
            gestures: Gestures::default(),
            canvas_bounds: None,
            read_clipboard: None,
            pan: Vec2::ZERO,
            zoom: canvas::DEFAULT_ZOOM,
            fit: true,
            history: History::default(),
            table: None,
            truth_task: TruthTask::default(),
            analysis: None,
            timing_view: TimingView::default(),
            analog_timing_view: scope::ScopeView::default(),
            worker_trigger: None,
            scope_expanded: false,
            scope_floating: false,
            signals_tab: false,
            analog_signals: analog_ui::SignalList::default(),
            inspector_pin: None,
            conflict_cursor: None,
            scope_net_points: None,
            finder: None,
            tabs: Tabs::default(),
            scene,
            matrix_textures: RefCell::default(),
            keyboard_capture: None,
            held_control: None,
            electron_display: analog_ui::ElectronDisplay::default(),
            analog_flow_sampling: false,
            panels: WorkspacePanels::default(),
            rate: SimulationRate::default(),
            notice: None,
            import_report: None,
            pending: None,
            example_browser: example_browser::Browser::new(ExampleLibrary::Digital),
            circuitjs_browser: example_browser::Browser::new(ExampleLibrary::CircuitJs),
            live_input: None,
            memory_viewer: None,
            instruction_window: None,
            chip_editor: None,
            allow_close: false,
            mcp_quit_armed: None,
            simulation_settings: simulation_settings::Panel::default(),
            model_libraries: analog_ui::model_libraries::Panel::default(),
            model_curve_request: None,
            shot: screenshot.map(Snapshot::new),
            mcp_inbox: None,
        };
        if let Some(file) = file {
            editor.open_path(file);
        }
        editor
    }

    fn edit(&mut self, action: impl FnOnce(&mut Circuit)) {
        self.edit_with_preview(None, action);
    }

    fn edit_with_preview(
        &mut self,
        preview: Option<Arc<SimulationFrame>>,
        action: impl FnOnce(&mut Circuit),
    ) {
        self.edit_joining_wires(preview, action, None, Vec::new());
    }

    fn edit_joining_wires(
        &mut self,
        preview: Option<Arc<SimulationFrame>>,
        action: impl FnOnce(&mut Circuit),
        appended_at: Option<&mut usize>,
        revisions: Vec<subcircuits::DefinitionRevision>,
    ) {
        self.release_keyboard();
        self.release_control();
        let previous = self.circuit.clone();
        action(&mut self.circuit);
        // A pin or a wire end that the edit put on a wire connects to it.
        self.circuit.join_new_contacts_tracking(&previous, appended_at);
        if let Some(edit) = CircuitEdit::between(previous, &self.circuit) {
            self.finish_edit(edit, preview, revisions);
        }
    }

    fn edit_node(&mut self, index: usize, replacement: Node) {
        self.edit(|circuit| circuit.set_node(index, replacement));
    }

    fn finish_edit(
        &mut self,
        edit: CircuitEdit,
        preview: Option<Arc<SimulationFrame>>,
        revisions: Vec<subcircuits::DefinitionRevision>,
    ) {
        self.reconcile_module_tabs(
            edit.node_positions(self.circuit.nodes.len()),
            edit.changes_wires(),
            &revisions,
        );
        self.reconcile_definition_tabs(&revisions);
        self.rebuild(true, preview);
        self.record_edit(edit, revisions);
    }

    fn edit_rectangle(&mut self, index: usize, draft: Node) {
        let original = &self.circuit.nodes[index];
        if original == &draft {
            return;
        }
        let geometry_changed = original.pos != draft.pos
            || original.dimensions != draft.dimensions
            || original.label != draft.label;
        self.command(Command::UpdateRectangle(index, Box::new(draft.clone())));
        let previous = std::mem::replace(&mut self.circuit.nodes[index], draft);
        if geometry_changed {
            self.scene = Scene::new(&self.circuit);
        }
        self.record_edit(CircuitEdit::node(index, previous), Vec::new());
    }

    fn record_edit(&mut self, edit: CircuitEdit, revisions: Vec<subcircuits::DefinitionRevision>) {
        self.dirty_cache.set(None);
        self.history.record(edit, revisions);
    }

    fn rebuild(&mut self, preserve: bool, preview: Option<Arc<SimulationFrame>>) {
        self.rebuild_simulation(Command::Replace { circuit: self.circuit.clone(), preserve }, preview);
    }

    fn restart_simulation(&mut self) {
        self.rebuild_simulation(Command::Restart, None);
        self.sync_scope_trigger();
    }

    fn rebuild_simulation(&mut self, command: Command, preview: Option<Arc<SimulationFrame>>) {
        self.live_input = None;
        self.release_keyboard();
        self.release_control();
        self.matrix_textures.get_mut().clear();
        self.gestures = Gestures::default();
        self.electron_display.reset();
        self.scene = Scene::new(&self.circuit);
        self.sample = preview.unwrap_or_default();
        if matches!(command, Command::Restart) {
            self.timing_view.channels_changed();
            self.analog_timing_view.channels_changed();
        } else {
            self.timing_view = TimingView::default();
            self.analog_timing_view = scope::ScopeView::default();
        }
        self.model_curve_request = None;
        self.command(command);
        self.conflict_cursor = None;
        self.rate = SimulationRate::default();
        self.table = None;
    }

    fn undo(&mut self, reverse: bool) {
        self.release_keyboard();
        self.release_control();
        if let Some(history::Step {
            positions,
            wires_changed,
            revisions,
        }) = self.history.step(&mut self.circuit, reverse)
        {
            let revisions = revisions.as_deref().unwrap_or_default();
            if self.editing_definition {
                self.definition_revisions.extend(revisions.iter().map(|(before, after)| {
                    if reverse {
                        (before.clone(), after.clone())
                    } else {
                        (after.clone(), before.clone())
                    }
                }));
            }
            self.dirty_cache.set(None);
            self.reconcile_module_tabs(positions, wires_changed, revisions);
            self.reconcile_definition_tabs(revisions);
            self.select(None);
            self.wire_start = None;
            self.rebuild(false, None);
        }
    }

    fn select(&mut self, sel: Option<Selected>) {
        if !matches!((self.selected, sel), (Some(Selected::Node(a)), Some(Selected::Node(b))) if a == b)
        {
            self.property = None;
            self.gestures.cancel_resize();
            self.model_curve_request = None;
        }
        self.selected = sel;
        self.region = Region::default();
        self.conflict_cursor = None;
    }

    fn visible_signal(&self, point: Point) -> Signal {
        self.view_scope().map_or(Signal::Unknown, |scope| {
            self.sample.signals.scoped_at(scope, point)
        })
    }

    fn visible_issue(&self, point: Point) -> Option<&'static str> {
        self.sample.signals.scoped_issue(self.view_scope()?, point)
    }

    fn update_analog_flow_sampling(&mut self, wire_hovered: bool) {
        let wanted =
            self.circuit.analog.is_some() && (wire_hovered || self.electron_display.enabled);
        if self.analog_flow_sampling != wanted {
            self.analog_flow_sampling = wanted;
            self.command(Command::ShowAnalogFlow(wanted));
        }
    }

    fn wire_tooltip(&self, ui: &mut Ui, wire: crate::circuit::Wire, view: &View, pointer: Pos2) {
        let point = wire.0;
        if self.circuit.analog.is_some() {
            use egui::{Label, TextWrapMode};
            let start = world_pos(wire.0);
            let end = world_pos(wire.1);
            let axis = end - start;
            let t = paint::segment_fraction(view.world(pointer), start, axis);
            let target = start + axis * t;
            let coordinate = if axis.x.abs() >= axis.y.abs() {
                target.x
            } else {
                target.y
            };
            let voltage = self
                .sample
                .analog
                .as_ref()
                .and_then(|sample| sample.voltage(point))
                .map(|value| format_quantity(value, "V"));
            let current = self
                .sample
                .analog
                .as_ref()
                .and_then(|sample| sample.wire_current(wire, coordinate));
            let flow_note = if self.electron_display.enabled {
                match current {
                    Some(0.0) => Some("No current flows here."),
                    Some(value) if !crate::analog::wire_flow::moving(value) => {
                        Some("Current is too small to animate.")
                    }
                    None if voltage.is_some()
                        && self.analog_flow_sampling
                        && self.runtime.is_current(&self.sample) =>
                    {
                        Some("This segment has no unique current.")
                    }
                    _ => None,
                }
            } else {
                None
            };
            let current = current.map(|value| format_quantity(value.abs(), "A"));
            ui.add(
                Label::new(RichText::new("Analog Wire").strong()).wrap_mode(TextWrapMode::Extend),
            );
            for (name, value) in [("Voltage", voltage), ("Current", current)] {
                ui.add(
                    Label::new(format!(
                        "{name}  {}",
                        value.as_deref().unwrap_or("Unavailable")
                    ))
                    .wrap_mode(TextWrapMode::Extend),
                );
            }
            if let Some(note) = flow_note {
                ui.add(
                    Label::new(RichText::new(note).size(11.5).color(MUTED))
                        .wrap_mode(TextWrapMode::Extend),
                );
            }
            return;
        }
        let Some(net) = self
            .view_scope()
            .and_then(|scope| self.sample.signals.read_net(scope, point))
        else {
            ui.strong("Wire · Width unavailable");
            text(ui, "No simulation data for this wire.", 12.0, MUTED);
            return;
        };
        let mut widths = net.widths();
        let first = widths.next();
        if let Some(second) = widths.next() {
            ui.strong("Wire · Width mismatch");
            let widths = first
                .into_iter()
                .chain([second])
                .chain(widths)
                .map(|width| width.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            text(
                ui,
                format!("Connected widths · {widths} bits"),
                12.0,
                ORANGE,
            );
        } else if let Some(width) = first {
            ui.strong(format!(
                "Wire · {width} {}",
                if width == 1 { "bit" } else { "bits" }
            ));
        } else {
            ui.strong("Wire · Width unknown");
            text(ui, "No connected pin specifies a width.", 12.0, MUTED);
        }
        let signal = net.signal();
        match signal {
            Signal::Bits(value, 1) => {
                text(
                    ui,
                    if value == 1 { "High (1)" } else { "Low (0)" },
                    13.0,
                    signal_color(signal),
                );
            }
            Signal::Bits(_, _) => {
                let color = signal_color(signal);
                for (name, format) in [
                    ("Hex", NumberFormat::Hexadecimal),
                    ("Decimal", NumberFormat::Decimal),
                    ("Binary", NumberFormat::Binary),
                ] {
                    ui.horizontal(|ui| {
                        text(ui, name, 11.5, MUTED);
                        ui.add(
                            egui::Label::new(
                                RichText::new(signal.display_as(format))
                                    .size(12.0)
                                    .color(color)
                                    .monospace(),
                            )
                            .wrap(),
                        );
                    });
                }
            }
            Signal::PartialBus { .. } => text(ui, signal.display(), 13.0, signal_color(signal)),
            Signal::Z => text(ui, "High impedance (Z)", 13.0, signal_color(signal)),
            Signal::Unknown => text(ui, "Unknown (X)", 13.0, signal_color(signal)),
            Signal::Conflict => text(ui, "Conflicting signal", 13.0, signal_color(signal)),
        }
        if let Some(issue) = net.issue() {
            text(ui, issue, 12.0, ORANGE);
        }
    }

    fn center_canvas(&mut self, point: Pos2) {
        self.fit = false;
        self.zoom = self.zoom.max(0.8);
        self.pan = -point.to_vec2() * self.zoom;
    }

    fn center_node(&mut self, index: usize) {
        let view = View {
            origin: Pos2::ZERO,
            zoom: 1.0,
        };
        let center = paint::node_rect(&view, &self.visible_circuit().nodes[index]).center();
        self.change_tool(Tool::Select);
        self.select(Some(Selected::Node(index)));
        self.signals_tab = false;
        self.center_canvas(center);
    }

    // Reuses the index for this view and simulation revision. Building it
    // scans the topology and stores one point per visible net.
    fn prepare_conflict_scope(&mut self) -> Option<usize> {
        let scope = self.view_scope()?;
        let revision = self.runtime.revision();
        if self
            .scope_net_points
            .as_ref()
            .is_none_or(|index| index.scope != scope || index.revision != revision)
        {
            if !self.runtime.is_current(&self.sample) {
                return None;
            }
            self.scope_net_points = Some(ScopeNetPoints {
                scope,
                revision,
                points: self.sample.signals.scope_net_points(scope),
            });
        }
        Some(scope)
    }

    /// Iterates the prepared view in O(V * T) time and O(1) extra space,
    /// for V visible nets and T time to read a net signal.
    fn conflict_points(&self, scope: usize) -> impl Iterator<Item = Point> + '_ {
        self.scope_net_points
            .as_ref()
            .into_iter()
            .flat_map(|index| index.points.iter().copied())
            .filter(move |&point| self.sample.signals.scoped_at(scope, point) == Signal::Conflict)
    }

    // In addition to finding the conflict locations, scans up to W wires
    // and N nodes with K pins in O(W + N + K) time. At most one node's
    // pins are materialized at once.
    fn next_conflict(&mut self) -> Option<Point> {
        let scope = self.prepare_conflict_scope()?;
        let point = {
            let order = |point: Point| (point.1, point.0);
            let mut conflicts = self.conflict_points(scope);
            conflicts.next().map(|first| match self.conflict_cursor {
                Some(previous) if order(first) <= order(previous) => conflicts
                    .find(|&point| order(point) > order(previous))
                    .unwrap_or(first),
                _ => first,
            })
        };
        let Some(point) = point else {
            self.notice = Some("No conflicting connection is visible in this circuit.".into());
            return None;
        };
        let circuit = self.visible_circuit();
        let wire = circuit
            .wires
            .iter()
            .position(|wire| wire.0 == point || wire.1 == point);
        let selected = wire.map(Selected::Wire).or_else(|| {
            circuit
                .nodes
                .iter()
                .position(|node| {
                    node.pins()
                        .iter()
                        .any(|pin| node.transform(pin.offset) == point)
                })
                .map(Selected::Node)
        });
        self.change_tool(Tool::Select);
        self.select(selected);
        self.conflict_cursor = Some(point);
        self.center_canvas(pos2(point.0 as f32, point.1 as f32));
        self.notice = self
            .sample
            .signals
            .scoped_issue(scope, point)
            .map(str::to_owned);
        Some(point)
    }

    fn highlighted_point(&self) -> Option<Point> {
        self.inspector_pin.or_else(|| {
            let scope = self.view_scope()?;
            self.conflict_cursor
                .filter(|&point| self.sample.signals.scoped_issue(scope, point).is_some())
        })
    }

    fn highlighted_net(&self) -> Option<usize> {
        let point = self.highlighted_point().or_else(|| match self.selected {
            Some(Selected::Wire(index)) => self.visible_circuit().wires.get(index).map(|wire| wire.0),
            _ => None,
        })?;
        self.sample.signals.scoped_net(self.view_scope()?, point)
    }

    fn open_finder(&mut self) {
        self.finder = Some(ComponentFinder {
            focus: true,
            ..Default::default()
        });
    }

    fn change_tool(&mut self, tool: Tool) {
        self.release_keyboard();
        self.release_control();
        self.tool = tool;
        self.placement_rotation = 0;
        if tool != Tool::Place(Kind::Subcircuit) {
            self.placing_module = None;
        }
        self.wire_start = None;
        self.gestures = Gestures::default();
        self.notice = None;
    }

    fn delete(&mut self) {
        self.sample_simulation();
        if !self.region.is_empty() {
            let region = std::mem::take(&mut self.region);
            self.edit(|circuit| region.remove(circuit));
            return;
        }
        match self.selected.take() {
            Some(Selected::Node(i)) => {
                let timing_column = self.scene.timing.binary_search(&i).ok();
                let preview = self.circuit.analog.is_none().then(|| {
                    Arc::new(
                        self.sample
                            .without_node(i, self.circuit.nodes.len(), timing_column),
                    )
                });
                self.edit_with_preview(preview, |c| {
                    c.nodes.remove(i);
                });
            }
            Some(Selected::Wire(i)) => {
                self.edit_with_preview(Some(Arc::clone(&self.sample)), |c| {
                    c.wires.remove(i);
                })
            }
            None => {}
        }
        self.property = None;
    }

    fn rotate(&mut self, reverse: bool) {
        let turns = if reverse { 3 } else { 1 };
        if matches!(self.tool, Tool::Place(_)) {
            self.placement_rotation = (self.placement_rotation + turns) % 4;
        } else if let Some(Selected::Node(i)) = self.selected {
            self.edit(|c| {
                let node = &c.nodes[i];
                c.move_node(i, node.pos, (node.rotation + turns) % 4);
            });
        } else if self.has_selection() {
            let pivot = paint::snap_offset(self.selection().bounds(&self.scene).center().to_vec2());
            self.transform_region(Transform::Rotate {
                pivot,
                turns,
                delta: Point(0, 0),
            });
        }
    }

    fn signal(&self, index: usize) -> Signal {
        self.sample
            .signals
            .read_node(index, &self.circuit.nodes[index])
    }
    fn sample_simulation(&mut self) {
        if let Some(sample) = self.runtime.sample() {
            self.sample = sample;
        }
    }

    /// Keeps the worker's trigger in step with the active scope's settings.
    fn sync_scope_trigger(&mut self) {
        let trigger = if self.circuit.analog.is_some() {
            self.analog_timing_view.worker_trigger()
        } else {
            self.timing_view.worker_trigger()
        };
        if trigger != self.worker_trigger {
            self.worker_trigger = trigger;
            self.runtime.send(Command::SetTrigger(trigger));
        }
    }

    fn command(&mut self, command: Command) {
        self.runtime.send(command);
        #[cfg(test)]
        self.sample_simulation();
    }

    fn tone_key_command(
        instance: Option<Vec<usize>>,
        index: usize,
        key: Option<u8>,
    ) -> Command {
        match instance {
            Some(instance) => Command::InstanceKeypadTone {
                instance,
                node: index,
                key,
            },
            None => Command::KeypadTone(index, key),
        }
    }

    fn button_command(instance: Option<Vec<usize>>, index: usize, pressed: bool) -> Command {
        match instance {
            None => Command::ButtonPressed(index, pressed),
            Some(instance) => Command::InstanceButtonPressed {
                instance,
                node: index,
                pressed,
            },
        }
    }

    fn insert_sd_image(&mut self, image: String) {
        self.command(Command::MountSdImage {
            image,
            open: crate::sdcard::image_factory(),
        });
    }

    fn release_control(&mut self) {
        match self.held_control.take() {
            Some(HeldControl::Button {
                index,
                instance,
                hold: true,
            }) => self.command(Self::button_command(instance, index, false)),
            Some(HeldControl::AnalogButton(index)) => {
                self.command(Command::AnalogSwitchPressed(index, false))
            }
            Some(HeldControl::ToneKey { index, instance }) => {
                self.command(Self::tone_key_command(instance, index, None));
            }
            _ => {}
        }
    }

    fn send_keys(&mut self, index: usize, output: keycapture::Output) {
        let instance = self.keyboard_instance();
        self.send_instance_keys(instance, index, output);
    }

    fn keyboard_instance(&self) -> Vec<usize> {
        self.module_view()
            .map_or_else(Vec::new, |view| view.path.clone())
    }

    fn send_instance_keys(
        &mut self,
        instance: Vec<usize>,
        component: usize,
        output: keycapture::Output,
    ) {
        if !output.bytes.is_empty() || output.matrix.is_some() {
            self.command(Command::KeyboardInput {
                instance,
                component,
                bytes: output.bytes,
                matrix: output.matrix,
            });
        }
    }

    fn release_keyboard(&mut self) {
        if let Some(mut capture) = self.keyboard_capture.take() {
            let instance = std::mem::take(&mut capture.instance);
            let index = capture.index;
            self.send_instance_keys(instance, index, capture.release());
        }
    }

    fn keyboard_input(&mut self, ctx: &Context) -> bool {
        let Some(capture) = &mut self.keyboard_capture else {
            return false;
        };
        let escaped = ctx.input_mut(|input| input.consume_key(egui::Modifiers::SHIFT, Key::Escape));
        if escaped
            || ctx.input(|input| {
                !input.focused
                    || input.pointer.any_pressed()
                        && input
                            .pointer
                            .interact_pos()
                            .is_some_and(|pos| !capture.bounds.contains(pos))
            })
        {
            self.release_keyboard();
            return escaped;
        }
        let index = capture.index;
        let output = ctx.input_mut(|input| {
            let mut events = Vec::new();
            input.events.retain(|event| {
                if matches!(
                    event,
                    egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Paste(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::ModifiersChanged(_)
                ) {
                    events.push(event.clone());
                    false
                } else {
                    true
                }
            });
            capture.handle(&events, input.modifiers)
        });
        self.send_keys(index, output);
        true
    }

    fn instance_input_available(&self, index: usize) -> bool {
        self.module_view()
            .is_some_and(|view| !view.drives_from_parent(index))
            && self.view_scope().is_some()
    }

    /// Copies the instance path in O(D) time and space for depth D.
    fn queue_instance_inputs(&mut self, changes: Vec<(usize, Option<Signal>)>) {
        if let Some(view) = self.module_view() {
            self.command(Command::InstanceInputs {
                instance: view.path.clone(),
                changes,
            });
        }
    }

    fn activate_source(&mut self, index: usize) {
        let in_instance = self.module_view().is_some();
        if in_instance && !self.instance_input_available(index) {
            return;
        }
        let node = &self.visible_circuit().nodes[index];
        if node.kind == Kind::DipSwitch || node.kind == Kind::Input && node.bits > 1 {
            let signal = if in_instance {
                node.positioned_pins()
                    .find(|(pin, _)| pin.output)
                    .map_or(Signal::Unknown, |(_, point)| self.visible_signal(point))
            } else {
                self.sample.signals.source_value(index)
            };
            let value = match signal {
                Signal::Bits(_, _) => node.format_signal(signal),
                _ => "0".into(),
            };
            self.live_input = Some(LiveInput {
                index,
                value,
                focus: true,
            });
        } else {
            self.toggle_visible_input(index);
        }
    }

    fn toggle_visible_input(&mut self, index: usize) {
        if self.module_view().is_some() {
            self.queue_instance_inputs(vec![(index, None)]);
        } else {
            self.command(Command::ToggleInput(index));
        }
    }

    fn set_visible_input(&mut self, index: usize, signal: Signal) {
        if self.module_view().is_some() {
            if self.instance_input_available(index) {
                self.queue_instance_inputs(vec![(index, Some(signal))]);
            }
        } else {
            self.set_live_input(index, signal);
        }
    }

    fn set_live_input(&mut self, index: usize, signal: Signal) {
        self.set_live_inputs(&[(index, signal)]);
    }

    /// For W writes to B distinct remembered banks, expected time is O(W)
    /// and auxiliary space is O(B), excluding the ordered runtime commands.
    fn set_live_inputs(&mut self, writes: &[(usize, Signal)]) {
        let mut previous = HashMap::new();
        for &(index, signal) in writes {
            let node = &mut self.circuit.nodes[index];
            if node.kind == Kind::DipSwitch
                && node.remember_dip
                && let Signal::Bits(value, _) = signal
                && value != node.initial
            {
                previous.entry(index).or_insert(node.initial);
                node.initial = value;
                if matches!(self.selected, Some(Selected::Node(selected)) if selected == index)
                    && let Some(fields) = &mut self.property
                {
                    fields.value = format!("0x{value:X}");
                }
            }
            self.command(Command::SetInput(index, signal));
        }
        let changed: Vec<_> = previous
            .into_iter()
            .filter(|&(index, initial)| self.circuit.nodes[index].initial != initial)
            .collect();
        if !changed.is_empty() {
            self.record_edit(CircuitEdit::initial_values(changed), Vec::new());
        }
    }

    /// Queues one toggle. For an instance path of length D, passing the path to
    /// the worker takes O(D) time and O(D) command space.
    fn toggle_visible_bit(&mut self, index: usize, bit: u8) {
        if let Some(view) = self.module_view() {
            self.command(Command::InstanceToggleBit {
                instance: view.path.clone(),
                node: index,
                bit,
            });
            return;
        }
        let node = &self.circuit.nodes[index];
        if node.kind == Kind::DipSwitch && node.remember_dip {
            let value = (node.initial ^ (1 << bit)) & mask(node.bits);
            self.set_live_input(index, Signal::Bits(value, node.bits));
        } else {
            self.command(Command::ToggleBit(index, bit));
        }
    }

    fn step(&mut self) {
        self.running = false;
        self.rate = SimulationRate::default();
        self.command(Command::Step);
    }

    fn root_clock_command(&self, index: usize) -> Result<Command, &'static str> {
        if self.circuit.nodes[index].bits != 1 {
            return Err("A clock must be one bit wide to pulse.");
        }
        Ok(Command::Pulse(index))
    }

    fn pulse_clock(&mut self, index: usize) {
        match self.root_clock_command(index) {
            Ok(command) => self.command(command),
            Err(_) => self.notice = Some("Replace this clock with a one-bit clock.".into()),
        }
    }

    /// Checks the instance's P public ports and a path of depth D in expected
    /// O(P + D) time and O(D) maximum scratch for path remapping.
    fn instance_clock_path(&self, index: usize) -> Result<&[usize], &'static str> {
        let view = self
            .module_view()
            .ok_or("Open a subcircuit tab to step a local clock.")?;
        if view.module.circuit.nodes[index].bits != 1 {
            return Err("A clock must be one bit wide to pulse.");
        }
        if view.drives_from_parent(index) {
            return Err("The parent drives this clock through its public input.");
        }
        self.view_scope()
            .map(|_| view.path.as_slice())
            .ok_or("The active subcircuit is not simulated.")
    }

    /// Resolves and copies an instance path of depth D in O(P + D) time
    /// and O(D) space for P public ports. A root clock takes constant time and space.
    fn visible_clock_command(&self, index: usize) -> Result<Command, &'static str> {
        if self.module_view().is_none() {
            return self.root_clock_command(index);
        }
        Ok(Command::InstanceClockPulse {
            instance: self.instance_clock_path(index)?.to_vec(),
            node: index,
        })
    }

    fn pulse_visible_clock(&mut self, index: usize) {
        if self.module_view().is_none() {
            self.pulse_clock(index);
        } else {
            match self.visible_clock_command(index) {
                Ok(command) => self.command(command),
                Err(message) => self.notice = Some(message.into()),
            }
        }
    }

    fn pulse_clock_shortcut(&mut self) {
        let circuit = self.visible_circuit();
        if let Some(Selected::Node(index)) = self.selected
            && circuit.nodes[index].kind == Kind::Clock
        {
            self.pulse_visible_clock(index);
            return;
        }
        let mut clocks = circuit
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| (node.kind == Kind::Clock).then_some(index));
        match (clocks.next(), clocks.next()) {
            (Some(index), None) => self.pulse_visible_clock(index),
            (Some(_), Some(_)) => self.notice = Some("Select a clock to pulse it with C.".into()),
            _ => {}
        }
    }

    fn toggle_run(&mut self) {
        self.running = !self.running;
        self.rate = SimulationRate::default();
        self.command(Command::Run(self.running));
    }

    #[cfg(test)]
    fn advance_clocks(&mut self, now: f64) -> Option<f64> {
        let delay = self.runtime.advance(now);
        self.sample_simulation();
        delay
    }

    fn shortcuts(&mut self, ctx: &Context) {
        if self.pending.is_some()
            || self.live_input.is_some()
            || self.chip_editor.is_some()
            || self.finder.is_some()
            || self.import_report.is_some()
        {
            return;
        }
        let modifiers = ctx.input(|i| i.modifiers);
        let on = |key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        let command = modifiers.command;
        let shift = modifiers.shift;
        if modifiers.alt || (modifiers.ctrl && !command) {
            return;
        }
        if command && !shift && on(Key::F) {
            self.open_finder();
            return;
        }
        if command && !ctx.text_edit_focused() {
            if on(Key::T) {
                self.duplicate_active_view();
                return;
            }
            if on(Key::W) && self.close_active_view() {
                return;
            }
        }
        if command && on(Key::S) {
            self.save(shift);
        }
        if command && on(Key::O) {
            self.action(Action::Open, ctx);
        }
        if command && on(Key::N) {
            self.action(
                if self.circuit.analog.is_some() {
                    Action::NewAnalog
                } else {
                    Action::New
                },
                ctx,
            );
        }
        if ctx.text_edit_focused() {
            return;
        }
        let editable = self.module_view().is_none();
        let clipboard = ctx.input(|i| {
            i.events.iter().find_map(|event| match event {
                egui::Event::Copy => Some(egui::Event::Copy),
                egui::Event::Cut if editable => Some(egui::Event::Cut),
                egui::Event::Paste(text) if editable && region::clipboard_payload(text).is_ok() =>
                {
                    Some(egui::Event::Paste(text.clone()))
                }
                _ => None,
            })
        });
        match clipboard {
            Some(egui::Event::Copy) => {
                self.copy_selection(ctx);
            }
            Some(egui::Event::Cut) => self.cut_selection(ctx),
            Some(egui::Event::Paste(text)) => self.paste_selection(ctx, &text),
            _ => {}
        }
        if command {
            if on(Key::A) {
                self.select_region(Region::all(self.visible_circuit()));
            }
            if on(Key::Plus) || on(Key::Equals) {
                self.zoom_centered(1.2);
            } else if on(Key::Minus) {
                self.zoom_centered(1.0 / 1.2);
            }
            if on(Key::Z) {
                self.undo(shift);
            }
            if on(Key::Y) {
                self.undo(true);
            }
            if editable && on(Key::D) {
                self.duplicate_selection();
            }
            return;
        }
        if editable && self.has_selection() && self.tool == Tool::Select {
            let distance = if shift { GRID * 5 } else { GRID };
            let delta = [
                (Key::ArrowLeft, Point(-distance, 0)),
                (Key::ArrowRight, Point(distance, 0)),
                (Key::ArrowUp, Point(0, -distance)),
                (Key::ArrowDown, Point(0, distance)),
            ]
            .into_iter()
            .find_map(|(key, delta)| on(key).then_some(delta));
            if let Some(delta) = delta {
                if let Some(Selected::Node(index)) = self.selected {
                    self.edit(|circuit| {
                        let node = &circuit.nodes[index];
                        circuit.move_node(index, node.pos + delta, node.rotation);
                    });
                } else {
                    self.transform_region(Transform::Translate(delta));
                }
            }
        }
        if shift {
            if editable && on(Key::R) {
                self.rotate(true);
            }
            return;
        }
        if on(Key::Escape) {
            self.change_tool(Tool::Select);
            self.select(None);
        }
        if on(Key::V) {
            self.change_tool(Tool::Select);
        }
        if editable && on(Key::W) {
            self.change_tool(Tool::Wire);
        }
        if on(Key::H) {
            self.change_tool(Tool::Pan);
        }
        if editable && on(Key::F) {
            self.wire_flip = !self.wire_flip;
        }
        if editable && on(Key::R) {
            self.rotate(false);
        }
        if editable && (on(Key::Delete) || on(Key::Backspace)) {
            self.delete();
        }
        if on(Key::C) {
            self.pulse_clock_shortcut();
        }
        if editable && on(Key::F6) {
            self.set_analysis(Analysis::Timing);
        }
        if self.circuit.analog.is_none() && on(Key::F9) {
            self.set_analysis(Analysis::Truth);
        }
        if on(Key::Space) {
            self.toggle_run();
        }
        if on(Key::Period) {
            self.step();
        }
        if on(Key::Num0) {
            self.fit = true;
        }
    }
}
