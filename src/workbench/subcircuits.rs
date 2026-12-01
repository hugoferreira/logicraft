//! Definition edits and extraction shared by the editor and MCP.
use super::{
    Arc, Circuit, Context, GRID, Kind, Module, Node, PathBuf, Point, Region, Selected, Tool, Ui,
    Workbench, egui,
};
use crate::circuit::{
    Wire,
    topology::{Connectivity, ExpandedCircuit, ROOT_SCOPE},
};
use crate::subcircuit::{MAX_PUBLIC_PORTS, ModuleSetting, component};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub(super) struct ExtractionDialog {
    original: Circuit,
    draft: Extraction,
    name: String,
    names: Vec<String>,
    error: Option<String>,
}

pub(super) struct DefinitionEdit {
    target: Arc<Module>,
    pub(super) editor: Box<Workbench>,
    instances: usize,
    error: Option<String>,
}

#[derive(Clone)]
struct Boundary {
    inside: Vec<Point>,
    outside: Vec<Point>,
    output: bool,
    bidirectional: bool,
    bits: u8,
    name: String,
}

#[derive(Clone)]
pub(super) struct Extraction {
    inner: Circuit,
    outer: Circuit,
    boundary: Vec<Boundary>,
    origin: Point,
}

fn contacts(circuit: &Circuit) -> BTreeSet<Point> {
    circuit
        .nodes
        .iter()
        .flat_map(|node| node.positioned_pins().map(|(_, at)| at))
        .chain(circuit.wires.iter().flat_map(|wire| [wire.0, wire.1]))
        .collect()
}

// A selection may cut several branches of a net. Retain a representative of
// every surviving fragment on each side, including connections through tunnels.
fn fragments(circuit: &Circuit, original: &Connectivity) -> BTreeMap<usize, Vec<Point>> {
    let current = Connectivity::new(&ExpandedCircuit::new(circuit));
    let mut seen = BTreeSet::new();
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for point in contacts(circuit) {
        let key = (ROOT_SCOPE, point);
        if let (Some(&old), Some(&new)) = (original.points.get(&key), current.points.get(&key))
            && seen.insert((old, new))
        {
            groups.entry(old).or_default().push(point);
        }
    }
    groups
}

fn driven_nets(circuit: &Circuit, original: &Connectivity) -> BTreeSet<usize> {
    circuit
        .nodes
        .iter()
        .flat_map(|node| {
            node.simulation_pins().into_iter().filter_map(|pin| {
                let bidirectional = node
                    .module
                    .as_ref()
                    .zip(pin.channel)
                    .and_then(|(module, index)| module.ports.get(usize::from(index)))
                    .is_some_and(|port| port.bidirectional);
                (pin.output || bidirectional)
                    .then(|| {
                        original
                            .points
                            .get(&(ROOT_SCOPE, node.transform(pin.offset)))
                            .copied()
                    })
                    .flatten()
            })
        })
        .collect()
}

fn net_names(circuit: &Circuit, original: &Connectivity) -> BTreeMap<usize, String> {
    let mut names = BTreeMap::new();
    for node in &circuit.nodes {
        if matches!(
            node.kind,
            Kind::Input | Kind::Output | Kind::Tunnel | Kind::Clock
        ) && !node.label.trim().is_empty()
        {
            for (_, point) in node.positioned_pins() {
                if let Some(&net) = original.points.get(&(ROOT_SCOPE, point)) {
                    names
                        .entry(net)
                        .or_insert_with(|| node.label.trim().to_owned());
                }
            }
        }
    }
    names
}

fn unique_name(names: &mut BTreeSet<String>, base: &str) -> String {
    if names.insert(base.into()) {
        return base.into();
    }
    (2..)
        .find_map(|suffix| {
            let candidate = format!("{base} {suffix}");
            names.insert(candidate.clone()).then_some(candidate)
        })
        .unwrap()
}

