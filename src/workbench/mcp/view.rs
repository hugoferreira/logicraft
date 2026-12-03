//! Tools that change what the window shows, and screenshots of it.
use super::{
    Args, Env, Outcome, Reply, index_or, indices, node_index, point, selected_region, text,
};
use crate::circuit::Point;
use crate::render::paint::CanvasBackground;
use crate::render::snapshot;
use crate::workbench::{
    Analysis, Circuit, ComponentFinder, Region, Selected, Tool, Workbench, analog_ui::ELECTRON_SPEED,
    configure, shortcuts::keyboard_shortcuts,
};
use eframe::egui::{self, Context, Pos2, Rect, Vec2, pos2};
use serde_json::{Value, json};
use std::path::PathBuf;

const SCREENSHOT_POINTS: std::ops::RangeInclusive<f64> = 480.0..=4096.0;
/// Frames drawn before the captured one.
const WARMUP_FRAMES: u32 = 2;
const SCREENSHOT_SCALE: std::ops::RangeInclusive<f64> = 0.5..=3.0;
const MAX_FINDER_RESULTS: usize = 4096;

pub(super) fn background_id(background: CanvasBackground) -> &'static str {
    match background {
        CanvasBackground::Dotted => "dotted",
        CanvasBackground::Grid => "grid",
        CanvasBackground::None => "none",
    }
}

pub(super) const VOLTAGE_DISPLAY: &str = "voltage";
pub(super) const ELECTRON_DISPLAY: &str = "electrons";

#[derive(Default)]
struct AnalogDisplayOptions {
    electrons: Option<bool>,
    show_voltage: Option<bool>,
    speed: Option<f32>,
}

impl AnalogDisplayOptions {
    fn parse(value: &Value) -> Result<Self, String> {
        let fields = value
            .as_object()
            .ok_or("analog_display must be an object")?;
        let mut options = Self::default();
        for (key, value) in fields {
            match key.as_str() {
                "mode" => {
                    options.electrons = Some(match value.as_str() {
                        Some(VOLTAGE_DISPLAY) => false,
                        Some(ELECTRON_DISPLAY) => true,
                        _ => return Err("analog_display.mode must be voltage or electrons".into()),
                    });
                }
                "show_voltage" => {
                    options.show_voltage = Some(
                        value
                            .as_bool()
                            .ok_or("analog_display.show_voltage must be a boolean")?,
                    );
                }
                "speed" => {
                    let speed = value
                        .as_f64()
                        .ok_or("analog_display.speed must be a number")?;
                    let range =
                        f64::from(*ELECTRON_SPEED.start())..=f64::from(*ELECTRON_SPEED.end());
                    if !range.contains(&speed) {
                        return Err(format!(
                            "analog_display.speed must be between {} and {}",
                            range.start(),
                            range.end()
                        ));
                    }
                    options.speed = Some(speed as f32);
                }
                _ => return Err("analog_display only accepts mode, show_voltage and speed".into()),
            }
        }
        Ok(options)
    }
}

pub(super) fn tool_keyboard_shortcuts() -> Value {
    let shortcuts: Vec<_> = keyboard_shortcuts()
        .map(|(action, keys)| json!({"action": action, "keys": keys}))
        .collect();
    json!({"shortcuts": shortcuts})
}

