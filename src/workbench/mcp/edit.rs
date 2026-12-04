//! Tools that change the circuit. Each call is one undoable edit.
use super::{
    Args, Env, Reply, index_or, indices, integer, node_from_json, node_index, pins_value, point,
    required_text, select_one, selected_region, text,
};
use crate::analog::{
    Part,
    wiring::{AWG_PRESETS, CABLES, Conductor, awg_resistance},
};
use crate::circuit::topology::{Connectivity, ExpandedCircuit, ROOT_SCOPE};
use crate::circuit::{Circuit, Kind, Node, Point};
use crate::format::CircuitDocument as _;
use crate::package::Package;
use crate::render::paint;
use crate::workbench::canvas::region::{Region, Transform};
use crate::workbench::{
    Tool, Workbench,
    arrange::{Arrangement, Axis, attach_tunnels},
    routing::{self, ConnectionChange},
    subcircuits::{Extraction, PortDirection},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Arc;

/// The keys that choose what a subcircuit refers to.
const REFERENCE_KEYS: [&str; 3] = ["builtin", "definition", "file"];

struct WireLink {
    points: Vec<Point>,
    auto: bool,
}

impl WireLink {
    fn ends(&self) -> (Point,Point) {
        (self.points[0], *self.points.last().unwrap())
    }
}

impl Workbench {
    fn analog(&self) -> bool {
        self.circuit().analog.is_some()
    }

    /// Resolves `{"component": index, "pin": name or index}` or `[x, y]`.
    pub(super) fn endpoint(&self, value: &Value) -> Result<Point, String> {
        if value.is_array() {
            return point(value);
        }
        let object = value
            .as_object()
            .ok_or("an endpoint is [x, y] or {\"component\": index, \"pin\": name or index}")?;
        let component = object.get("component").or_else(|| object.get("node"))
            .ok_or("an endpoint needs `component`")?;
        let index = self.visible_component(component)?;
        super::netlist::pin_location(self.visible_circuit(), index, object.get("pin"))

    }

    pub(super) fn new_component(&self, component: &Value, pending: &[Node]) -> Result<Node, String> {
        let object = component
            .as_object()
            .ok_or("each component is an object with `kind` and `at`")?;
        let mut object = object.clone();
        if !object.contains_key("at") {
            return Err("each component needs `at`: [x, y]".into());
        }
        let file = object
            .get("file")
            .and_then(Value::as_str)
            .filter(|_| object.get("kind").and_then(Value::as_str) == Some("subcircuit"))
            .map(str::to_owned);
        let definition = object
            .get("definition")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mut node = if let Some(definition) = definition {
            if object.get("kind").and_then(Value::as_str) != Some("subcircuit")
                || file.is_some()
                || object.contains_key("builtin")
            {
                return Err("`definition` is the only reference on an embedded subcircuit.".into());
            }
            let module = self.embedded_module(&definition)?;
            let placed = crate::subcircuit::component(module, point(&object["at"])?);
            for key in ["definition", "kind", "at"] {
                object.remove(key);
            }
            patch_node(self.analog(), &placed, &object)?
        } else if let Some(file) = file {
            let path = Path::new(&file);
            if !path.is_absolute() {
                return Err("a subcircuit `file` must be an absolute path".into());
            }
            let module = crate::import::module(path)?;
            if let Some(parent) = self.path.as_ref().and_then(|path| path.canonicalize().ok())
                && module.depends_on(&parent)
            {
                return Err("A circuit cannot contain itself.".into());
            }
            let at = point(&object["at"])?;
            let placed = crate::subcircuit::component(module, at);
            object.remove("file");
            object.remove("kind");
            object.remove("at");
            if object.is_empty() {
                placed
            } else {
                patch_node(self.analog(), &placed, &object)?
            }
        } else {
            let labelled = object.contains_key("label");
            let timed = object.contains_key("realtime");
            let mut node = node_from_json(self.analog(), Value::Object(object))?;
            if !labelled {
                node.label = crate::workbench::canvas::placement_label(
                    node.kind,
                    self.circuit().nodes.iter().chain(pending),
                );
            }
            if !timed && node.kind == Kind::Clock {
                node.realtime = true;
            }
            node
        };
        if node.kind == Kind::Subcircuit && !node.module_usable() {
            let reason = node
                .module_error
                .take()
                .unwrap_or_else(|| "its definition was not found".into());
            return Err(format!("The subcircuit cannot be placed: {reason}"));
        }
        Ok(node)
    }

    pub(super) fn tool_subcircuit(&mut self, env: &Env<'_>, a: &Args) -> Reply {
        let action = a.get("action").and_then(Value::as_str).unwrap_or("list");
        match action {
            "library" => Ok(self.subcircuit_library_entries(
                a.get("query").and_then(Value::as_str).unwrap_or_default(),
            )),
            "set_library" => {
                let folder = Path::new(
                    a.get("folder")
                        .and_then(Value::as_str)
                        .ok_or("Supply the library `folder`.")?,
                );
                if !folder.is_absolute() {
                    return Err("The library folder must be an absolute path.".into());
                }
                self.set_subcircuit_library(folder)?;
                Ok(self.subcircuit_library_entries(""))
            }
            "list" => {
                let definitions: Vec<_> = self
                    .definition_usage()
                    .into_iter()
                    .map(|usage| {
                        let module = usage.module;
                        json!({
                            "definition": module.path.to_string_lossy(),
                            "instances": usage.instances,
                            "removable": usage.removable,
                            "ports": module_ports(&module),
                            "parameters": module.parameters().map(|(node, id)| json!({
                                "id": id, "name": node.label, "bits": node.bits, "default": format!("0x{:x}", node.initial),
                            })).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                Ok(json!({"definitions": definitions}))
            }
            "define" => self.define_subcircuit(a),
            "extract" => {
                self.root_editable()?;
                let region = if a.contains_key("components") || a.contains_key("wires") {
                    self.region_arg(a)?
                } else {
                    self.selection()
                };
                let draft = Extraction::prepare(self.circuit(), &region)?;
                if super::flag(a, "preview") {
                    let ports: Vec<_> = draft
                        .ports()
                        .map(|port| {
                            let direction = match port.direction {
                                PortDirection::Input => "input",
                                PortDirection::Output => "output",
                                PortDirection::Bidirectional => "inout",
                            };
                            json!({"name": port.name, "bits": port.bits, "direction": direction})
                        })
                        .collect();
                    return Ok(json!({"ports": ports}));
                }
                let names = match a.get("port_names") {
                    Some(value) => serde_json::from_value(value.clone())
                        .map_err(|_| "`port_names` must be an array of names.")?,
                    None => draft.names(),
                };
                let name = a
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("Subcircuit");
                let (circuit, index) = draft.finish(name, &names)?;
                self.publish_extraction(circuit, index);
                self.settle();
                Ok(super::component_value(self.circuit(), index, false))
            }
            "edit" => {
                let module = match (
                    a.get("definition").and_then(Value::as_str),
                    a.get("component"),
                ) {
                    (Some(name), None) => self.embedded_module(name)?,
                    (None, Some(index)) => {
                        let index = node_index(index, self.visible_circuit().nodes.len())?;
                        self.visible_circuit().nodes[index]
                            .module
                            .clone()
                            .ok_or("Select a subcircuit instance.")?
                    }
                    _ => return Err("Supply one subcircuit `definition` or `component`.".into()),
                };
                self.open_definition_editor(env.ctx, module)?;
                Ok(json!({"editing": true}))
            }
            "apply" | "cancel" => {
                self.close_definition_editor(action == "apply")?;
                Ok(json!({"applied": action == "apply"}))
            }
            "open_document" => {
                self.root_editable()?;
                self.confirm_discard(a)?;
                let index = node_index(
                    a.get("component").ok_or("missing `component`")?,
                    self.circuit().nodes.len(),
                )?;
                self.open_module_document(index)?;
                let mut status = self.tool_status(env)?;
                if let Some((_, lines)) = &self.import_report {
                    status["import_report"] = json!(lines);
                }
                Ok(status)
            }
            "make_unique" => {
                self.root_editable()?;
                let index = node_index(
                    a.get("component").ok_or("missing `component`")?,
                    self.circuit().nodes.len(),
                )?;
                self.make_definition_unique(index)?;
                Ok(super::component_value(self.circuit(), index, false))
            }
            "remove_definition" => {
                self.root_editable()?;
                if a.contains_key("component") {
                    return Err("Use `definition` to remove an embedded definition by name.".into());
                }
                let name = required_text(a, "definition")?;
                let module = self.embedded_module(name)?;
                self.remove_unused_definition(&module)?;
                self.settle();
                Ok(json!({"removed": name}))
            }
            _ => Err("Unknown subcircuit action.".into()),
        }
    }

    fn define_subcircuit(&mut self, a: &Args) -> Reply {
        self.root_editable()?;
        if self.analog() {
            return Err("Embedded definitions apply to digital circuits.".into());
        }
        let name = required_text(a, "name")?.trim();
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
            return Err("Choose a non-empty definition name without path separators.".into());
        }
        if self.embedded_modules().iter().any(|module| module.path == Path::new(name)) {
            return Err(format!("An embedded definition named {name} already exists."));
        }
        let document = Circuit::from_json(&native_document(a)?)?;
        check_embedded_references(&document)?;
        let mut module = crate::subcircuit::Module::from_circuit(name.into(), document)?;
        if !module.supported_layout {
            return Err("The definition uses an unsupported symbol layout.".into());
        }
        module.embedded = true;
        let module = Arc::new(module);
        let at = a.get("at").filter(|value| !value.is_null()).map(point).transpose()?;
        let label = text(a, "label")?;
        if label.is_some() && at.is_none() {
            return Err("`label` requires an `at` position.".into());
        }
        let instance = at.map(|at| {
            let mut instance = crate::subcircuit::component(module.clone(), at);
            instance.label = label.unwrap_or(name).to_owned();
            instance
        });
        let index = instance.as_ref().map(|_| self.circuit().nodes.len());
        self.edit(|circuit| {
            circuit.subcircuits.push(module.clone());
            circuit.nodes.extend(instance);
        });
        self.settle();
        Ok(json!({
            "definition": name,
            "ports": module_ports(&module),
            "instance": index.map(|index| super::component_value(self.circuit(), index, false)),
        }))
    }

    pub(super) fn tool_add_components(&mut self, a: &Args) -> Reply {
        self.root_editable()?;
        let components = a
            .get("components")
            .and_then(Value::as_array)
            .ok_or("`components` must be an array")?;
        let mut nodes = Vec::with_capacity(components.len());
        for (position, component) in components.iter().enumerate() {
            let node = self
                .new_component(component, &nodes)
                .map_err(|error| format!("components[{position}]: {error}"))?;
            nodes.push(node);
        }
        if nodes.is_empty() {
            return Err("`components` is empty".into());
        }
        let first = self.circuit().nodes.len();
        let wires = self.circuit().wires.len();
        self.change_tool(Tool::Select);
        self.edit(|circuit| circuit.nodes.extend(nodes));
        let joined = self.circuit().wires.len() > wires;
        let added: Vec<usize> = (first..self.circuit().nodes.len()).collect();
        self.select_region(selected_region(added.clone(), Vec::new()));
        if let [index] = added[..] {
            self.select(select_one(index));
        }
        self.settle();
        let mut reply = json!({
            "added": added
                .iter()
                .map(|&index| {
                    let node = &self.circuit().nodes[index];
                    json!({
                        "index": index,
                        "kind": crate::format::kind_id(node.kind),
                        "label": node.label,
                        "pins": pins_value(node),
                    })
                })
                .collect::<Vec<_>>(),
        });
        if joined {
            reply["note"] = json!(
                "A pin landed on an existing wire and is now connected to it. Undo if that is not intended."
            );
        }
        Ok(reply)
    }

    pub(super) fn tool_update_component(&mut self, a: &Args) -> Reply {
        self.root_editable()?;
        let index = self.visible_component(a.get("component").ok_or("missing `component`")?)?;
        let set = a
            .get("set")
            .and_then(Value::as_object)
            .ok_or("`set` must be an object of properties")?;
        let replacement = patch_node(self.analog(), &self.circuit().nodes[index], set)?;
        let changed = replacement != self.circuit().nodes[index];
        self.edit_node(index, replacement);
        self.property = None;
        self.settle();
        let mut value = super::component_value(self.circuit(), index, false);
        value["changed"] = json!(changed);
        Ok(value)
    }

    fn region_arg(&self, a: &Args) -> Result<Region, String> {
        let circuit = self.visible_circuit();
        let nodes = self.component_indices(a, "components")?.unwrap_or_default();
        let wires = indices(a, "wires", circuit.wires.len())?.unwrap_or_default();
        if nodes.is_empty() && wires.is_empty() {
            return Err("name at least one item in `components` or `wires`".into());
        }
        Ok(selected_region(nodes, wires))
    }

    pub(super) fn tool_clipboard(&mut self, a: &Args) -> Reply {
        let present = |key| a.get(key).is_some_and(|value| !value.is_null());
        let has_items = present("components") || present("wires");
        match text(a, "action")? {
            Some(action @ ("copy" | "cut")) => {
                if present("fragment") || present("at") {
                    return Err("`fragment` and `at` apply to paste.".into());
                }
                let cut = action == "cut";
                if cut {
                    self.root_editable()?;
                }
                let region = if has_items {
                    self.region_arg(a)?
                } else {
                    self.selection()
                };
                let fragment = self.copy_fragment(&region)?;
                if cut {
                    self.select_region(region);
                    self.delete();
                    self.settle();
                }
                Ok(json!({"fragment": fragment}))
            }
            Some("paste") => {
                self.root_editable()?;
                if has_items {
                    return Err("`components` and `wires` apply to copy and cut.".into());
                }
                let fragment =
                    text(a, "fragment")?.ok_or("Paste needs a `fragment` from copy or cut.")?;
                let at = a
                    .get("at")
                    .filter(|at| !at.is_null())
                    .map(point)
                    .transpose()?
                    .map(|Point(x, y)| eframe::egui::pos2(x as f32, y as f32));
                self.paste_fragment(fragment, at)?;
                self.settle();
                let pasted = self.selection();
                Ok(json!({"components": pasted.nodes, "wires": pasted.wires}))
            }
            _ => Err("`action` must be copy, cut or paste.".into()),
        }
    }

    pub(super) fn tool_move_items(&mut self, a: &Args) -> Reply {
        self.root_editable()?;
        let region = self.region_arg(a)?;
        let delta = match (a.get("dx"), a.get("dy")) {
            (None, None) => None,
            (dx, dy) => Some(Point(
                dx.map_or(Ok(0), super::coordinate)?,
                dy.map_or(Ok(0), super::coordinate)?,
            )),
        };
        let reverse = match text(a, "rotate")? {
            None => None,
            Some("clockwise") => Some(false),
            Some("counterclockwise") => Some(true),
            Some(other) => {
                return Err(format!(
                    "rotate must be clockwise or counterclockwise, not `{other}`"
                ));
            }
        };
        if delta.is_none() && reverse.is_none() {
            return Err("give `dx`/`dy`, `rotate`, or both".into());
        }
        self.change_tool(Tool::Select);
        self.select_region(region);
        match (reverse, delta.unwrap_or(Point(0, 0))) {
            (Some(reverse), Point(0, 0)) => self.rotate(reverse),
            (Some(reverse), delta) => {
                let pivot = if let Some(Selected::Node(index)) = self.selected {
                    self.circuit().nodes[index].pos
                } else {
                    let center = self.selection().bounds(&self.scene).center().to_vec2();
                    let offset = eframe::egui::vec2(delta.0 as f32, delta.1 as f32);
                    // Snap in the destination grid and express the pivot in the original view.
                    paint::snap_offset(center + offset) - delta
                };
                self.transform_region(Transform::Rotate {
                    pivot,
                    turns: if reverse { 3 } else { 1 },
                    delta,
                });
            }
            (None, Point(0, 0)) => {}
            (None, delta) => self.transform_region(Transform::Translate(delta)),
        }
        self.settle();
        let moved = self.selection();
        Ok(json!({
            "components": moved
                .nodes
                .iter()
                .map(|&index| {
                    let node = &self.circuit().nodes[index];
                    json!({
                        "index": index,
                        "at": [node.pos.0, node.pos.1],
                        "rotation": node.rotation,
                        "pins": pins_value(node),
                    })
                })
                .collect::<Vec<_>>(),
            "wire_count": self.circuit().wires.len(),
            "note": "Attached wires were stretched; wire indices may have changed.",
        }))
    }

    pub(super) fn tool_arrange(&mut self, a: &Args) -> Reply {
        self.root_editable()?;
        let parts = self.component_indices(a, "components")?;
        let mut groups = match (parts, a.get("groups").filter(|value| !value.is_null())) {
            (Some(parts), None) => parts.into_iter().map(|id| vec![id]).collect::<Vec<_>>(),
            (None, Some(groups)) => groups.as_array().ok_or("groups must be arrays of components")?
                .iter().map(|group| self.component_list(group)).collect::<Result<_, _>>()?,
            _ => return Err("Give components or groups.".into()),
        };
        let anchor = groups.first().and_then(|group| group.first()).copied()
            .ok_or("Name at least one component to arrange.")?;
        if super::flag(a, "include_tunnels") {
            attach_tunnels(self.circuit(), &mut groups);
        }
        let action = required_text(a, "action")?;
        let axis = || match required_text(a, "axis")? {
            "horizontal" => Ok(Axis::Horizontal),
            "vertical" => Ok(Axis::Vertical),
            _ => Err("Axis must be horizontal or vertical.".to_owned()),
        };
        let allowed: &[&str] = match action {
            "align" => &["axis", "anchor"],
            "distribute" => &["axis", "spacing"],
            "move" => &["direction", "steps"],
            _ => return Err("Action must be align, distribute or move.".into()),
        };
        let common = ["components", "groups", "action", "include_tunnels", "preview", "expected_revision", "quality"];
        if let Some((key, _)) = a.iter().find(|(key, val)| {
            !val.is_null() && !common.contains(&key.as_str()) && !allowed.contains(&key.as_str())
        }) {
            return Err(format!("`{key}` does not apply to `{action}`."));
        }
        let arrangement = match action {
            "align" => Arrangement::Align {
                axis: axis()?,
                anchor: a.get("anchor").filter(|value| !value.is_null())
                    .map(|value| self.visible_component(value)).transpose()?.unwrap_or(anchor),
            },
            "distribute" => {
                let gaps = match text(a, "spacing")? {
                    None | Some("anchors") => false,
                    Some("gaps") => true,
                    _ => return Err("Spacing must be anchors or gaps.".into()),
                };
                Arrangement::Distribute(axis()?, gaps)
            }
            _ => {
                let steps = index_or(a, "steps", 1)?;
                if !(1..=crate::format::MAX_COORDINATE as usize / crate::circuit::GRID as usize)
                    .contains(&steps)
                {
                    return Err("Steps must be positive and fit within the circuit limits.".into());
                }
                let distance = steps as i32 * crate::circuit::GRID;
                let delta = match required_text(a, "direction")? {
                    "left" => Point(-distance, 0),
                    "right" => Point(distance, 0),
                    "up" => Point(0, -distance),
                    "down" => Point(0, distance),
                    _ => return Err("Direction must be left, right, up or down.".into()),
                };
                Arrangement::Move(delta)
            }
        };

        let preview = super::flag(a, "preview");
        let revision = self.document_revision();
        if text(a, "expected_revision")?.is_some_and(|expected| expected != revision) {
            return Err("The circuit revision has changed. Preview the arrangement again.".into());
        }
        let quality = a.get("quality").filter(|value| !value.is_null()).map(|value| {
            value.as_object().ok_or("quality must be an object")
        }).transpose()?;
        let draft = match self.plan_arrangement(&groups, arrangement) {
            Ok(draft) => draft,
            Err(error) if error.blocked.is_some() || preview => {
                let (code, details) = error.blocked.map_or(("invalidArrangement", Value::Null), |(from, to, pins)| {
                    let fixed_tunnels = pins.iter().filter(|pin| pin.tunnel && !pin.moving)
                        .map(|pin| pin.component).collect::<Vec<_>>();
                    let group = groups.iter().flatten().copied().chain(fixed_tunnels.iter().copied())
                        .collect::<std::collections::BTreeSet<_>>();
                    (
                        "blockedRoute",
                        json!({"from": [from.0,from.1], "to": [to.0,to.1],
                            "pins": pins.iter().map(|pin| json!({
                                "component": pin.component, "label": pin.label, "pin": pin.pin,
                                "at": [pin.at.0,pin.at.1], "moving":pin.moving
                            })).collect::<Vec<_>>(),
                            "suggested_group": (!fixed_tunnels.is_empty()).then_some(group)
                        }),
                    )
                });
                return Ok(json!({"applied": false, "safe_to_apply": false, "revision": revision,
                    "diagnostics": [{"code": code, "message": error.message, "details": details}]}));
            }
            Err(error) => return Err(error.message),
        };
        let wire_count = draft.circuit.wires.len();
        let changed = draft.changed;
        let mut reply = json!({"changed": changed, "wire_count": wire_count, "revision": revision});
        let mut safe = true;
        if preview || quality.is_some() {
            let before = arrangement_quality(self.circuit());
            let after = arrangement_quality(&draft.circuit);
            let mut diagnostics = Vec::new();
            if let Some(limits) = quality {
                for (key, value) in limits {
                    let metric = match key.as_str() {
                        "max_added_crossings" => "crossings",
                        "max_added_bends" => "bends",
                        "max_added_wire_length" => "wire_length",
                        "max_added_warnings" => "warnings",
                        _ => return Err(format!("Unknown quality limit `{key}`.")),
                    };
                    let limit = integer(value, key)?;
                    if limit < 0 { return Err(format!("`{key}` must be non-negative.")); }
                    let delta = after[metric].as_i64().unwrap() - before[metric].as_i64().unwrap();
                    if delta > limit {
                        diagnostics.push(json!({"code": "qualityLimit", "metric": metric, "added": delta, "limit": limit}));
                    }
                }
            }
            safe = diagnostics.is_empty();
            reply["before"] = before;
            reply["after"] = after;
            reply["diagnostics"] = json!(diagnostics);
        }
        if preview {
            reply["positions"] = json!(draft.circuit.nodes.iter().enumerate()
                .filter(|(i, node)| self.circuit().nodes[*i].pos != node.pos)
                .map(|(i, node)| json!({"component": i, "at": [node.pos.0,node.pos.1]}))
                .collect::<Vec<_>>());
        }
        let applied = safe && !preview && changed != 0;
        if applied {
            self.apply_arrangement(draft, text(a, "expected_revision")?)?;
            self.settle();
        }
        reply["safe_to_apply"] = json!(safe);
        reply["applied"] = json!(applied);
        Ok(reply)
    }

    pub(super) fn tool_remove_items(&mut self, a: &Args) -> Reply {
        self.root_editable()?;
        let region = self.region_arg(a)?;
        let removed = json!({"components": region.nodes, "wires": region.wires});
        self.sample_simulation();
        self.select(None);
        self.edit(|circuit| region.remove(circuit));
        self.property = None;
        self.settle();
        Ok(json!({
            "removed": removed,
            "components": self.circuit().nodes.len(),
            "wires": self.circuit().wires.len(),
            "note": "Indices above each removed item shifted down.",
        }))
    }

    pub(super) fn tool_wiring(&mut self, a: &Args) -> Reply {
        self.root_editable()?;
        let action = text(a, "action")?.ok_or("missing `action`")?;
        let expected: &[&str] = match action {
            "convert" => &["wire"],
            "wire_preset" => &["component", "material", "awg"],
            "cable_preset" => &["component", "cable"],
            _ => return Err(format!("Unknown wiring action `{action}`.")),
        };
        if let Some((key, _)) = a.iter().find(|(key, value)| {
            *key != "action" && !value.is_null() && !expected.contains(&key.as_str())
        }) {
            return Err(format!("`{key}` does not apply to `{action}`."));
        }

        let component = if action == "convert" {
            let value = a.get("wire").ok_or("missing `wire`")?;
            let wire = usize::try_from(integer(value, "a wire index")?)
                .map_err(|_| "A wire index must be a non-negative integer.")?;
            self.convert_physical_wire(wire)?
        } else {
            self.apply_wiring_preset(a, action)?
        };
        self.settle();
        Ok(super::component_value(self.circuit(), component, true))
    }

    fn apply_wiring_preset(&mut self, a: &Args, action: &str) -> Result<usize, String> {
        let index = node_index(
            a.get("component").ok_or("missing `component`")?,
            self.circuit().nodes.len(),
        )?;
        let mut node = self.circuit().nodes[index].clone();
        match (action, node.kind) {
            ("wire_preset", Kind::Analog(Part::PhysicalWire)) => {
                let material = text(a, "material")?.ok_or("missing `material`")?;
                let (conductor, _) = Conductor::ALL
                    .into_iter()
                    .find(|&(_, name)| name.eq_ignore_ascii_case(material))
                    .ok_or("A wire conductor must be copper or aluminium.")?;
                let gauge = a.get("awg").ok_or("missing `awg`")?;
                let gauge = u8::try_from(integer(gauge, "a wire gauge")?)
                    .ok()
                    .filter(|gauge| AWG_PRESETS.contains(gauge))
                    .ok_or("A wire preset uses an even gauge from 10 to 30 AWG.")?;
                node.analog
                    .set_extra(Part::PhysicalWire, 0, awg_resistance(gauge, conductor));
            }
            ("cable_preset", Kind::Analog(part @ (Part::Cable | Part::DistributedCable))) => {
                let number = text(a, "cable")?.ok_or("missing `cable`")?;
                let preset = CABLES
                    .iter()
                    .find(|preset| preset.number == number)
                    .ok_or_else(|| format!("Unknown Belden cable `{number}`."))?;
                preset.apply(part, &mut node.analog);
            }
            ("wire_preset", _) => return Err(format!("Component {index} is not a physical wire.")),
            _ => {
                return Err(format!(
                    "Component {index} is not a cable or distributed cable."
                ));
            }
        }
        if node != self.circuit().nodes[index] {
            self.edit_node(index, node);
            self.property = None;
        }
        Ok(index)
    }

    pub(super) fn tool_duplicate_items(&mut self, a: &Args) -> Reply {
        self.root_editable()?;
        let region = self.region_arg(a)?;
        let delta = Point(
            a.get("dx")
                .map_or(Ok(crate::circuit::GRID), super::coordinate)?,
            a.get("dy")
                .map_or(Ok(crate::circuit::GRID), super::coordinate)?,
        );
        let fragment = region.fragment(self.circuit());
        self.insert_region(fragment, delta);
        self.settle();
        let copy = self.selection();
        Ok(json!({"components": copy.nodes, "wires": copy.wires}))
    }

    pub(super) fn tool_add_wires(&mut self, a: &Args) -> Reply {
        self.root_editable()?;
        let paths = a
            .get("paths")
            .and_then(Value::as_array)
            .ok_or("`paths` must be an array of paths")?;
        let mut routes = Vec::with_capacity(paths.len());
        for (position, path) in paths.iter().enumerate() {
            let points = path
                .as_array()
                .ok_or_else(|| format!("paths[{position}] must be an array of endpoints"))?
                .iter()
                .map(|value| self.endpoint(value))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| format!("paths[{position}]: {error}"))?;
            if points.len() < 2 {
                return Err(format!("paths[{position}] needs at least two points"));
            }
            routes.push(points);
        }
        self.add_routes(routes)
    }

    /// Corners of `routes` that join a net other than the ones their route
    /// starts and ends on. A wire connects at each of its points, so a
    /// corner that lands on a pin or a wire shorts the two nets. Each route
    /// is checked against the circuit with the routes before it drawn.
    fn unintended_joins(&self, routes: &[Vec<Point>]) -> Vec<RouteContact> {
        let mut drawn = Circuit {
            wires: self.circuit().wires.clone(),
            ..Circuit::default()
        };
        let mut warnings = Vec::new();
        for (index, route) in routes.iter().enumerate() {
            let (Some(&start), Some(&end)) = (route.first(), route.last()) else {
                continue;
            };
            let nets = WireNets::new(&drawn.wires);
            for &corner in &route[1..route.len() - 1] {
                if corner == start || corner == end {
                    continue;
                }
                let pin = self
                    .circuit()
                    .nodes
                    .iter()
                    .enumerate()
                    .find_map(|(node_index, node)| {
                        node.positioned_pins()
                            .find(|(_, at)| *at == corner)
                            .map(|(pin, _)| {
                                format!("pin `{}` of component {node_index}", node.pin_name(&pin))
                            })
                    });
                let net = nets.at(corner);
                let Some(touched) = pin.or_else(|| net.map(|_| "an existing wire".to_owned()))
                else {
                    continue;
                };
                let joins_own_net =
                    net.is_some() && [start, end].iter().any(|&at| nets.at(at) == net);
                if !joins_own_net {
                    warnings.push(RouteContact {
                        route: index,
                        at: corner,
                        feature: touched,
                        at_bend: true,
                    });
                }
            }
            self.passed_contacts(index, route, &nets, &drawn, &mut warnings);
            drawn.wire_path(route);
        }
        warnings
    }

    /// A pin or a wire end that a new wire passes over is connected to it,
    /// so a route also joins what its segments cross at such a point.
    fn passed_contacts(
        &self,
        index: usize,
        route: &[Point],
        nets: &WireNets<'_>,
        drawn: &Circuit,
        warnings: &mut Vec<RouteContact>,
    ) {
        let own: Vec<Option<usize>> = [route[0], route[route.len() - 1]]
            .iter()
            .map(|&at| nets.at(at))
            .collect();
        let pins = self
            .circuit()
            .nodes
            .iter()
            .enumerate()
            .flat_map(|(node_index, node)| {
                node.positioned_pins().map(move |(pin, at)| {
                    (
                        at,
                        format!("pin `{}` of component {node_index}", node.pin_name(&pin)),
                    )
                })
            });
        let ends = drawn
            .wires
            .iter()
            .flat_map(|wire| [wire.0, wire.1])
            .map(|at| (at, "the end of an existing wire".to_owned()));
        let mut seen = std::collections::HashSet::new();
        for (at, touched) in pins.chain(ends) {
            let passed = route
                .windows(2)
                .any(|pair| crate::circuit::Wire(pair[0], pair[1]).contains(at));
            let own_net = nets.at(at).is_some() && own.contains(&nets.at(at));
            if passed && !route.contains(&at) && !own_net && seen.insert(at) {
                warnings.push(RouteContact {
                    route: index,
                    at,
                    feature: touched,
                    at_bend: false,
                });
            }
        }
    }

    fn add_routes(&mut self, routes: Vec<Vec<Point>>) -> Reply {
        let warnings: Vec<_> = self
            .unintended_joins(&routes)
            .into_iter()
            .map(RouteContact::legacy_warning)
            .collect();
        let before = self.circuit().wires.len();
        self.edit(|circuit| {
            for route in &routes {
                circuit.wire_path(route);
            }
        });
        self.settle();
        let diagonal = routes
            .iter()
            .flat_map(|route| route.windows(2))
            .any(|pair| pair[0].0 != pair[1].0 && pair[0].1 != pair[1].1);
        let mut reply = json!({
            "wires": self.circuit().wires.len(),
            "added": self.circuit().wires.len().saturating_sub(before),
            "routes": routes
                .iter()
                .map(|route| route.iter().map(|p| json!([p.0, p.1])).collect::<Vec<_>>())
                .collect::<Vec<_>>(),
        });
        if !warnings.is_empty() {
            reply["warnings"] = json!(warnings);
        }
        if diagonal {
            reply["note"] = json!(
                "Some segments are diagonal. The editor draws horizontal and vertical segments."
            );
        }
        Ok(reply)
    }

    pub(super) fn tool_connect(&mut self, a: &Args) -> Reply {
        self.root_editable()?;
        let links = self.wire_links(a)?;
        let routes = plan_routes(self.circuit(), links)?;
        if !super::flag(a, "require_clean") {
            return self.add_routes(routes);
        }
        if self.analog() {
            return Err("`require_clean` applies to digital circuits.".into());
        }

        let before = self.circuit().wires.len();
        let mut candidate = self.circuit().clone();
        complete_routes(&mut candidate, self.circuit(), &routes);
        let mut diagnostics = route_diagnostics(&candidate, self.kernel, &route_pins(&candidate));
        diagnostics.extend(self.unintended_joins(&routes).into_iter().map(|contact| {
            let Point(x, y) = contact.at;
            json!({
                "code": "unintendedContact", "category": "connectivity", "severity": "error",
                "at": [x, y], "route": contact.route,
                "message": format!("The route touches {}. Adjust the bends or name the junction explicitly.", contact.feature),
            })
        }));
        let applied = diagnostics.is_empty();
        if applied {
            self.edit(|circuit| *circuit = candidate);
            self.settle();
        }
        let wires = self.circuit().wires.len();
        Ok(json!({
            "applied": applied, "wires": wires,
            "added": wires.saturating_sub(before), "diagnostics": diagnostics,
        }))
    }

    fn wire_links(&self, a: &Args) -> Result<Vec<WireLink>, String> {
        let links = a
            .get("links")
            .and_then(Value::as_array)
            .ok_or("`links` must be an array of {from, to}")?;
        let mut routes = Vec::with_capacity(links.len());
        for (position, link) in links.iter().enumerate() {
            let link = link
                .as_object()
                .ok_or_else(|| format!("links[{position}] must be an object"))?;
            let end = |key: &str| {
                link.get(key)
                    .ok_or_else(|| format!("links[{position}] needs `{key}`"))
                    .and_then(|value| {
                        self.endpoint(value)
                            .map_err(|error| format!("links[{position}].{key}: {error}"))
                    })
            };
            let (start, finish) = (end("from")?, end("to")?);
            if start == finish {
                return Err(format!("links[{position}] joins a point to itself"));
            }
            let bend_name = text(link, "bend").map_err(|e| format!("links[{position}].bend: {e}"))?;
            if bend_name == Some("auto") {
                if self.analog() {
                    return Err("Automatic routing is available for digital circuits.".into());
                }
                if link.get("via").is_some_and(|value| !value.is_null()) {
                    return Err("An automatic route cannot also specify via points.".into());
                }
                routes.push(WireLink { points: vec![start, finish], auto: true });
                continue;
            }
            let bend = match bend_name {
                None | Some("horizontalFirst") => Point(finish.0, start.1),
                Some("verticalFirst") => Point(start.0, finish.1),
                Some(other) => return Err(format!(
                    "links[{position}].bend must be auto, horizontalFirst or verticalFirst, not `{other}`"
                )),
            };
            let mut route = vec![start];
            let via = link.get("via").filter(|value| !value.is_null());
            let via = via
                .map(|value| {
                    value
                        .as_array()
                        .ok_or_else(|| format!("links[{position}].via must be an array of points"))
                })
                .transpose()?;
            for via in via.into_iter().flatten() {
                route.push(point(via).map_err(|e| format!("links[{position}].via: {e}"))?);
            }
            if route.len() == 1 {
                route.push(bend);
            }
            route.push(finish);
            route.dedup();
            routes.push(WireLink { points: route, auto: false });
        }
        if routes.is_empty() {
            return Err("`links` is empty".into());
        }
        Ok(routes)
    }

    pub(super) fn document_revision(&self) -> String {
        self.session.preview_revision()
    }

    pub(super) fn tool_reroute(&mut self, a: &Args) -> Reply {
        self.root_editable()?;
        if self.analog() {
            return Err("Route replacement is available for digital circuits.".into());
        }
        let revision = self.document_revision();
        let expected = text(a, "expected_revision")?;
        if expected.is_some_and(|expected| expected != revision) {
            return Err("The circuit revision has changed. Preview the route again.".into());
        }
        let links = self.wire_links(a)?;
        let before = Connectivity::new(&ExpandedCircuit::new(self.circuit()));
        let old_net = |point| before.points.get(&(ROOT_SCOPE, point)).copied();
        let anchors = a.get("nets").and_then(Value::as_array)
            .filter(|nets| !nets.is_empty())
            .ok_or("`nets` needs at least one connected pin or wire endpoint.")?
            .iter().map(|endpoint| self.endpoint(endpoint)).collect::<Result<Vec<_>, _>>()?;
        let selected = anchors.iter().map(|&at| {
            old_net(at).ok_or_else(|| format!("No net at [{}, {}]. Choose a pin or wire endpoint.", at.0, at.1))
        }).collect::<Result<HashSet<_>, _>>()?;
        for (index, link) in links.iter().enumerate() {
            let (start, end) = link.ends();
            let from = old_net(start);
            let to = old_net(end);
            if from != to || !from.is_some_and(|net| selected.contains(&net)) {
                return Err(format!("Link {index} must join endpoints of the same selected net."));
            }
        }

        let mut candidate = self.circuit().clone();
        let mut found = HashSet::new();
        candidate.wires.retain(|wire| {
            let Some(net) = old_net(wire.0).filter(|net| selected.contains(net)) else {
                return true;
            };
            found.insert(net);
            false
        });
        if found != selected {
            return Err("Every selected net must have wires to replace.".into());
        }
        let removed = self.circuit().wires.len() - candidate.wires.len();
        let retained_points = candidate.wires.iter().flat_map(|wire| [wire.0, wire.1]).collect::<Vec<_>>();
        let routes = match plan_routes(&candidate, links) {
            Ok(routes) => routes,
            Err(error) => return Ok(json!({"revision":revision,"applied":false,"safe_to_apply":false,
                "routes":[],"removed_wires":0,"wire_count":self.circuit().wires.len(),
                "diagnostics":[{"code":"blockedRoute","category":"layout","severity":"error","message":error}]})),
        };
        complete_routes(&mut candidate, self.circuit(), &routes);

        let after = Connectivity::new(&ExpandedCircuit::new(&candidate));
        let pins = route_pins(&candidate);
        let contact_points = pins.keys().copied()
            .chain(retained_points)
            .chain(anchors)
            .chain(routes.iter().flat_map(|route| [route[0], *route.last().unwrap()]));
        let mut diagnostics = route_connectivity(&before, &after, contact_points, &pins);
        let preserves_connections = diagnostics.is_empty();
        diagnostics.extend(route_diagnostics(&candidate, self.kernel, &pins));
        let safe =
            preserves_connections && (!super::flag(a, "require_clean") || diagnostics.is_empty());
        let applied = safe && expected.is_some();
        let wire_count = candidate.wires.len();
        if applied {
            self.select(None);
            self.edit(|circuit| *circuit = candidate);
            self.settle();
        }
        Ok(json!({
            "revision": revision,
            "applied": applied,
            "safe_to_apply": safe,
            "routes": routes.iter().map(|path| {
                path.iter().map(|&Point(x, y)| [x, y]).collect::<Vec<_>>()
            }).collect::<Vec<_>>(),
            "removed_wires": removed,
            "wire_count": wire_count,
            "diagnostics": diagnostics,
        }))
    }

    pub(super) fn tool_replace_circuit(&mut self, a: &Args) -> Reply {
        self.root_editable()?;
        let replacement = replacement_circuit(a, self.path.as_deref(), self.circuit())?;
        self.select(None);
        self.apply_document_draft(replacement, None)?;
        self.settle();
        Ok(replacement_reply(self.circuit()))
    }

    pub(super) fn tool_chip_layout(&mut self, a: &Args) -> Reply {
        self.root_editable()?;
        if self.analog() {
            return Err("Chip pin layouts apply to digital circuits.".into());
        }
        let mut editor = crate::workbench::ChipEditor::new(self.circuit());
        let enabled = a.get("enabled").and_then(Value::as_bool);
        if let Some(enabled) = enabled {
            editor.enabled = enabled;
        }
        let auto_number = super::flag(a, "auto_number");
        let pins = a.get("pins").and_then(Value::as_array);
        let package_changes = auto_number
            || pins.is_some_and(|pins| !pins.is_empty())
            || ["width", "pin_count", "pin_spacing"]
                .iter()
                .any(|&key| a.get(key).is_some_and(|value| !value.is_null()));
        if package_changes && !editor.enabled {
            return Err("Enable the chip package before changing its dimensions or pins.".into());
        }
        if auto_number {
            editor.auto_number();
        }
        let field = |key: &str, current: u16| -> Result<u16, String> {
            u16::try_from(index_or(a, key, usize::from(current))?)
                .map_err(|_| format!("`{key}` is too large"))
        };
        editor.package = Package {
            width: field("width", editor.package.width)?,
            count: field("pin_count", editor.package.count)?,
            spacing: field("pin_spacing", editor.package.spacing)?,
        };
        for entry in pins.into_iter().flatten() {
            let index = node_index(
                entry.get("component").ok_or("each pin needs `component`")?,
                self.circuit().nodes.len(),
            )?;
            let number = entry
                .get("number")
                .map(|value| integer(value, "`number`"))
                .transpose()?
                .and_then(|number| u16::try_from(number).ok())
                .ok_or("each pin needs a positive `number`")?;
            let port = editor
                .ports
                .iter_mut()
                .find(|port| port.index == index)
                .ok_or_else(|| format!("component {index} is not an input, output or clock"))?;
            port.number = number;
        }
        if enabled.is_some() || package_changes {
            if let Some(issue) = editor.issue() {
                return Err(issue.into());
            }
            self.edit(|circuit| editor.apply(circuit));
            self.settle();
        }
        Ok(json!({
            "enabled": editor.enabled,
            "width": editor.package.width,
            "pin_count": editor.package.count,
            "pin_spacing": editor.package.spacing,
            "pins": editor
                .ports
                .iter()
                .map(|port| json!({
                    "component": port.index,
                    "name": port.name,
                    "number": port.number,
                    "direction": if port.bidirectional {
                        "bidirectional"
                    } else if port.output {
                        "output"
                    } else {
                        "input"
                    },
                }))
                .collect::<Vec<_>>(),
        }))
    }

    pub(super) fn tool_undo(&mut self, a: &Args, redo: bool) -> Reply {
        self.root_editable()?;
        let steps = index_or(a, "steps", 1)?.clamp(1, 100);
        let mut done = 0;
        for _ in 0..steps {
            let available = if redo {
                self.session.document().can_redo()
            } else {
                self.session.document().can_undo()
            };
            if !available {
                break;
            }
            self.undo(redo);
            done += 1;
        }
        self.settle();
        Ok(history_reply(self.session.document(), done))
    }
}

use crate::workbench::Selected;

/// Applies native properties in `set` to `node`. A null value restores the
/// default of its property.
fn patch_node(
    analog: bool,
    node: &Node,
    set: &serde_json::Map<String, Value>,
) -> Result<Node, String> {
    let single = Circuit {
        analog: analog.then(Default::default),
        nodes: vec![node.clone()],
        ..Circuit::default()
    };
    let mut document: Value =
        serde_json::from_str(&single.to_json()).map_err(|error| error.to_string())?;
    let component = document["components"]
        .get_mut(0)
        .and_then(Value::as_object_mut)
        .ok_or("the component could not be encoded")?;
    if set.contains_key("file") {
        return Err(
            "A subcircuit file is resolved when the part is placed. Remove the part and add it \
             again with the new `file`."
                .into(),
        );
    }
    let rereferenced = REFERENCE_KEYS.iter().any(|key| set.contains_key(*key));
    if rereferenced {
        for key in REFERENCE_KEYS {
            component.remove(key);
        }
    }
    for (key, value) in set {
        if value.is_null() {
            component.remove(key);
        } else {
            component.insert(key.clone(), value.clone());
        }
    }
    let mut circuit = Circuit::from_json(&document.to_string()).map_err(super::component_error)?;
    let mut patched = circuit
        .nodes
        .pop()
        .ok_or("the component could not be read")?;
    if !rereferenced && node.module.is_some() {
        patched.module = node.module.clone();
        patched.module_error = node.module_error.clone();
        patched.original_id = node.original_id.clone();
    }
    if let Some(module) = &patched.module
        && let Some(overrides) = patched.parameter_overrides()
    {
        module.validate_overrides(overrides)?;
    }
    Ok(patched)
}

/// Which wires are joined end to end. Pins and subcircuits are left out, so
/// two wires that meet only through a component count as separate nets.
struct RouteContact {
    route: usize,
    at: Point,
    feature: String,
    at_bend: bool,
}

impl RouteContact {
    fn legacy_warning(self) -> String {
        let Self {
            route,
            at: Point(x, y),
            feature,
            at_bend,
        } = self;
        if at_bend {
            format!(
                "Route {route} turns at [{x}, {y}], which lies on {feature}. The route is now \
                 connected to it. Undo and pass `via` or the other `bend` if that is not intended."
            )
        } else {
            format!(
                "Route {route} passes over [{x}, {y}], {feature}, and is now connected to it. \
                 Undo and pass `via` if that is not intended."
            )
        }
    }
}

struct WireNets<'a> {
    wires: &'a [crate::circuit::Wire],
    group: std::collections::HashMap<Point, usize>,
}

impl<'a> WireNets<'a> {
    fn new(wires: &'a [crate::circuit::Wire]) -> Self {
        fn root(parent: &mut [usize], mut id: usize) -> usize {
            while parent[id] != id {
                parent[id] = parent[parent[id]];
                id = parent[id];
            }
            id
        }
        let mut ids = std::collections::HashMap::new();
        let mut parent: Vec<usize> = Vec::new();
        for wire in wires {
            let [a, b] = [wire.0, wire.1].map(|point| {
                *ids.entry(point).or_insert_with(|| {
                    parent.push(parent.len());
                    parent.len() - 1
                })
            });
            let (a, b) = (root(&mut parent, a), root(&mut parent, b));
            parent[a] = b;
        }
        let group = ids
            .into_iter()
            .map(|(point, id)| (point, root(&mut parent, id)))
            .collect();
        Self { wires, group }
    }

    /// The net of the wire that `point` lies on.
    fn at(&self, point: Point) -> Option<usize> {
        self.group.get(&point).copied().or_else(|| {
            let wire = self.wires.iter().find(|wire| wire.contains(point))?;
            self.group.get(&wire.0).copied()
        })
    }
}

fn native_document(a: &Args) -> Result<String, String> {
    match a.get("document") {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(value @ Value::Object(_)) => Ok(value.to_string()),
        _ => Err("`document` must be a native document, as text or as an object".into()),
    }
}

fn module_ports(module: &crate::subcircuit::Module) -> Vec<Value> {
    module.ports.iter().map(|port| json!({
        "id": port.id, "name": port.name, "bits": port.bits,
        "direction": if port.bidirectional { "inout" } else if port.output { "output" } else { "input" },
    })).collect()
}

fn check_embedded_references(document: &Circuit) -> Result<(), String> {
    let mut circuits = vec![document];
    let mut seen = HashSet::new();
    while let Some(circuit) = circuits.pop() {
        for node in &circuit.nodes {
            if node.kind == Kind::Subcircuit && !node.module_usable() {
                let error = node.module_error.as_deref().unwrap_or("unusable subcircuit");
                return Err(format!("Definition requires self-contained subcircuits: {error}"));
            }
        }
        for module in circuit.subcircuits.iter().chain(
            circuit.nodes.iter().filter_map(|node| node.module.as_ref()),
        ) {
            if !module.built_in && seen.insert(Arc::as_ptr(module)) {
                circuits.push(&module.circuit);
            }
        }
    }
    Ok(())
}

fn plan_routes(circuit: &Circuit, links: Vec<WireLink>) -> Result<Vec<Vec<Point>>, String> {
    if links.iter().all(|link| !link.auto) {
        return Ok(links.into_iter().map(|link| link.points).collect());
    }
    let mut draft = circuit.clone();
    let mut router = routing::Router::new(&draft);
    let mut routes = Vec::with_capacity(links.len());
    for (index, link) in links.into_iter().enumerate() {
        let route = if link.auto {
            router.best_path(&draft, &[link.ends()])
                .ok_or_else(|| format!("No clear route for link {index}. Move the components or specify a path."))?
        } else {
            link.points
        };
        router.add_path(&mut draft, &route);
        routes.push(route);
    }
    Ok(routes)
}

fn complete_routes(candidate: &mut Circuit, before: &Circuit, routes: &[Vec<Point>]) {
    for route in routes {
        candidate.wire_path(route);
    }
    candidate.join_new_contacts(before);
}

fn arrangement_quality(circuit: &Circuit) -> Value {
    let metrics = crate::workbench::lint::metrics(circuit);
    let findings = crate::workbench::lint::lint(circuit);
    let errors = findings.iter().filter(|item| item.rule.is_error()).count();
    json!({"crossings": metrics.crossings, "bends": metrics.bends, "wire_length": metrics.wire_length,
        "errors": errors, "warnings": findings.len() - errors,
        "findings": findings.iter().map(|item| json!({
            "rule": item.rule.id(), "severity": if item.rule.is_error() { "error" } else { "warning" },
            "components": item.components, "at": [item.at.0, item.at.1], "message": item.message
        })).collect::<Vec<_>>()})
}

fn route_pins(circuit: &Circuit) -> BTreeMap<Point, Vec<Value>> {
    let mut pins = BTreeMap::<Point, Vec<Value>>::new();
    for (index, node) in circuit.nodes.iter().enumerate() {
        for (pin_index, (pin, at)) in node.positioned_pins().enumerate() {
            pins.entry(at).or_default().push(json!({
                "component": index, "pin": pin_index, "name": node.pin_name(&pin),
            }));
        }
    }
    pins
}

fn route_connectivity(
    before: &Connectivity,
    after: &Connectivity,
    points: impl IntoIterator<Item = Point>,
    pins: &BTreeMap<Point, Vec<Value>>,
) -> Vec<Value> {
    let points = points.into_iter().map(|at| (at, at));
    let problems: BTreeMap<_, _> = routing::connection_changes(before, after, points)
        .map(|(at, change)| {
            let (code, message) = match change {
                ConnectionChange::Lost => (
                    "lostEndpoint",
                    "The route would remove a preserved endpoint.",
                ),
                ConnectionChange::Merged => (
                    "joinedNets",
                    "The route would join previously separate nets.",
                ),
                ConnectionChange::Split => {
                    ("splitNet", "The route would disconnect an existing branch.")
                }
            };
            ((at, code), message)
        })
        .collect();
    problems
        .into_iter()
        .map(|((Point(x, y), code), message)| {
            json!({
                "at": [x, y], "code": code, "category": "connectivity", "severity": "error",
                "message": message, "pins": pins.get(&Point(x, y)),
            })
        })
        .collect()
}

struct ElectricalRouteIssue {
    at: Point,
    issue: crate::sim::NetIssue,
    pins: Vec<Value>,
    wires: Vec<usize>,
}

fn route_diagnostics(
    circuit: &Circuit, kernel: crate::sim::Kernel, pins: &BTreeMap<Point, Vec<Value>>,
) -> Vec<Value> {
    let mut diagnostics: Vec<_> = crate::workbench::lint::lint(circuit).into_iter().map(|finding| {
        let at = finding.at;
        json!({
            "at": [at.0, at.1],
            "code": finding.rule.id(),
            "category": "layout",
            "severity": if finding.rule.is_error() { "error" } else { "warning" },
            "components": finding.components,
            "wire": finding.wire,
            "pins": pins.get(&at),
            "message": finding.message,
        })
    }).collect();
    let signals = crate::sim::Simulator::with_kernel(circuit, kernel).signal_view();
    for (present, code, message) in [
        (
            signals.oscillating,
            "oscillation",
            "The candidate circuit oscillates.",
        ),
        (
            signals.hierarchy_truncated,
            "hierarchyTruncated",
            "The candidate could not be fully expanded for simulation.",
        ),
    ] {
        if present {
            diagnostics.push(json!({
                "code": code, "category": "electrical", "severity": "error", "message": message,
            }));
        }
    }
    let mut affected = BTreeMap::<usize, ElectricalRouteIssue>::new();
    for (&at, terminals) in pins {
        if let Some(net) = signals.read_net(ROOT_SCOPE, at)
            && let Some(issue) = net.diagnostic()
        {
            affected.entry(net.index).or_insert_with(|| ElectricalRouteIssue {
                at, issue, pins: Vec::new(), wires: Vec::new(),
            }).pins.extend(terminals.iter().cloned());
        }
    }
    for (wire_index, wire) in circuit.wires.iter().enumerate() {
        if let Some(net) = signals.scoped_net(ROOT_SCOPE, wire.0)
            && let Some(entry) = affected.get_mut(&net)
        {
            entry.wires.push(wire_index);
        }
    }
    diagnostics.extend(affected.into_values().map(|finding| json!({
        "at": [finding.at.0, finding.at.1], "code": finding.issue.code(),
        "category": "electrical", "severity": "error",
        "pins": finding.pins, "wires": finding.wires, "message": finding.issue.message(),
    })));
    diagnostics
}

pub(super) fn history_reply(document: &logicraft_session::Document, done: usize) -> Value {
    json!({
        "steps": done,
        "components": document.circuit().nodes.len(),
        "wires": document.circuit().wires.len(),
        "can_undo": document.can_undo(),
        "can_redo": document.can_redo(),
        "unsaved_changes": document.dirty(),
    })
}

pub(super) fn replacement_circuit(
    a: &Args,
    path: Option<&std::path::Path>,
    current: &Circuit,
) -> Result<Circuit, String> {
    let document = native_document(a)?;
    let replacement = crate::format::decode_replacement(&document, path, current)?;
    if replacement.analog.is_some() != current.analog.is_some() {
        return Err("The document has the other simulation domain. Use new_circuit first.".into());
    }
    Ok(replacement)
}

pub(super) fn replacement_reply(circuit: &Circuit) -> Value {
    json!({
        "components": circuit.nodes.len(),
        "wires": circuit.wires.len(),
        "unsupported_parts": circuit.unsupported(),
    })
}