fn names_in(circuit: &Circuit) -> Vec<Arc<Module>> {
    fn collect(circuit: &Circuit, found: &mut Vec<Arc<Module>>, seen: &mut HashSet<*const Module>) {
        for module in circuit
            .subcircuits
            .iter()
            .chain(circuit.nodes.iter().filter_map(|node| node.module.as_ref()))
        {
            if module.embedded && seen.insert(Arc::as_ptr(module)) {
                found.push(module.clone());
                collect(&module.circuit, found, seen);
            }
        }
    }
    let mut found = Vec::new();
    collect(circuit, &mut found, &mut HashSet::new());
    found
}

fn on_circuit_grid(point: Point) -> bool {
    i64::from(point.0).abs().max(i64::from(point.1).abs()) <= crate::format::MAX_COORDINATE
}

// Prefer a short wire when it can be routed without touching another joint.
// Tunnels preserve the net when both bends would make unintended connections.
fn attach(circuit: &mut Circuit, point: Point, pin: Point, label: &str) {
    if point == pin {
        return;
    }
    let occupied = contacts(circuit);
    for bend in [Point(point.0, pin.1), Point(pin.0, point.1)] {
        let legs = [Wire(point, bend), Wire(bend, pin)];
        if (bend == point || bend == pin || !circuit.wires.iter().any(|wire| wire.contains(bend)))
            && !occupied
                .iter()
                .any(|&at| at != point && at != pin && legs.iter().any(|wire| wire.contains(at)))
        {
            for wire in legs {
                if wire.0 != wire.1
                    && !circuit
                        .wires
                        .iter()
                        .any(|other| *other == wire || *other == Wire(wire.1, wire.0))
                {
                    circuit.wires.push(wire);
                }
            }
            return;
        }
    }
    for at in [point, pin] {
        if !circuit
            .nodes
            .iter()
            .any(|node| node.kind == Kind::Tunnel && node.pos == at && node.label == label)
        {
            circuit.nodes.push(Node::new(Kind::Tunnel, at, label));
        }
    }
}

impl Extraction {
    pub(super) fn prepare(circuit: &Circuit, region: &Region) -> Result<Self, String> {
        if circuit.analog.is_some() || region.nodes.is_empty() {
            return Err("Select one or more components in a digital circuit.".into());
        }
        if region.nodes.iter().any(|&index| {
            circuit.nodes[index].port_id().is_some()
                || circuit.nodes[index].parameter_id().is_some()
        }) {
            return Err(
                "Keep public ports and exposed parameters in their current definition.".into(),
            );
        }
        let expanded = ExpandedCircuit::new(circuit);
        if expanded.truncated {
            return Err("The circuit exceeds the connectivity limit.".into());
        }
        let original = Connectivity::new(&expanded);
        let inner = region.fragment(circuit);
        let mut outer = circuit.clone();
        region.remove(&mut outer);
        let inner_groups = fragments(&inner, &original);
        let outer_groups = fragments(&outer, &original);
        let inner_driven = driven_nets(&inner, &original);
        let outer_driven = driven_nets(&outer, &original);
        let known_names = net_names(circuit, &original);
        let mut used = BTreeSet::new();
        let mut boundary = Vec::new();
        for (net, inside) in inner_groups {
            let Some(outside) = outer_groups.get(&net) else {
                continue;
            };
            let internal = inner_driven.contains(&net);
            let external = outer_driven.contains(&net);
            let fallback = format!(
                "{} {}",
                if internal && !external { "Out" } else { "In" },
                boundary.len() + 1
            );
            boundary.push(Boundary {
                inside,
                outside: outside.clone(),
                output: internal && !external,
                bidirectional: internal && external,
                bits: (u64::BITS - original.width_masks[net].leading_zeros()).max(1) as u8,
                name: unique_name(&mut used, known_names.get(&net).unwrap_or(&fallback)),
            });
        }
        if boundary.len() > MAX_PUBLIC_PORTS {
            return Err(format!(
                "A subcircuit can have up to {MAX_PUBLIC_PORTS} public pins."
            ));
        }
        let origin = inner.nodes[0].pos;
        Ok(Self {
            inner,
            outer,
            boundary,
            origin,
        })
    }