impl Workbench {
    pub(super) fn tool_set_view(&mut self, a: &Args) -> Reply {
        let select = a.get("select").and_then(Value::as_object);
        let all = select.and_then(|fields| fields.get("all"));
        let select_all = match all {
            Some(value) => value.as_bool().ok_or("select.all must be a boolean")?,
            None => false,
        };
        if select_all
            && select.is_some_and(|fields| {
                fields.contains_key("components") || fields.contains_key("wires")
            })
        {
            return Err("select.all cannot be combined with components or wires.".into());
        }
        let tab = a
            .get("tab")
            .filter(|value| !value.is_null())
            .map(|value| {
                node_index(value, self.tab_len())
                    .map_err(|_| format!("tab must be below {}", self.tab_len()))
            })
            .transpose()?
            .unwrap_or_else(|| self.active_tab());
        let resolve = |circuit: &Circuit, path: &[usize], value: &Value| {
            if let Some(at) = value.get("path")
                && super::netlist::scope_path(self.circuit(), at)?.0 != path
            {
                return Err("The component reference belongs to a different subcircuit.".into());
            }
            super::netlist::component_index(circuit, value)
        };
        let mut active = tab;
        let mut circuit = self.circuit_in_tab(tab);
        let mut path = self.instance_path_in_tab(tab).to_vec();
        let open = a
            .get("open_subcircuit")
            .filter(|value| !value.is_null())
            .map(|value| resolve(circuit, &path, value))
            .transpose()?;
        if let Some(index) = open {
            path.push(index);
            let node = &circuit.nodes[index];
            let module = node
                .module
                .as_deref()
                .filter(|_| node.module_usable())
                .ok_or_else(|| format!("component {index} is not a usable subcircuit"))?;
            if let Some(existing) = self.module_tab_index(tab, index) {
                active = existing;
                circuit = self.circuit_in_tab(existing);
            } else {
                active = self.tab_len();
                circuit = &module.circuit;
            }
        }
        let close = a.get("close_tab").and_then(Value::as_bool) == Some(true);
        if close {
            // Closing an active tab returns to its immediate predecessor. A new tab is appended.
            let previous = active
                .checked_sub(1)
                .ok_or("The main tab cannot be closed.")?;
            circuit = self.circuit_in_tab(previous);
            path = self.instance_path_in_tab(previous).to_vec();
        }
        let background = text(a, "canvas_background")?
            .map(|id| {
                CanvasBackground::OPTIONS
                    .into_iter()
                    .map(|(background, _)| background)
                    .find(|&background| id == background_id(background))
                    .ok_or("canvas_background must be dotted, grid or none")
            })
            .transpose()?;
        let analog_display = a
            .get("analog_display")
            .filter(|value| !value.is_null())
            .map(|value| {
                if circuit.analog.is_none() {
                    return Err("analog_display applies to analog circuits.".into());
                }
                AnalogDisplayOptions::parse(value)
            })
            .transpose()?;
        let focus = a
            .get("focus_component")
            .filter(|value| !value.is_null())
            .map(|value| resolve(circuit, &path, value))
            .transpose()?;
        let analysis = match text(a, "analysis")? {
            Some("scope") => Some(Some(Analysis::Timing)),
            Some("truth") if self.circuit().analog.is_none() => Some(Some(Analysis::Truth)),
            Some("truth") => return Err("Truth tables apply to digital circuits.".into()),
            Some("none") => Some(None),
            Some(other) => {
                return Err(format!(
                    "analysis must be scope, truth or none, not `{other}`"
                ));
            }
            None => None,
        };
        let signals_tab = match text(a, "inspector")? {
            Some("signals") => Some(true),
            Some("properties") => Some(false),
            Some(other) => {
                return Err(format!(
                    "inspector must be signals or properties, not `{other}`"
                ));
            }
            None => None,
        };
        let tool = match text(a, "tool")? {
            Some("select") => Some(Tool::Select),
            Some("wire") => Some(Tool::Wire),
            Some("pan") => Some(Tool::Pan),
            Some(other) => return Err(format!("tool must be select, wire or pan, not `{other}`")),
            None => None,
        };
        let mut panels = self.panels;
        if let Some(fields) = a.get("panels").and_then(Value::as_object) {
            for (name, shown) in fields {
                let shown = shown
                    .as_bool()
                    .ok_or_else(|| format!("panels.{name} must be true or false"))?;
                let panel = match name.as_str() {
                    "library" => &mut panels.library,
                    "inspector" => &mut panels.inspector,
                    "status" => &mut panels.status,
                    "map" => &mut panels.map,
                    "controls" => &mut panels.controls,
                    other => return Err(format!("there is no panel `{other}`")),
                };
                *panel = shown;
            }
        }
        if let Some(show) = a.get("show_symbol_labels").and_then(Value::as_bool) {
            panels.show_symbol_labels = show;
        }
        if let Some(show) = a.get("thick_bus_wires").and_then(Value::as_bool) {
            panels.thick_bus_wires = show;
        }
        if let Some(show) = a.get("show_bus_widths").and_then(Value::as_bool) {
            panels.show_bus_widths = show;
        }
        let selection = if let Some(select) = select.filter(|_| !select_all) {
            let mut nodes = select.get("components").filter(|value| !value.is_null()).map(|value| {
                value.as_array().ok_or("Expected component references.")?.iter()
                    .map(|reference| resolve(circuit, &path, reference))
                    .collect::<Result<Vec<_>, _>>()
            }).transpose()?.unwrap_or_default();
            nodes.sort_unstable();
            nodes.dedup();
            let wires = indices(select, "wires", circuit.wires.len())?.unwrap_or_default();
            Some((nodes, wires))
        } else {
            None
        };
        let zoom = a.get("zoom").and_then(Value::as_f64);
        if zoom.is_some_and(|zoom| !(zoom.is_finite() && zoom > 0.0)) {
            return Err("zoom must be positive".into());
        }
        let center = a
            .get("center")
            .filter(|value| !value.is_null())
            .map(point)
            .transpose()?;

        // Switching views and tools can release controls or reset scope captures.
        // Apply those actions only after every argument has been checked.
        self.switch_tab(tab);
        if let Some(index) = open {
            self.inspect_module_tab(index);
        }
        if close {
            self.close_active_view();
        }
        if let Some(mode) = analysis {
            self.set_analysis_mode(mode);
        }
        if let Some(signals) = signals_tab {
            self.signals_tab = signals;
        }
        if let Some(tool) = tool {
            self.change_tool(tool);
        }
        self.panels = panels;
        if select_all {
            self.select_region(Region::all(self.visible_circuit()));
        } else if let Some((nodes, wires)) = selection {
            self.change_tool(Tool::Select);
            match (&nodes[..], &wires[..]) {
                ([], []) => self.select(None),
                ([index], []) => self.select(Some(Selected::Node(*index))),
                ([], [index]) => self.select(Some(Selected::Wire(*index))),
                _ => self.select_region(selected_region(nodes, wires)),
            }
        }
        if let Some(zoom) = zoom {
            self.zoom_centered(zoom as f32 / self.zoom);
        }
        if let Some(Point(x, y)) = center {
            self.fit = false;
            self.pan = -pos2(x as f32, y as f32).to_vec2() * self.zoom;
        }
        if a.get("fit").and_then(Value::as_bool) == Some(true) {
            self.fit = true;
        }
        if let Some(index) = focus {
            self.finder = None;
            self.center_node(index);
        }
        if let Some(background) = background {
            self.panels.background = background;
        }
        if let Some(options) = analog_display {
            if let Some(show_voltage) = options.show_voltage {
                self.electron_display.show_voltage = show_voltage;
            }
            if let Some(speed) = options.speed {
                self.electron_display.speed = speed;
            }
            if let Some(electrons) = options.electrons {
                self.set_electron_display(electrons);
            }
        }
        let analog_display = self.circuit().analog.as_ref().map(|_| {
            json!({
                "mode": if self.electron_display.enabled {
                    ELECTRON_DISPLAY
                } else {
                    VOLTAGE_DISPLAY
                },
                "show_voltage": self.electron_display.show_voltage,
                "speed": self.electron_display.speed,
            })
        });
        let selection = self.selection();
        Ok(json!({
            "tabs": self.tab_titles(),
            "active_tab": self.active_tab(),
            "read_only": self.module_view().is_some(),
            "analysis": match self.analysis {
                Some(Analysis::Timing) => "scope",
                Some(Analysis::Truth) => "truth",
                None => "none",
            },
            "zoom": self.zoom,
            "fit": self.fit,
            "show_symbol_labels": self.panels.show_symbol_labels,
            "thick_bus_wires": self.panels.thick_bus_wires,
            "show_bus_widths": self.panels.show_bus_widths,
            "canvas_background": background_id(self.panels.background),
            "analog_display": analog_display,
            "selection": {"components": selection.nodes, "wires": selection.wires},
            "panels": {
                "library": self.panels.library,
                "inspector": self.panels.inspector,
                "status": self.panels.status,
                "map": self.panels.map,
                "controls": self.panels.controls,
            },
        }))
    }

