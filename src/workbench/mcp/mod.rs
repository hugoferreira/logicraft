//! MCP tools that drive the workbench. Each tool calls the same editor
//! operations as the window, so edits share its undo history, simulation
//! worker, and scope.
use super::{
    Action, Circuit, Context, Example, ExampleLibrary, Kernel, Kind, Node, PathBuf, Point,
    Selected, Signal, Workbench, document, example_browser::Browser,
};
use crate::format::CircuitDocument as _;
use eframe::egui_wgpu::wgpu;
use serde_json::{Map, Value, json};
use solidcraft_mcp_server::{image_result, text_result};
use std::ops::Range;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

mod analyse;
mod definitions;
mod edit;
mod model_library;
mod author;
mod netlist;
mod outputs;
mod scope_control;
mod scope_view;
mod simulate;
mod speaker_audio;
mod view;

pub use definitions::{INSTRUCTIONS, definitions};
pub(crate) use definitions::tool_definition;

type Args = Map<String, Value>;
type Reply = Result<Value, String>;

/// How long a tool waits for the simulation worker to apply its commands.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(2);
/// The longest pause one `wait` call may request.
pub const MAX_WAIT_MS: u64 = 30_000;
/// Grace period for the transport to write the `quit` reply after the tool returns.
pub(crate) const QUIT_DELAY: Duration = Duration::from_millis(500);

/// Graphics device that renders screenshots.
#[derive(Clone)]
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

/// What a tool call may use from its host.
pub struct Env<'a> {
    pub ctx: &'a Context,
    pub gpu: Option<Gpu>,
    /// No window is attached, so no person can answer a dialog.
    pub headless: bool,
}

impl Env<'_> {
    fn scope_time(&self) -> f64 {
        // An attached scope shares egui's clock. Without a window no frames
        // advance that clock, so use monotonic elapsed time instead.
        static START: OnceLock<Instant> = OnceLock::new();
        if self.headless {
            START.get_or_init(Instant::now).elapsed().as_secs_f64()
        } else {
            self.ctx.input(|input| input.time)
        }
    }
}

enum Outcome {
    Json(Value),
    Image(Vec<u8>, String),
}

impl Workbench {
    /// Runs tool `name` and returns its MCP result. A failure is a result
    /// flagged as an error.
    pub fn mcp_call(&mut self, env: &Env<'_>, name: &str, args: &Value) -> Value {
        self.mcp_call_with_content(env, name, args, false)
    }

    pub(crate) fn mcp_call_with_content(
        &mut self,
        env: &Env<'_>,
        name: &str,
        args: &Value,
        structured_only: bool,
    ) -> Value {
        let empty = Map::new();
        let args = args.as_object().unwrap_or(&empty);
        let mut result = match self.mcp_dispatch(env, name, args) {
            Ok(Outcome::Json(value)) => {
                let structured = outputs::schema(name).is_some();
                let mut result = if structured && structured_only {
                    json!({"content": []})
                } else {
                    text_result(value.to_string(), false)
                };
                if structured {
                    result["structuredContent"] = value;
                }
                result
            }
            Ok(Outcome::Image(png, caption)) => image_result(&png, "image/png", caption),
            Err(message) => text_result(message, true),
        };
        if env.headless {
            // Nobody can dismiss these dialogs without a window.
            self.import_report = None;
            self.pending = None;
        } else if let Some(selection) = self.selection_note()
            && let Some(content) = result.get_mut("content").and_then(Value::as_array_mut)
        {
            content.push(json!({"type": "text", "text": selection}));
        }
        env.ctx.request_repaint();
        result
    }