    pub(super) fn names(&self) -> Vec<String> {
        self.boundary.iter().map(|port| port.name.clone()).collect()
    }

    pub(super) fn preview(&self) -> Vec<serde_json::Value> {
        self.boundary.iter().map(|port| serde_json::json!({
            "name": port.name, "bits": port.bits,
            "direction": if port.bidirectional { "inout" } else if port.output { "output" } else { "input" },
        })).collect()
    }

    pub(super) fn finish(
        mut self,
        name: &str,
        names: &[String],
    ) -> Result<(Circuit, usize), String> {
        let name = name.trim();
        if name.is_empty() || name.contains(['/', '\\']) {
            return Err("Give the subcircuit a name without path separators.".into());
        }
        if self.boundary.len() != names.len() {
            return Err("Supply one name per public pin.".into());
        }
        let mut used_names = names_in(&self.outer)
            .into_iter()
            .chain(names_in(&self.inner))
            .map(|module| module.path.to_string_lossy().into_owned())
            .collect();
        let name = unique_name(&mut used_names, name);
        let inner_points = contacts(&self.inner);
        let x_min = inner_points
            .iter()
            .map(|at| at.0)
            .min()
            .unwrap_or(self.origin.0);
        let x_max = inner_points
            .iter()
            .map(|at| at.0)
            .max()
            .unwrap_or(self.origin.0);
        let mut tunnels: BTreeSet<_> = self
            .inner
            .nodes
            .iter()
            .chain(&self.outer.nodes)
            .filter(|node| node.kind == Kind::Tunnel)
            .map(|node| node.label.clone())
            .collect();
        let mut labels = Vec::new();
        for (i, (port, label)) in self.boundary.iter().zip(names).enumerate() {
            let y = self.origin.1 + i as i32 * GRID;
            let at = Point(
                if port.output {
                    x_max + 2 * GRID
                } else {
                    x_min - 2 * GRID
                },
                y,
            );
            if !on_circuit_grid(at) {
                return Err(
                    "There is no room for the inferred pins in the schematic coordinate range."
                        .into(),
                );
            }
            let mut terminal = Node::new(
                if port.output {
                    Kind::Output
                } else {
                    Kind::Input
                },
                at,
                label.trim(),
            );
            terminal.module_setting = Some(Arc::new(ModuleSetting::Port(i as u64 + 1)));
            terminal.bits = port.bits;
            if port.bidirectional {
                terminal.bidirectional = Some(true);
                terminal.three_state = true;
                terminal.high_z = true;
            }
            let tunnel = unique_name(&mut tunnels, &format!("{name} · {}", label.trim()));
            self.inner.nodes.push(terminal);
            for &point in &port.inside {
                attach(&mut self.inner, point, at, &tunnel);
            }
            labels.push(tunnel);
        }
        self.inner.symbol.explicit_ports = true;
        let mut module = Module::from_circuit(PathBuf::from(&name), self.inner)?;
        module.embedded = true;
        let module = Arc::new(module);
        let occupied = contacts(&self.outer);
        let mut block = component(module.clone(), self.origin);
        let first = occupied
            .iter()
            .map(|at| at.1)
            .min()
            .unwrap_or(self.origin.1);
        let last = occupied
            .iter()
            .map(|at| at.1)
            .max()
            .unwrap_or(self.origin.1);
        let room = (self.boundary.len() as i32 + 2) * GRID;
        let nearby =
            (0..=12).flat_map(|delta| [self.origin.1 + delta * GRID, self.origin.1 - delta * GRID]);
        let y = nearby
            .chain([first - room, last + GRID])
            .find(|&y| {
                block.pos.1 = y;
                on_circuit_grid(block.pos)
                    && block.positioned_pins().all(|(_, at)| {
                        on_circuit_grid(at)
                            && !occupied.contains(&at)
                            && !self.outer.wires.iter().any(|wire| wire.contains(at))
                    })
            })
            .ok_or("There is no room near the selection for the block pins.")?;
        block.pos.1 = y;
        for (port, (_, at)) in module.ports.iter().zip(block.positioned_pins()) {
            let index = port.id.unwrap() as usize - 1;
            for &point in &self.boundary[index].outside {
                attach(&mut self.outer, point, at, &labels[index]);
            }
        }
        let index = self.outer.nodes.len();
        self.outer.nodes.push(block);
        self.outer.subcircuits.push(module);
        if ExpandedCircuit::new(&self.outer).truncated {
            return Err("The extracted circuit would exceed the connectivity limit.".into());
        }
        Ok((self.outer, index))
    }
}