    pub(super) fn tool_find_component(&self, a: &Args) -> Reply {
        let query = text(a, "query")?.unwrap_or_default();
        let offset = index_or(a, "offset", 0)?;
        let limit = index_or(a, "limit", 64)?.min(MAX_FINDER_RESULTS);
        let mut matches = Vec::new();
        let mut count = 0;
        for (index, node) in ComponentFinder::matching(&self.visible_circuit().nodes, query) {
            if count >= offset && matches.len() < limit {
                matches.push(json!({
                    "index": index,
                    "label": node.display_label(),
                    "name": node.name(),
                    "kind": crate::format::kind_id(node.kind),
                    "at": [node.pos.0, node.pos.1],
                }));
            }
            count += 1;
        }
        Ok(json!({
            "count": count,
            "offset": offset,
            "matches": matches,
            "active_tab": self.active_tab(),
            "subcircuit_path": self.module_view().map(|view| &view.path),
        }))
    }

    pub(super) fn tool_next_conflict(&mut self) -> Reply {
        if self.circuit().analog.is_some() {
            return Err("Next conflict applies to digital circuit tabs.".into());
        }
        if !self.settle() {
            return Err("Timed out waiting for the current simulation frame.".into());
        }
        let scope = self.view_scope().ok_or("The active subcircuit instance is not simulated.")?;
        let point = self.next_conflict();
        let selection = self.selection();
        let mut reply = json!({
            "at": point.map(|Point(x, y)| [x, y]),
            "issue": point.and_then(|point| self.sample.signals.scoped_issue(scope, point)),
            "selection": {"components": selection.nodes, "wires": selection.wires},
        });
        if let Some(view) = self.module_view() {
            reply["subcircuit_path"] = json!(view.path);
        }
        Ok(reply)
    }