    fn mcp_dispatch(&mut self, env: &Env<'_>, name: &str, a: &Args) -> Result<Outcome, String> {
        // Model libraries belong to the window, including while a digital
        // definition draft is open in the window's embedded editor.
        if name == "model_library" {
            return self.tool_model_library(env, a).map(Outcome::Json);
        }
        let closing_definition = name == "subcircuit"
            && matches!(
                a.get("action").and_then(Value::as_str),
                Some("apply" | "cancel")
            );
        // A screenshot shows the active group together with the group strip.
        if !closing_definition
            && name != "screenshot"
            && name != "quit"
            && let Some(edit) = self.definition_tabs.active_mut()
        {
            return edit.editor.mcp_dispatch(env, name, a);
        }
        if self.editing_definition
            && (matches!(
                name,
                "new_circuit" | "open_circuit" | "open_example" | "save_circuit"
            ) || (name == "subcircuit"
                && a.get("action").and_then(Value::as_str) == Some("open_document")))
        {
            return Err(
                "Apply or cancel the definition edit before opening or saving a document.".into(),
            );
        }
        let value = match name {
            "get_status" | "wait" => self.tool_status(env),
            "new_circuit" => self.tool_new(env, a),
            "open_circuit" => self.tool_open(a),
            "save_circuit" => self.tool_save(a),
            "list_examples" => self.tool_list_examples(a),
            "set_example_folder" => self.tool_set_example_folder(a),
            "open_example" => self.tool_open_example(env, a),
            "quit" => self.tool_quit(a),
            "get_circuit" => self.tool_get_circuit(a),
            "netlist" => self.tool_netlist(a),
            "list_components" => self.tool_list_components(a),
            "describe_component" => self.tool_describe_component(a),
            "add_components" => self.tool_add_components(a),
            "author" => self.tool_author(a),
            "update_component" => self.tool_update_component(a),
            "move_items" => self.tool_move_items(a),
            "arrange" => self.tool_arrange(a),
            "remove_items" => self.tool_remove_items(a),
            "duplicate_items" => self.tool_duplicate_items(a),
            "clipboard" => self.tool_clipboard(a),
            "add_wires" => self.tool_add_wires(a),
            "connect" => self.tool_connect(a),
            "reroute" => self.tool_reroute(a),
            "replace_circuit" => self.tool_replace_circuit(a),
            "set_chip_layout" => self.tool_chip_layout(a),
            "wiring" => self.tool_wiring(a),
            "subcircuit" => self.tool_subcircuit(env, a),
            "undo" => self.tool_undo(a, false),
            "redo" => self.tool_undo(a, true),
            "set_simulation" => self.tool_set_simulation(a),
            "mount_sd_image" => self.tool_mount_sd_image(a),
            "step" => self.tool_step(a),
            "stimulus" => self.tool_stimulus(a),
            "set_inputs" => self.tool_set_inputs(a),
            "press" => self.tool_press(a),
            "type_text" => self.tool_type_text(a),
            "press_key" => self.tool_press_key(a),
            "read_signals" => self.tool_read_signals(a),
            "read_display" => self.tool_read_display(a),
            "list_issues" => {
                let mut reply = self.tool_list_issues()?;
                if let Some(view) = self.module_view() {
                    reply["subcircuit_path"] = json!(view.path);
                }
                Ok(reply)
            }
            "model_curve" => self.tool_model_curve(env, a),
            "truth_table" => self.tool_truth_table(a),
            "export_truth_table" => self.tool_export_truth_table(a),
            "scope_configure" => self.tool_scope_configure(a),
            "scope_control" => self.tool_scope_control(env, a),
            "scope_view" => self.tool_scope_view(env, a),
            "scope_read" => self.tool_scope_read(env, a),
            "memory_read" => self.tool_memory_read(a),
            "export_memory" => self.tool_export_memory(a),
            "memory_write" => self.tool_memory_write(a),
            "cpu_trace" => self.tool_cpu_trace(a),
            "set_audio_capture" => self.tool_set_audio_capture(env, a),
            "export_audio" => self.tool_export_audio(a),
            "find_component" => self.tool_find_component(a),
            "view_tabs" => self.tool_view_tabs(a),
            "next_conflict" => self.tool_next_conflict(),
            "set_view" => self.tool_set_view(a),
            "keyboard_shortcuts" => Ok(view::tool_keyboard_shortcuts()),
            "screenshot" => return self.tool_screenshot(env, a),
            _ => Err(format!("unknown tool `{name}`")),
        }?;
        Ok(Outcome::Json(value))
    }

    /// Acknowledges a quit request and arms the deferred close. The guards
    /// run once, at request time: the acknowledgement is the confirmation.
    fn tool_quit(&mut self, a: &Args) -> Reply {
        if self.definition_tabs.active().is_some() {
            return Err("Apply or cancel the definition edit before quitting.".into());
        }
        self.confirm_discard(a)?;
        self.mcp_quit_armed = Some(Instant::now());
        Ok(json!({"quit": true}))
    }

    /// Whether a `quit` request has been acknowledged and the close is armed.
    pub(crate) fn mcp_quit_armed(&self) -> bool {
        self.mcp_quit_armed.is_some()
    }

    /// Whether the window may close now: the native quit ran for an
    /// acknowledged `quit`, or a screenshot finished.
    #[cfg(test)]
    pub(crate) fn close_allowed(&self) -> bool {
        self.allow_close
    }

    /// Closes the window when the quit grace period expires, requesting a
    /// frame at the deadline. Runs once per frame from the MCP inbox.
    pub(crate) fn mcp_close_if_due(&mut self, ctx: &Context) {
        let Some(armed) = self.mcp_quit_armed else {
            return;
        };
        let due = armed + QUIT_DELAY;
        if Instant::now() >= due {
            self.mcp_quit_armed = None;
            self.perform(Action::Quit, ctx);
        } else {
            ctx.request_repaint_after(due - Instant::now());
        }
    }