impl Workbench {
    pub(super) fn embedded_modules(&self) -> Vec<Arc<Module>> {
        names_in(&self.circuit)
    }

    pub(super) fn embedded_module(&self, name: &str) -> Result<Arc<Module>, String> {
        let mut matches = self
            .embedded_modules()
            .into_iter()
            .filter(|module| module.path.to_string_lossy() == name);
        let module = matches
            .next()
            .ok_or_else(|| format!("No embedded subcircuit named {name}."))?;
        if matches.next().is_some() {
            return Err(format!(
                "Several definitions are named {name}. Save and reopen to assign distinct names."
            ));
        }
        Ok(module)
    }

    pub(super) fn open_definition_editor(
        &mut self,
        ctx: &Context,
        target: Arc<Module>,
    ) -> Result<(), String> {
        let instances = instance_count(&self.circuit, &target, &mut HashMap::new());
        if !target.embedded
            || (instances == 0
                && !self
                    .embedded_modules()
                    .iter()
                    .any(|module| Arc::ptr_eq(module, &target)))
        {
            return Err("Edit a definition embedded in this document. Use Make unique to copy a file-backed definition here.".into());
        }
        let mut circuit = target.circuit.clone();
        let mut id = circuit
            .nodes
            .iter()
            .filter_map(|node| node.port_id().or_else(|| node.parameter_id()))
            .max()
            .unwrap_or(0);
        if !circuit.symbol.explicit_ports {
            for port in &target.ports {
                let node = &mut circuit.nodes[port.node];
                if node.port_id().is_none() {
                    let port_id = port.id.unwrap();
                    id = id.max(port_id);
                    node.module_setting = Some(Arc::new(ModuleSetting::Port(port_id)));
                }
            }
            circuit.symbol.explicit_ports = true;
        }
        self.release_control();
        self.release_keyboard();
        let mut editor = Box::new(Self::headless(ctx, None));
        editor.load(circuit, target.path.to_string_lossy().into_owned(), None);
        editor.editing_definition = true;
        editor.last_definition_id = id;
        self.definition_edit = Some(DefinitionEdit {
            target,
            editor,
            instances,
            error: None,
        });
        Ok(())
    }

    pub(super) fn close_definition_editor(&mut self, apply: bool) -> Result<(), String> {
        let Some(edit) = self.definition_edit.as_mut() else {
            return Err("No subcircuit definition is open for editing.".into());
        };
        if edit.editor.definition_edit.is_some() {
            return edit.editor.close_definition_editor(apply);
        }
        if apply && edit.editor.dirty() {
            let target = edit.target.clone();
            let draft = edit.editor.circuit.clone();
            self.publish_definition(&target, draft)?;
        }
        self.definition_edit = None;
        Ok(())
    }

    fn publish_definition(
        &mut self,
        target: &Arc<Module>,
        mut draft: Circuit,
    ) -> Result<(), String> {
        if draft.symbol.layout == crate::circuit::SymbolLayout::Custom {
            for port in &target.ports {
                let Some(id) = port.id else { continue };
                if let Some(node) = draft.nodes.iter().find(|node| node.port_id() == Some(id))
                    && node.label != port.name
                    && !draft.symbol.custom_pins.contains_key(&node.label)
                    && let Some(offset) = draft.symbol.custom_pins.remove(&port.name)
                {
                    draft.symbol.custom_pins.insert(node.label.clone(), offset);
                }
            }
        }
        let mut module = Module::from_circuit(target.path.clone(), draft)?;
        if !module.supported_layout || module.generic {
            return Err("The definition needs a usable symbol and pin layout.".into());
        }
        module.embedded = true;
        let mut circuit = self.circuit.clone();
        let module = Arc::new(module);
        let found = replace_definition(&mut circuit, target, &module, &mut HashMap::new())?;
        if !found {
            return Err("The original definition is no longer in this document.".into());
        }
        self.edit(|parent| *parent = circuit);
        self.property = None;
        Ok(())
    }

