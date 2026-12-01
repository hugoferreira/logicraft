//! Tools that change what the window shows, and screenshots of it.
use super::{Args, Env, Outcome, Reply, index_or, indices, node_index, point, selected_region, text};
use crate::circuit::Point;
use crate::render::snapshot;
use crate::workbench::{Analysis, ComponentFinder, Selected, Tool, Workbench, configure};
use eframe::egui::{self, Context, Pos2, Rect, Vec2, pos2};
use serde_json::{Value, json};
use std::path::PathBuf;

const SCREENSHOT_POINTS: std::ops::RangeInclusive<f64> = 480.0..=4096.0;
/// Frames drawn before the captured one.
const WARMUP_FRAMES: u32 = 2;
const SCREENSHOT_SCALE: std::ops::RangeInclusive<f64> = 0.5..=3.0;
const MAX_FINDER_RESULTS: usize = 4096;

impl Workbench {
    pub(super) fn tool_set_view(&mut self, a: &Args) -> Reply {
        if let Some(tab) = a.get("tab").filter(|value| !value.is_null()) {
            let tab = node_index(tab, self.tab_len())
                .map_err(|_| format!("tab must be below {}", self.tab_len()))?;
            self.switch_tab(tab);
        }
        if let Some(component) = a.get("open_subcircuit").filter(|value| !value.is_null()) {
            let circuit = self.visible_circuit();
            let index = node_index(component, circuit.nodes.len())?;
            if !circuit.nodes[index].module_usable() {
                return Err(format!("component {index} is not a usable subcircuit"));
            }
            self.inspect_module_tab(index);
        }
        if a.get("close_tab").and_then(Value::as_bool) == Some(true) && !self.close_active_view() {
            return Err("The main tab cannot be closed.".into());
        }
        let focus = a
            .get("focus_component")
            .filter(|value| !value.is_null())
            .map(|value| node_index(value, self.visible_circuit().nodes.len()))
            .transpose()?;
        if let Some(analysis) = text(a, "analysis")? {
            let mode = match analysis {
                "scope" => Some(Analysis::Timing),
                "truth" if self.circuit.analog.is_none() => Some(Analysis::Truth),
                "truth" => return Err("Truth tables apply to digital circuits.".into()),
                "none" => None,
                other => {
                    return Err(format!(
                        "analysis must be scope, truth or none, not `{other}`"
                    ));
                }
            };
            self.set_analysis_mode(mode);
        }
        if let Some(tab) = text(a, "inspector")? {
            self.signals_tab = match tab {
                "signals" => true,
                "properties" => false,
                other => {
                    return Err(format!(
                        "inspector must be signals or properties, not `{other}`"
                    ));
                }
            };
        }
        if let Some(tool) = text(a, "tool")? {
            self.change_tool(match tool {
                "select" => Tool::Select,
                "wire" => Tool::Wire,
                "pan" => Tool::Pan,
                other => return Err(format!("tool must be select, wire or pan, not `{other}`")),
            });
        }
        if let Some(panels) = a.get("panels").and_then(Value::as_object) {
            for (name, shown) in panels {
                let shown = shown
                    .as_bool()
                    .ok_or_else(|| format!("panels.{name} must be true or false"))?;
                let panel = match name.as_str() {
                    "library" => &mut self.panels.library,
                    "inspector" => &mut self.panels.inspector,
                    "status" => &mut self.panels.status,
                    "map" => &mut self.panels.map,
                    "controls" => &mut self.panels.controls,
                    other => return Err(format!("there is no panel `{other}`")),
                };
                *panel = shown;
            }
        }
        if let Some(show) = a.get("show_symbol_labels").and_then(Value::as_bool) {
            self.panels.show_symbol_labels = show;
        }
        if let Some(select) = a.get("select").and_then(Value::as_object) {
            let circuit = self.visible_circuit();
            let nodes = indices(select, "components", circuit.nodes.len())?.unwrap_or_default();
            let wires = indices(select, "wires", circuit.wires.len())?.unwrap_or_default();
            self.change_tool(Tool::Select);
            match (&nodes[..], &wires[..]) {
                ([], []) => self.select(None),
                ([index], []) => self.select(Some(Selected::Node(*index))),
                ([], [index]) => self.select(Some(Selected::Wire(*index))),
                _ => self.select_region(selected_region(nodes, wires)),
            }
        }
        if let Some(zoom) = a.get("zoom").and_then(Value::as_f64) {
            if !(zoom.is_finite() && zoom > 0.0) {
                return Err("zoom must be positive".into());
            }
            self.fit = false;
            self.zoom_centered(zoom as f32 / self.zoom);
        }
        if let Some(center) = a.get("center").filter(|value| !value.is_null()) {
            let at = point(center)?;
            self.fit = false;
            self.pan = -pos2(at.0 as f32, at.1 as f32).to_vec2() * self.zoom;
        }
        if a.get("fit").and_then(Value::as_bool) == Some(true) {
            self.fit = true;
        }
        if let Some(index) = focus {
            self.finder = None;
            self.center_node(index);
        }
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
        if self.circuit.analog.is_some() || self.module_view().is_some() {
            return Err("Next conflict applies to top-level digital circuit tabs.".into());
        }
        if !self.settle() {
            return Err("Timed out waiting for the current simulation frame.".into());
        }
        let point = self.next_conflict();
        let selection = self.selection();
        Ok(json!({
            "at": point.map(|Point(x, y)| [x, y]),
            "issue": point.and_then(|point| self.sample.signals.issue_at(point)),
            "selection": {"components": selection.nodes, "wires": selection.wires},
        }))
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
        let size = Vec2::new(
            dimension("width", snapshot::WINDOW_SIZE[0])?,
            dimension("height", snapshot::WINDOW_SIZE[1])?,
        );
        let scale = match a.get("scale").and_then(Value::as_f64) {
            None => 1.0,
            Some(scale) if SCREENSHOT_SCALE.contains(&scale) => scale as f32,
            Some(_) => return Err("scale must be 0.5 to 3".into()),
        };
        let path = text(a, "path")?.map(PathBuf::from);
        if path.as_ref().is_some_and(|path| !path.is_absolute()) {
            return Err("path must be absolute".into());
        }
        self.settle();

        // The capture draws into its own context at its own size. Keep the
        // window's camera and textures as they were.
        let camera = (self.pan, self.zoom, self.fit, self.canvas_bounds);
        if a.get("fit")
            .and_then(Value::as_bool)
            .unwrap_or(env.headless)
        {
            self.fit = true;
        }
        self.matrix_textures.get_mut().clear();
        let capture = Context::default();
        configure(&capture);
        let time = env.scope_time();
        let frame = |editor: &mut Self, time: f64| {
            let mut raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                time: Some(time),
                focused: true,
                ..Default::default()
            };
            if let Some(viewport) = raw.viewports.get_mut(&egui::ViewportId::ROOT) {
                viewport.native_pixels_per_point = Some(scale);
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
        self.matrix_textures.get_mut().clear();
        if !env.headless {
            (self.pan, self.zoom, self.fit, self.canvas_bounds) = camera;
        }
        let (png, [width, height]) = result?;
        let mut caption = format!(
            "{width} × {height} px screenshot of “{}”{}",
            self.title,
            if self.running {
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