    /// Waits until the simulation worker has applied every command sent so
    /// far and adopts its frame. Returns whether the frame is current.
    fn settle(&mut self) -> bool {
        let deadline = Instant::now() + SETTLE_TIMEOUT;
        loop {
            if let Some(sample) = self.runtime.sample()
                && self.runtime.is_current(&sample)
            {
                self.sample = sample;
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn require_current_sample(&mut self) -> Result<(), String> {
        if self.settle() {
            Ok(())
        } else {
            Err("Timed out waiting for a current simulation frame.".into())
        }
    }

    fn selection_note(&self) -> Option<String> {
        if let Some(edit) = self.definition_tabs.active() {
            return edit.editor.selection_note();
        }
        let region = self.selection();
        (!region.is_empty()).then(|| {
            format!(
                "Selected in the window: components {:?}, wires {:?}",
                region.nodes, region.wires
            )
        })
    }

    fn root_editable(&self) -> Result<(), String> {
        if self.module_view().is_some() {
            return Err(
                "The active tab shows a subcircuit, which is read-only. Switch to the main tab \
                 with set_view {\"tab\": 0}."
                    .into(),
            );
        }
        Ok(())
    }

    fn confirm_discard(&self, a: &Args) -> Result<(), String> {
        if self.has_dirty_subcircuit_tabs() && !flag(a, "discard_changes") {
            return Err("There are unsaved changes in an open subcircuit group.".into());
        }
        if self.dirty() && !flag(a, "discard_changes") {
            return Err(format!(
                "“{}” has unsaved edits. Save it with save_circuit, or pass discard_changes: true.",
                self.title
            ));
        }
        Ok(())
    }

    fn tool_status(&mut self, env: &Env<'_>) -> Reply {
        let sample_current = self.settle();
        let analog = self.circuit.analog;
        let mut status = json!({
            "title": self.title,
            "path": self.path.as_ref().map(|path| path.display().to_string()),
            "domain": if analog.is_some() { "analog" } else { "digital" },
            "unsaved_changes": self.dirty(),
            "components": self.circuit.nodes.len(),
            "wires": self.circuit.wires.len(),
            "running": self.running,
            "sample_current": sample_current,
            "can_undo": self.history.can_undo(),
            "can_redo": self.history.can_redo(),
            "notice": self.notice,
            "window": !env.headless,
            "view": {
                "tab": self.tabs_summary(),
                "analysis": match self.analysis {
                    Some(super::Analysis::Timing) => "scope",
                    Some(super::Analysis::Truth) => "truth",
                    None => "none",
                },
            },
        });
        if let Some(settings) = analog {
            status["simulation"] = json!({
                "step_ns": settings.step_ns,
                "integration": integration_id(settings.integration),
            });
        } else {
            status["kernel"] = json!(kernel_id(self.kernel));
        }
        if sample_current {
            status["updates"] = json!(self.sample.updates);
            if let Some(sample) = &self.sample.analog {
                status["time_s"] = json!(sample.time);
                status["solver_error"] = json!(sample.error);
                status["floating_nodes"] = json!(sample.floating);
            } else {
                let signals = &self.sample.signals;
                status["conflicts"] = json!(signals.conflicts());
                status["oscillating"] = json!(signals.oscillating);
                status["clock_limited"] = json!(self.sample.clock_limited);
            }
        }
        let unsupported = self.circuit.unsupported();
        if unsupported > 0 {
            status["unsupported_parts"] = json!(unsupported);
        }
        Ok(status)
    }

    fn tool_new(&mut self, env: &Env<'_>, a: &Args) -> Reply {
        self.confirm_discard(a)?;
        let action = match text(a, "domain")?.unwrap_or("digital") {
            "digital" => Action::New,
            "analog" => Action::NewAnalog,
            other => return Err(format!("domain must be digital or analog, not `{other}`")),
        };
        self.perform(action, env.ctx);
        self.tool_status(env)
    }

    fn tool_open(&mut self, a: &Args) -> Reply {
        self.confirm_discard(a)?;
        let path = PathBuf::from(required_text(a, "path")?);
        let format = self.open_document(path)?;
        let sample_current = self.settle();
        let report = self
            .import_report
            .as_ref()
            .map(|(_, lines)| lines.as_slice())
            .unwrap_or_default();
        Ok(json!({
            "title": self.title,
            "format": format.name(),
            "domain": if self.circuit.analog.is_some() { "analog" } else { "digital" },
            "components": self.circuit.nodes.len(),
            "wires": self.circuit.wires.len(),
            "sample_current": sample_current,
            "import_report": report,
            "notice": self.notice,
        }))
    }

    fn tool_save(&mut self, a: &Args) -> Reply {
        let path = match text(a, "path")? {
            Some(path) => {
                let path = PathBuf::from(path);
                if path.extension().is_none() {
                    path.with_extension(crate::format::EXTENSION)
                } else {
                    path
                }
            }
            None => self
                .path
                .clone()
                .ok_or("This circuit has no file yet. Pass `path` to choose where to save it.")?,
        };
        if !path.is_absolute() {
            return Err("path must be absolute".into());
        }
        self.circuit.save(&path)?;
        self.title = document::file_title(&path);
        self.path = Some(path.clone());
        self.example = None;
        self.saved = self.circuit.clone();
        self.dirty_cache.set(Some(false));
        self.notice = Some("Circuit saved.".into());
        Ok(json!({"saved": path.display().to_string()}))
    }

    fn installed_browser(&mut self, library: ExampleLibrary) -> &mut Browser {
        match library {
            ExampleLibrary::Digital => &mut self.example_browser,
            ExampleLibrary::CircuitJs => &mut self.circuitjs_browser,
        }
    }

    fn tool_set_example_folder(&mut self, a: &Args) -> Reply {
        let source = required_text(a, "source")?;
        let library = installed_example_library(source)
            .ok_or("source must be digital-library or circuitjs-library")?;
        let folder = std::path::Path::new(required_text(a, "path")?);
        if !folder.is_absolute() {
            return Err("path must be absolute".into());
        }
        let total = self.installed_browser(library).choose_folder(folder)?;
        Ok(json!({"source": source, "folder": folder, "total": total}))
    }

    fn tool_list_examples(&mut self, a: &Args) -> Reply {
        let query = text(a, "query")?.unwrap_or_default().to_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();
        let matches = |title: &str, category: &str| {
            let haystack = format!("{title} {category}").to_lowercase();
            terms.iter().all(|term| haystack.contains(term))
        };
        let mut examples = Vec::new();
        let source = text(a, "source")?.unwrap_or("builtin");
        match source {
            "builtin" => {
                for &(category, group) in Example::GROUPS {
                    for example in group.iter().filter(|e| matches(e.title(), category)) {
                        examples.push(json!({
                            "id": format!("digital:{}", example.title()),
                            "title": example.title(),
                            "category": format!("Digital / {category}"),
                            "hint": example.hint(),
                        }));
                    }
                }
                if matches("RC filter with live scope", "Analog") {
                    examples.push(json!({
                        "id": "analog:rc",
                        "title": "RC filter with live scope",
                        "category": "Analog",
                    }));
                }
                for &(category, group) in crate::analog::examples::Example::GROUPS {
                    for example in group.iter().filter(|e| matches(e.title, category)) {
                        examples.push(json!({
                            "id": format!("analog:{}", example.id),
                            "title": example.title,
                            "category": format!("Analog / {category}"),
                        }));
                    }
                }
            }
            source => {
                let library = installed_example_library(source).ok_or_else(|| {
                    format!("source must be builtin, digital-library or circuitjs-library, not `{source}`")
                })?;
                let (revision, catalog) =
                    self.installed_browser(library).discover().ok_or_else(|| {
                        format!("No installed copy was found. {}", library.folder_hint())
                    })?;
                for (index, entry) in catalog.entries.iter().enumerate() {
                    if entry.matches(&terms) {
                        let id = if revision == 0 {
                            format!("{source}:{index}")
                        } else {
                            format!("{source}:{revision}:{index}")
                        };
                        examples.push(json!({
                            "id": id,
                            "title": entry.display_title,
                            "category": entry.display_category,
                        }));
                    }
                }
            }
        }
        let total = examples.len();
        let limit = index_or(a, "limit", 200)?;
        examples.truncate(limit);
        Ok(json!({"total": total, "examples": examples}))
    }

    fn tool_open_example(&mut self, env: &Env<'_>, a: &Args) -> Reply {
        self.confirm_discard(a)?;
        let id = required_text(a, "id")?;
        let (source, key) = id
            .split_once(':')
            .ok_or("id must come from list_examples")?;
        let unknown = || format!("no example `{id}`; list_examples gives the ids");
        let action = match source {
            "digital" => Action::Example(
                Example::GROUPS
                    .iter()
                    .flat_map(|(_, group)| group.iter().copied())
                    .find(|example| example.title() == key)
                    .ok_or_else(unknown)?,
            ),
            "analog" if key == "rc" => Action::RcExample,
            "analog" => Action::AnalogExample(
                crate::analog::examples::Example::GROUPS
                    .iter()
                    .flat_map(|(_, group)| group.iter().copied())
                    .find(|example| example.id == key)
                    .ok_or_else(unknown)?,
            ),
            source => {
                let library = installed_example_library(source).ok_or_else(unknown)?;
                let (revision, index) = key.split_once(':').unwrap_or(("0", key));
                let revision: u64 = revision.parse().map_err(|_| unknown())?;
                let index: usize = index.parse().map_err(|_| unknown())?;
                let (current_revision, catalog) = self
                    .installed_browser(library)
                    .discover()
                    .ok_or_else(unknown)?;
                if current_revision != revision {
                    return Err(
                        "The example library has changed. Use list_examples for fresh IDs.".into(),
                    );
                }
                if index >= catalog.entries.len() {
                    return Err(unknown());
                }
                Action::InstalledExample {
                    library,
                    index,
                    revision,
                }
            }
        };
        self.notice = None;
        self.perform(action, env.ctx);
        if let Some(notice) = self.notice.as_ref().filter(|n| n.starts_with("Could not")) {
            return Err(notice.clone());
        }
        let report = self.import_report.as_ref().map(|(_, lines)| lines.clone());
        let mut status = self.tool_status(env)?;
        if let Some(report) = report {
            status["import_report"] = json!(report);
        }
        Ok(status)
    }

    fn component_value(&self, circuit: &Circuit, index: usize, explicit: bool) -> Value {
        let node = &circuit.nodes[index];
        let mut value: Value = serde_json::from_str(&crate::format::component_json(node, explicit))
            .unwrap_or_else(|_| json!({}));
        value["index"] = json!(index);
        value["name"] = json!(node.name());
        value["pins"] = pins_value(node);
        if value.get("file").is_some() && let Some(module) = &node.module {
            value["file"] = json!(module.path.to_string_lossy());
        }
        if let Some(error) = &node.module_error {
            value["error"] = json!(error);
        }
        value
    }

    /// Listing reads only the requested items. For K explicit component indices and B bytes
    /// of serialized item data, time is O(K log(K + 1) + B) and space is O(K + B).
    fn tool_get_circuit(&self, a: &Args) -> Reply {
        let circuit = self.visible_circuit();
        let node_count = circuit.nodes.len();
        let wire_count = circuit.wires.len();
        let nodes = indices(a, "components", node_count)?;
        let component_page = circuit_page(a, "component_page", node_count)?;
        let wire_page = circuit_page(a, "wire_page", wire_count)?;
        let include_wires = a.get("wires").and_then(Value::as_bool).unwrap_or(true);
        if flag(a, "document") {
            if component_page.is_some() || wire_page.is_some() {
                return Err("Circuit pages apply to listing, not to document exports.".into());
            }
            return Ok(json!({"document": crate::format::encode_with_links(circuit)}));
        }
        if nodes.is_some() && component_page.is_some() {
            return Err("Choose either `components` or `component_page`.".into());
        }
        if !include_wires && wire_page.is_some() {
            return Err("`wire_page` requires `wires` to be enabled.".into());
        }

        let explicit = flag(a, "all_properties");
        let item = |index| self.component_value(circuit, index, explicit);
        let components: Vec<_> = match nodes {
            Some(nodes) => nodes.into_iter().map(item).collect(),
            None => component_page
                .clone()
                .unwrap_or(0..node_count)
                .map(item)
                .collect(),
        };
        let mut reply = json!({
            "domain": if circuit.analog.is_some() { "analog" } else { "digital" },
            "grid": crate::circuit::GRID,
            "component_count": node_count,
            "wire_count": wire_count,
            "components": components,
        });
        if let Some(page) = component_page
            && page.end < node_count
        {
            reply["next_component_offset"] = json!(page.end);
        }
        if include_wires {
            let range = wire_page.clone().unwrap_or(0..wire_count);
            reply["wires"] = circuit.wires[range.clone()]
                .iter()
                .map(|wire| json!([wire.0.0, wire.0.1, wire.1.0, wire.1.1]))
                .collect();
            if wire_page.is_some() {
                reply["wire_offset"] = json!(range.start);
                if range.end < wire_count {
                    reply["next_wire_offset"] = json!(range.end);
                }
            }
        }
        if let Some(view) = self.module_view() {
            reply["subcircuit_path"] = json!(view.path);
        }
        Ok(reply)
    }

    fn tool_list_components(&mut self, a: &Args) -> Reply {
        let analog = match text(a, "domain")? {
            Some("analog") => true,
            Some("digital") => false,
            None => self.circuit.analog.is_some(),
            Some(other) => return Err(format!("domain must be digital or analog, not `{other}`")),
        };
        let query = text(a, "query")?.unwrap_or_default().to_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();
        let mut components = Vec::new();
        for (category, kinds) in super::library::component_groups(analog) {
            for kind in kinds {
                let id = crate::format::kind_id(kind);
                let aliases = match kind {
                    Kind::Analog(part) => part.search_aliases(),
                    _ => "",
                };
                let haystack = format!("{category} {id} {} {aliases}", kind.name()).to_lowercase();
                if terms.iter().all(|term| haystack.contains(term)) {
                    components.push(json!({
                        "kind": id,
                        "name": kind.name(),
                        "category": category,
                        "description": kind.description(),
                    }));
                }
            }
        }
        if !analog {
            for chip in crate::chips::CATALOG.iter() {
                let haystack = format!(
                    "chip 74 {} {} {}",
                    chip.number,
                    chip.description,
                    chip.category()
                )
                .to_lowercase();
                if !terms.is_empty() && terms.iter().all(|term| haystack.contains(term)) {
                    components.push(json!({
                        "kind": "subcircuit",
                        "builtin": chip.number,
                        "name": chip.number,
                        "category": format!("Chips / {}", chip.category()),
                        "description": chip.description,
                    }));
                }
            }
        }
        Ok(json!({
            "domain": if analog { "analog" } else { "digital" },
            "components": components,
            "note": "74xx chips are listed when the query matches them; place one with \
                     {\"kind\": \"subcircuit\", \"builtin\": number}.",
        }))
    }

    fn tool_describe_component(&self, a: &Args) -> Reply {
        let kind = text(a, "kind")?;
        let builtin = text(a, "builtin")?;
        let Some(kinds) = a.get("kinds").filter(|value| !value.is_null()) else {
            return self.describe_kind(kind.ok_or("Supply `kind` or `kinds`.")?, builtin, true);
        };
        if kind.is_some() || builtin.is_some() {
            return Err("Choose `kind` with optional `builtin`, or `kinds`.".into());
        }
        let kinds = kinds
            .as_array()
            .filter(|kinds| (1..=64).contains(&kinds.len()))
            .ok_or("`kinds` needs 1 to 64 component kinds.")?;
        let descriptions = kinds
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let result = if let Some(kind) = entry.as_str() {
                    self.describe_kind(kind, None, false)
                } else if let Some(entry) = entry.as_object()
                    && entry
                        .keys()
                        .all(|key| matches!(key.as_str(), "kind" | "builtin"))
                {
                    self.describe_kind(
                        required_text(entry, "kind")?,
                        text(entry, "builtin")?,
                        false,
                    )
                } else {
                    Err("Choose a kind string or an object with kind and optional builtin.".into())
                };
                result.map_err(|message| format!("kinds[{index}]: {message}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"components": descriptions}))
    }

    fn describe_kind(&self, kind: &str, builtin: Option<&str>, legacy: bool) -> Reply {
        if builtin.is_some() && kind != "subcircuit" {
            return Err("`builtin` requires kind subcircuit.".into());
        }
        let mut component = json!({"kind": kind, "at": [0, 0]});
        if let Some(builtin) = builtin {
            component["builtin"] = json!(builtin);
        }
        let (node, mut properties) =
            crate::format::component_properties(component).map_err(component_error)?;
        let circuit = Circuit {
            nodes: vec![node],
            ..Circuit::default()
        };
        let mut value = self.component_value(&circuit, 0, true);
        let node = &circuit.nodes[0];
        let applicable = component_property_keys(node);
        properties.retain(|key, _| applicable.contains(key.as_str()));
        for (key, schema) in &mut properties {
            if key == "label" {
                schema["description"] = json!("Omit to assign a label from the component library.");
            } else if let Some(default) = value.get(key) {
                schema["default"] = default.clone();
            }
        }
        if node.kind == Kind::Clock {
            // MCP placement starts a new clock in timed mode unless specified.
            properties.get_mut("realtime").unwrap()["default"] = json!(true);
        }
        if node.kind == Kind::Subcircuit
            && let Some(builtin) = builtin
        {
            properties.get_mut("builtin").unwrap()["default"] = json!(builtin);
        }
        if legacy {
            value.as_object_mut().unwrap().remove("index");
            value["note"] = json!(
                "The top-level defaults include stored fields. property_schema lists applicable inputs. Pins are positions for a part at [0, 0]."
            );
        } else {
            value = json!({
                "kind": value["kind"],
                "name": value["name"],
                "pins": value["pins"],
            });
            if let Some(builtin) = builtin {
                value["builtin"] = json!(builtin);
            }
        }
        value["description"] = json!(node.kind.description());
        value["property_schema"] = json!({
            "type": "object", "properties": properties, "additionalProperties": false,
        });
        Ok(value)
    }

    /// The open circuit as a native document.
    pub fn mcp_document(&self) -> String {
        self.definition_tabs.active().map_or_else(
            || crate::format::encode_with_links(&self.circuit),
            |edit| edit.editor.mcp_document(),
        )
    }

    fn tabs_summary(&self) -> Value {
        json!({
            "active": self.active_tab(),
            "titles": self.tab_titles(),
        })
    }
}

// ---------------------------------------------------------------------------
// Argument and value helpers
// ---------------------------------------------------------------------------

fn component_property_keys(node: &Node) -> std::collections::BTreeSet<&'static str> {
    use super::inspector::Row;

    let mut keys = std::collections::BTreeSet::from(["label", "at", "rotation", "mirrored"]);
    let kind = node.kind;
    if let Kind::Analog(part) = kind {
        keys.extend(["caption", "captionValue", "geometry"]);
        if part.parameter().is_some() {
            keys.insert("value");
        }
        if part.periodic() {
            keys.insert("frequency");
        }
        if part.has_series_resistance() {
            keys.insert("seriesResistance");
        }
        if !part.extras().is_empty() {
            keys.insert("extra");
        }
        if part.mechanical() || part == crate::analog::Part::Switch {
            keys.insert("initial");
        }
        if part == crate::analog::Part::Spdt {
            keys.insert("throws");
        }
        if part.is_flip_flop() {
            keys.insert("controls");
        }
        if part.is_gate() && part != crate::analog::Part::NotGate {
            keys.insert("inputs");
        }
        if part == crate::analog::Part::ConfigurableOpAmp {
            keys.insert("opAmp");
        }
        if part.semiconductor_family().is_some() {
            keys.insert("semiconductor");
        }
        keys.extend(part.structure().iter().map(|field| field.key));
        return keys;
    }
    keys.extend(
        Row::ORDER
            .iter()
            .flat_map(|row| row.native_fields(node))
            .copied(),
    );
    if kind.read_only_memory() {
        keys.extend(["rom", "programMemory"]);
    }
    if kind.writable_memory() {
        keys.insert("ram");
    }
    match kind {
        Kind::Subcircuit => keys.extend(["builtin", "definition", "file", "parameters", "symbol"]),
        Kind::Input | Kind::Output | Kind::Clock => keys.extend(["pinNumber", "portId"]),
        Kind::Constant => {
            keys.insert("parameterId");
        }
        Kind::Other => keys.extend(["element", "unsupportedOptions"]),
        Kind::Test => {
            keys.insert("testData");
        }
        Kind::Mux | Kind::Demux | Kind::Decoder => {
            keys.insert("selectActiveLow");
        }
        Kind::Register
        | Kind::RegisterBank
        | Kind::Counter
        | Kind::CounterPreset
        | Kind::ShiftRegister => {
            keys.insert("enable");
        }
        _ => {}
    }
    if kind.fan_in() {
        keys.extend(["invertedPins", "invertOutput", "wide"]);
    }
    keys
}

fn installed_example_library(source: &str) -> Option<ExampleLibrary> {
    match source {
        "digital-library" => Some(ExampleLibrary::Digital),
        "circuitjs-library" => Some(ExampleLibrary::CircuitJs),
        _ => None,
    }
}

fn flag(a: &Args, key: &str) -> bool {
    a.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn text<'a>(a: &'a Args, key: &str) -> Result<Option<&'a str>, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(format!("`{key}` must be a string")),
    }
}

fn required_text<'a>(a: &'a Args, key: &str) -> Result<&'a str, String> {
    text(a, key)?.ok_or_else(|| format!("missing `{key}`"))
}