    pub(super) fn make_definition_unique(&mut self, index: usize) -> Result<(), String> {
        let mut instance = self.circuit.nodes[index].clone();
        let source = instance
            .module
            .as_ref()
            .filter(|module| !module.built_in)
            .ok_or("Select a user subcircuit to make unique.")?;
        let mut names = self
            .embedded_modules()
            .iter()
            .map(|module| module.path.to_string_lossy().into_owned())
            .collect();
        let stem = source
            .path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("Subcircuit");
        let name = unique_name(&mut names, &format!("{stem} copy"));
        let mut definition = (**source).clone();
        definition.path = PathBuf::from(&name);
        definition.embedded = true;
        instance.original_id = name;
        let definition = Arc::new(definition);
        instance.module = Some(definition.clone());
        self.edit(|circuit| {
            circuit.set_node(index, instance);
            circuit.subcircuits.push(definition);
        });
        Ok(())
    }

    pub(super) fn author_module_setting(&mut self, ui: &mut Ui, node: &mut Node) {
        let kind = if self.editing_definition
            && matches!(node.kind, Kind::Input | Kind::Output | Kind::Clock)
        {
            ModuleSetting::Port as fn(u64) -> ModuleSetting
        } else if node.kind == Kind::Constant {
            ModuleSetting::Parameter as fn(u64) -> ModuleSetting
        } else {
            return;
        };
        let title = if node.kind == Kind::Constant {
            "Expose value as parameter"
        } else {
            "Public pin"
        };
        let mut checked = node.module_setting.is_some();
        if ui.checkbox(&mut checked, title).changed() {
            if checked {
                let latest = self
                    .circuit
                    .nodes
                    .iter()
                    .filter_map(|node| node.port_id().or_else(|| node.parameter_id()))
                    .max()
                    .unwrap_or(0);
                if let Some(next) = latest.max(self.last_definition_id).checked_add(1) {
                    self.last_definition_id = next;
                    node.module_setting = Some(Arc::new(kind(next)));
                }
            } else {
                node.module_setting = None;
            }
        }
    }