    pub(super) fn tool_view_tabs(&mut self, a: &Args) -> Reply {
        let action = text(a, "action")?.unwrap_or("list");
        let title = text(a, "title")?;
        if action != "rename" && title.is_some() {
            return Err("`title` applies only when renaming a view tab.".into());
        }
        let tab = a.get("tab").filter(|value| !value.is_null());
        if action == "list" && tab.is_some() {
            return Err("`tab` applies only when changing a view tab.".into());
        }
        let target = tab
            .map(|value| {
                node_index(value, self.tab_len())
                    .map_err(|_| format!("No view tab {value}; there are {} tabs.", self.tab_len()))
            })
            .transpose()?
            .unwrap_or_else(|| self.active_tab());
        match action {
            "list" => {}
            "rename" => {
                let title = title.ok_or("Renaming a view tab requires `title`.")?;
                if title.contains(['\r', '\n']) {
                    return Err("A view tab title must be a single line.".into());
                }
                self.rename_tab(target, title);
            }
            "duplicate" => self.duplicate_tab(target),
            "close" => {
                if !self.close_tab(target) {
                    return Err("The main tab cannot be closed.".into());
                }
            }
            _ => return Err("action must be list, rename, duplicate or close".into()),
        }
        Ok(self.tabs_summary())
    }