fn integer(value: &Value, what: &str) -> Result<i64, String> {
    value
        .as_i64()
        .or_else(|| {
            value
                .as_f64()
                .filter(|v| v.fract() == 0.0)
                .map(|v| v as i64)
        })
        .ok_or_else(|| format!("{what} must be an integer"))
}

fn index_or(a: &Args, key: &str, default: usize) -> Result<usize, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => usize::try_from(integer(value, &format!("`{key}`"))?)
            .map_err(|_| format!("`{key}` must not be negative")),
    }
}

fn circuit_page(a: &Args, key: &str, count: usize) -> Result<Option<Range<usize>>, String> {
    let Some(value) = a.get(key).filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let page = value
        .as_object()
        .ok_or_else(|| format!("`{key}` must be an object"))?;
    let start = index_or(page, "offset", 0)
        .map_err(|error| format!("{key}: {error}"))?
        .min(count);
    let limit = index_or(page, "limit", 128).map_err(|error| format!("{key}: {error}"))?;
    if !(1..=4096).contains(&limit) {
        return Err(format!("`{key}.limit` must be between 1 and 4096."));
    }
    Ok(Some(start..start.saturating_add(limit).min(count)))
}

fn coordinate(value: &Value) -> Result<i32, String> {
    let value = integer(value, "a coordinate")?;
    i32::try_from(value)
        .ok()
        .filter(|&v| i64::from(v).abs() <= crate::format::MAX_COORDINATE)
        .ok_or_else(|| "coordinates must be within ±10,000,000".into())
}