    pub(super) fn draw_definition_editor(&mut self, ui: &mut Ui) {
        if let Some(edit) = self.definition_edit.as_mut()
            && edit.editor.definition_edit.is_some()
        {
            edit.editor.draw_definition_editor(ui);
            return;
        }
        let Some(edit) = self.definition_edit.as_ref() else {
            return;
        };
        let ctx = ui.ctx().clone();
        let mut close = None;
        egui::Panel::top("definition edit").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "Editing {} · {} instance(s)",
                    edit.editor.title, edit.instances
                ));
                if ui.button("Apply definition").clicked() {
                    close = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    close = Some(false);
                }
            });
            if let Some(error) = &edit.error {
                ui.label(error);
            }
        });
        if ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if let Some(apply) = close {
            match self.close_definition_editor(apply) {
                Ok(()) if self.definition_edit.is_none() => {
                    ctx.request_repaint();
                    return;
                }
                Ok(()) => {}
                Err(error) => self.definition_edit.as_mut().unwrap().error = Some(error),
            }
        }
        self.definition_edit.as_mut().unwrap().editor.draw(ui);
    }

    pub(super) fn start_extraction(&mut self) {
        match Extraction::prepare(&self.circuit, &self.selection()) {
            Ok(draft) => {
                self.extraction = Some(ExtractionDialog {
                    original: self.circuit.clone(),
                    names: draft.names(),
                    draft,
                    name: "Subcircuit".into(),
                    error: None,
                })
            }
            Err(message) => self.notice = Some(message),
        }
    }

    pub(super) fn publish_extraction(&mut self, circuit: Circuit, index: usize) {
        self.edit(|parent| *parent = circuit);
        self.change_tool(Tool::Select);
        self.select(Some(Selected::Node(index)));
    }

    pub(super) fn extraction_dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.extraction.take() else {
            return;
        };
        let response = egui::Modal::new(egui::Id::new("extract subcircuit")).show(ctx, |ui| {
            ui.heading("Create subcircuit");
            ui.text_edit_singleline(&mut dialog.name);
            if dialog.names.is_empty() {
                ui.label("This selection has no connections to the rest of the circuit.");
            }
            egui::ScrollArea::vertical()
                .max_height(310.0)
                .show(ui, |ui| {
                    for (port, name) in dialog.draft.boundary.iter().zip(&mut dialog.names) {
                        ui.horizontal(|ui| {
                            ui.text_edit_singleline(name);
                            ui.label(format!(
                                "{} · {} bit",
                                if port.bidirectional {
                                    "In/out"
                                } else if port.output {
                                    "Output"
                                } else {
                                    "Input"
                                },
                                port.bits
                            ));
                        });
                    }
                });
            if let Some(error) = &dialog.error {
                ui.label(error);
            }
            ui.button("Create subcircuit").clicked()
        });
        if response.inner {
            if dialog.original != self.circuit {
                self.notice = Some("The circuit changed. Select the region again.".into());
                return;
            }
            // Keep the editable preview open if validation fails.
            match dialog.draft.clone().finish(&dialog.name, &dialog.names) {
                Ok((circuit, index)) => {
                    self.publish_extraction(circuit, index);
                    return;
                }
                Err(error) => dialog.error = Some(error),
            }
        }
        if !response.should_close() {
            self.extraction = Some(dialog);
        }
    }
}

fn instance_count(
    circuit: &Circuit,
    target: &Arc<Module>,
    cache: &mut HashMap<*const Module, usize>,
) -> usize {
    circuit
        .nodes
        .iter()
        .filter_map(|node| node.module.as_ref())
        .filter(|module| module.embedded)
        .fold(0usize, |total, module| {
            let key = Arc::as_ptr(module);
            let count = if Arc::ptr_eq(module, target) {
                1
            } else if let Some(&count) = cache.get(&key) {
                count
            } else {
                let count = instance_count(&module.circuit, target, cache);
                cache.insert(key, count);
                count
            };
            total.saturating_add(count)
        })
}

fn replace_definition(
    circuit: &mut Circuit,
    target: &Arc<Module>,
    revision: &Arc<Module>,
    cache: &mut HashMap<*const Module, Option<Arc<Module>>>,
) -> Result<bool, String> {
    fn revise(
        module: &Arc<Module>,
        target: &Arc<Module>,
        revision: &Arc<Module>,
        cache: &mut HashMap<*const Module, Option<Arc<Module>>>,
    ) -> Result<Option<Arc<Module>>, String> {
        if !module.embedded {
            return Ok(None);
        }
        if Arc::ptr_eq(module, target) {
            return Ok(Some(revision.clone()));
        }
        let key = Arc::as_ptr(module);
        if let Some(rebuilt) = cache.get(&key) {
            return Ok(rebuilt.clone());
        }
        let mut revised = (**module).clone();
        let rebuilt = if replace_definition(&mut revised.circuit, target, revision, cache)? {
            Some(Arc::new(revised))
        } else {
            None
        };
        cache.insert(key, rebuilt.clone());
        Ok(rebuilt)
    }
    let mut changed = false;
    for module in &mut circuit.subcircuits {
        if let Some(updated) = revise(module, target, revision, cache)? {
            *module = updated;
            changed = true;
        }
    }
    for index in 0..circuit.nodes.len() {
        let Some(module) = circuit.nodes[index].module.as_ref() else {
            continue;
        };
        if let Some(module) = revise(module, target, revision, cache)? {
            let mut node = circuit.nodes[index].clone();
            if let Some(values) = node.parameter_overrides() {
                module.validate_overrides(values)?;
            }
            node.module = Some(module);
            check_pin_changes(circuit, index, &node)?;
            circuit.set_node(index, node);
            changed = true;
        }
    }
    Ok(changed)
}