    pub(super) fn tool_screenshot(&mut self, env: &Env<'_>, a: &Args) -> Result<Outcome, String> {
        let gpu = env
            .gpu
            .as_ref()
            .ok_or("No graphics device is available to draw the screenshot.")?;
        let dimension = |key: &str, default: f32| -> Result<f32, String> {
            match a.get(key).and_then(Value::as_f64) {
                None => Ok(default),
                Some(value) if SCREENSHOT_POINTS.contains(&value) => Ok(value as f32),
                Some(_) => Err(format!(
                    "{key} must be {} to {}",
                    SCREENSHOT_POINTS.start(),
                    SCREENSHOT_POINTS.end()
                )),
            }
        };
        let requested_size = Vec2::new(
            dimension("width", snapshot::WINDOW_SIZE[0])?,
            dimension("height", snapshot::WINDOW_SIZE[1])?,
        );
        let scale = match a.get("scale").and_then(Value::as_f64) {
            None => 1.0,
            Some(scale) if SCREENSHOT_SCALE.contains(&scale) => scale as f32,
            Some(_) => return Err("scale must be 0.5 to 3".into()),
        };
        // The window's panels and toolbars need the desktop minimum size.
        // Fit that layout into a small capture with a uniform pixel scale.
        let [min_width, min_height] = snapshot::MIN_WINDOW_SIZE;
        let layout_scale = (requested_size.x / min_width)
            .min(requested_size.y / min_height)
            .min(1.0);
        let layout_size = requested_size / layout_scale;
        let pixels_per_point = scale * layout_scale;
        // Round at the requested scale before converting back to points so
        // fractional sizes keep the same pixel dimensions as regular captures.
        let size = (requested_size * scale).round() / pixels_per_point;
        let path = text(a, "path")?.map(PathBuf::from);
        if path.as_ref().is_some_and(|path| !path.is_absolute()) {
            return Err("path must be absolute".into());
        }
        // The canvas on screen belongs to the innermost open definition edit.
        let view = self.innermost_editor();
        view.require_current_sample()?;

        // The capture draws into its own context at its own size. Keep the
        // window's camera and textures as they were.
        let camera = (view.pan, view.zoom, view.fit, view.canvas_bounds);
        if a.get("fit")
            .and_then(Value::as_bool)
            .unwrap_or(env.headless)
        {
            view.fit = true;
        }
        view.matrix_textures.get_mut().clear();
        let capture = Context::default();
        configure(&capture);
        let time = env.scope_time();
        let frame = |editor: &mut Self, time: f64| {
            let mut raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, layout_size)),
                time: Some(time),
                focused: true,
                ..Default::default()
            };
            if let Some(viewport) = raw.viewports.get_mut(&egui::ViewportId::ROOT) {
                viewport.native_pixels_per_point = Some(pixels_per_point);
            }
            capture.run_ui(raw, |ui| editor.draw(ui))
        };
        // The first passes measure the layout and fit the canvas. The
        // renderer needs the textures every pass allocated.
        let mut output = frame(self, time);
        for pass in 1..=WARMUP_FRAMES {
            let mut next = frame(self, time + f64::from(pass) / 60.0);
            for (id, deltas) in next.textures_delta.set.drain() {
                output
                    .textures_delta
                    .set
                    .entry(id)
                    .or_default()
                    .extend(deltas);
            }
            next.textures_delta.set = std::mem::take(&mut output.textures_delta.set);
            output = next;
        }
        let result = snapshot::render_png(&gpu.device, &gpu.queue, &capture, output, size);
        let view = self.innermost_editor();
        view.matrix_textures.get_mut().clear();
        if !env.headless {
            (view.pan, view.zoom, view.fit, view.canvas_bounds) = camera;
        }
        let (png, [width, height]) = result?;
        let mut caption = format!(
            "{width} × {height} px screenshot of “{}”{}",
            view.title,
            if view.running {
                ", simulation running"
            } else {
                ", simulation paused"
            }
        );
        if let Some(path) = path {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(&path, &png).map_err(|error| error.to_string())?;
            caption.push_str(&format!(". Saved to {}", path.display()));
        }
        Ok(Outcome::Image(png, caption))
    }
}