fn point(value: &Value) -> Result<Point, String> {
    match value.as_array().map(Vec::as_slice) {
        Some([x, y]) => Ok(Point(coordinate(x)?, coordinate(y)?)),
        _ => Err(format!("expected a point [x, y], not {value}")),
    }
}

fn node_index(value: &Value, len: usize) -> Result<usize, String> {
    usize::try_from(integer(value, "a component index")?)
        .ok()
        .filter(|&index| index < len)
        .ok_or_else(|| format!("no component {value}; the circuit has {len}"))
}

/// A list of distinct, sorted indices below `len`.
fn indices(a: &Args, key: &str, len: usize) -> Result<Option<Vec<usize>>, String> {
    let Some(value) = a.get(key).filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let items = value
        .as_array()
        .ok_or_else(|| format!("`{key}` must be an array of indices"))?;
    let mut list = items
        .iter()
        .map(|item| {
            usize::try_from(integer(item, "an index")?)
                .ok()
                .filter(|&index| index < len)
                .ok_or_else(|| format!("`{key}` has no item {item}; there are {len}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    list.sort_unstable();
    list.dedup();
    Ok(Some(list))
}

fn pins_value(node: &Node) -> Value {
    node.positioned_pins()
        .enumerate()
        .map(|(index, (pin, at))| {
            let mut value = json!({
                "pin": index,
                "name": node.pin_name(&pin),
                "at": [at.0, at.1],
            });
            // An analog terminal has no direction.
            if !matches!(node.kind, Kind::Analog(_)) {
                value["direction"] = json!(if pin.output { "output" } else { "input" });
            }
            if let Some(bits) = pin.bits {
                value["bits"] = json!(bits);
            }
            value
        })
        .collect()
}

fn signal_value(signal: Signal) -> Value {
    match signal {
        Signal::Bits(value, width) => {
            json!({"value": value, "bits": width, "text": signal.display()})
        }
        Signal::Z => json!({"state": "Z", "text": "high impedance"}),
        Signal::Unknown => json!({"state": "X", "text": "unknown"}),
        Signal::Conflict => json!({"state": "conflict", "text": "conflicting drivers"}),
        Signal::PartialBus {
            value,
            driven,
            width,
        } => {
            json!({"state": "partial", "value": value, "driven_mask": driven, "bits": width, "text": signal.display()})
        }
    }
}

fn kernel_id(kernel: Kernel) -> &'static str {
    match kernel {
        Kernel::Dirty => "changedSignals",
        Kernel::Planned => "combinationalPlan",
        Kernel::FullScan => "fullScan",
        Kernel::Execute => "execute",
    }
}

fn integration_id(integration: crate::analog::Integration) -> &'static str {
    use crate::analog::Integration;
    match integration {
        Integration::Trapezoidal => "trapezoidal",
        Integration::BackwardEuler => "backwardEuler",
        Integration::ExactRcRl => "hybrid",
    }
}

/// Reads one component in the native document encoding.
fn node_from_json(analog: bool, component: Value) -> Result<Node, String> {
    let document = json!({
        "format": crate::format::FORMAT,
        "version": crate::format::VERSION,
        "domain": if analog { "analog" } else { "digital" },
        "components": [component],
    });
    let mut circuit = Circuit::from_json(&document.to_string()).map_err(component_error)?;
    circuit
        .nodes
        .pop()
        .ok_or_else(|| "the component could not be read".into())
}

/// A codec error about a component read on its own. The codec numbers it
/// as the first of its document, which is not its index in the circuit.
fn component_error(error: String) -> String {
    let error = error.replace(" on component 1 (", " on this component (");
    if error.starts_with("Unknown property") {
        format!("{error} describe_component lists the properties of a kind.")
    } else if error.starts_with("Unknown component kind") {
        format!("{error} list_components gives the kinds.")
    } else {
        error
    }
}

fn selected_region(nodes: Vec<usize>, wires: Vec<usize>) -> super::Region {
    super::Region { nodes, wires }
}

fn select_one(index: usize) -> Option<Selected> {
    Some(Selected::Node(index))
}

#[cfg(test)]
mod tests;