fn check_pin_changes(circuit: &Circuit, index: usize, revision: &Node) -> Result<(), String> {
    let old = &circuit.nodes[index];
    let old_module = old.module.as_ref().unwrap();
    let new_module = revision.module.as_ref().unwrap();
    let touches = |at| {
        circuit
            .nodes
            .iter()
            .enumerate()
            .any(|(i, node)| i != index && node.positioned_pins().any(|(_, point)| point == at))
    };
    for (pin, at) in old.positioned_pins() {
        let Some(port) = pin
            .channel
            .and_then(|channel| old_module.ports.get(usize::from(channel)))
        else {
            continue;
        };
        let matched = revision.positioned_pins().find_map(|(other, to)| {
            let other = new_module.ports.get(usize::from(other.channel?))?;
            port.matches(other).then_some((other, to))
        });
        if matched.is_some_and(|(other, to)| {
            (other.bits, other.output, other.bidirectional, to)
                == (port.bits, port.output, port.bidirectional, at)
        }) {
            continue;
        }
        let touching = touches(at);
        let wired = circuit
            .wires
            .iter()
            .any(|wire| wire.0 == at || wire.1 == at);
        let compatible = matched.is_some_and(|(other, _)| {
            (other.bits, other.output, other.bidirectional)
                == (port.bits, port.output, port.bidirectional)
        });
        if touching || (wired && !compatible) {
            return Err(format!(
                "Disconnect {} on {} before changing that pin.",
                port.name,
                old.display_label()
            ));
        }
        if let Some((_, to)) = matched
            && to != at
            && (touches(to)
                || (circuit.wires.iter().any(|wire| wire.contains(to))
                    && !old.positioned_pins().any(|(_, point)| point == to)))
        {
            return Err(format!(
                "Pin {} on {} would touch another connection.",
                port.name,
                old.display_label()
            ));
        }
    }
    for (pin, at) in revision.positioned_pins() {
        if let Some(port) = pin
            .channel
            .and_then(|channel| new_module.ports.get(usize::from(channel)))
            && !old_module
                .ports
                .iter()
                .any(|previous| previous.matches(port))
            && (touches(at) || circuit.wires.iter().any(|wire| wire.contains(at)))
        {
            return Err(format!(
                "New pin {} on {} would touch an existing connection.",
                port.name,
                old.display_label()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        circuit::Signal,
        format::CircuitDocument as _,
        sim::{Kernel, Simulator},
    };

    #[test]
    fn extraction_preserves_tunnel_nets_and_the_external_truth_table() {
        let nodes = vec![
            Node::new(Kind::Input, Point(-140, 0), "A"),
            Node::new(Kind::Output, Point(180, 0), "Y"),
            Node::new(Kind::Tunnel, Point(-100, 0), "link"),
            Node::new(Kind::Tunnel, Point(-40, 0), "link"),
            Node::new(Kind::Not, Point(20, 0), "Invert"),
        ];
        let [input, output] = nodes[4]
            .positioned_pins()
            .map(|(_, at)| at)
            .collect::<Vec<_>>()[..]
        else {
            panic!("expected two inverter pins");
        };
        let original = Circuit {
            nodes,
            wires: vec![
                Wire(Point(-140, 0), Point(-100, 0)),
                Wire(Point(-40, 0), input),
                Wire(output, Point(180, 0)),
            ],
            ..Default::default()
        };
        let selected = Region {
            nodes: vec![3, 4],
            wires: vec![1],
        };
        let draft = Extraction::prepare(&original, &selected).unwrap();
        assert_eq!(draft.boundary.len(), 2);
        let names = draft.names();
        let (extracted, block) = draft.finish("Inverter", &names).unwrap();
        let round_trip = Circuit::from_json(&extracted.to_json()).unwrap();
        assert_eq!(
            round_trip.nodes[block].module.as_ref().unwrap().ports.len(),
            2
        );
        for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
            let mut before = Simulator::with_kernel(&original, kernel);
            let mut after = Simulator::with_kernel(&round_trip, kernel);
            for value in [0, 1, 0] {
                let signal = Signal::Bits(value, 1);
                before.set_source(0, signal);
                after.set_source(0, signal);
                before.settle();
                after.settle();
                assert_eq!(
                    before.read_node(1, &original.nodes[1]),
                    Signal::Bits(1 - value, 1)
                );
                assert_eq!(
                    after.read_node(1, &round_trip.nodes[1]),
                    Signal::Bits(1 - value, 1),
                    "{kernel:?}"
                );
            }
        }
    }

    #[test]
    fn shared_definition_edits_keep_wiring_and_per_instance_values() {
        let mut value = Node::new(Kind::Constant, Point(0, 0), "Level");
        value.bits = 8;
        value.initial = 1;
        value.module_setting = Some(Arc::new(ModuleSetting::Parameter(1)));
        let mut pin = Node::new(Kind::Output, Point(80, 0), "Q");
        pin.bits = 8;
        let output = value.positioned_pins().next().unwrap().1;
        let definition = Circuit {
            wires: vec![Wire(output, pin.pos)],
            nodes: vec![value, pin],
            ..Default::default()
        };
        let mut definition = Module::from_circuit("Source".into(), definition).unwrap();
        definition.embedded = true;
        let definition = Arc::new(definition);
        let mut first = component(definition.clone(), Point(0, 0));
        first.module_setting = Some(Arc::new(ModuleSetting::Overrides([(1, 7)].into())));
        let second = component(definition.clone(), Point(0, 160));
        let mut root = Circuit::default();
        let mut outputs = Vec::new();
        for instance in [&first, &second] {
            let at = instance.positioned_pins().next().unwrap().1;
            let mut probe = Node::new(Kind::Output, at + Point(100, 0), "Probe");
            probe.bits = 8;
            root.wires.push(Wire(at, probe.pos));
            outputs.push(probe);
        }
        root.nodes = vec![first, second];
        root.nodes.extend(outputs);
        let ctx = Context::default();
        let mut workbench = Workbench::headless(&ctx, None);
        workbench.load(root.clone(), "Top".into(), None);
        workbench.open_definition_editor(&ctx, definition).unwrap();
        let editor = &mut workbench.definition_edit.as_mut().unwrap().editor;
        let mut value = editor.circuit.nodes[0].clone();
        value.initial = 4;
        editor.edit_node(0, value);
        let mut pin = editor.circuit.nodes[1].clone();
        pin.label = "Renamed".into();
        editor.edit_node(1, pin);
        workbench.close_definition_editor(true).unwrap();
        assert_eq!(root.wires, workbench.circuit.wires);
        let revised = workbench.circuit.nodes[0].module.as_ref().unwrap();
        assert!(Arc::ptr_eq(
            revised,
            workbench.circuit.nodes[1].module.as_ref().unwrap()
        ));
        assert_eq!(revised.ports[0].name, "Renamed");
        let round_trip = Circuit::from_json(&workbench.circuit.to_json()).unwrap();
        for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
            let mut sim = Simulator::with_kernel(&round_trip, kernel);
            sim.settle();
            assert_eq!(sim.read_node(2, &round_trip.nodes[2]), Signal::Bits(7, 8));
            assert_eq!(sim.read_node(3, &round_trip.nodes[3]), Signal::Bits(4, 8));
        }
        workbench.undo(false);
        assert_eq!(workbench.circuit, root);
        workbench.undo(true);
        workbench.make_definition_unique(1).unwrap();
        let round_trip = Circuit::from_json(&workbench.circuit.to_json()).unwrap();
        assert_ne!(
            round_trip.nodes[0].module.as_ref().unwrap().path,
            round_trip.nodes[1].module.as_ref().unwrap().path
        );
    }
}
