//! Scoped component references and electrical connectivity projections.
use super::{Args, Reply, index_or, node_index};
use crate::circuit::topology::{Connectivity, ExpandedCircuit, ROOT_SCOPE};
use crate::workbench::{Circuit, Kind, Point, Workbench};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(super) fn component_index(circuit: &Circuit, reference: &Value) -> Result<usize, String> {
    if let Some(label) = reference
        .as_str()
        .or_else(|| reference.get("label").and_then(Value::as_str))
    {
        if reference.get("index").is_some() {
            return Err("A component reference needs a label or an index.".into());
        }
        let mut found = circuit
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.label == label);
        let Some((id, _)) = found.next().filter(|_| !label.is_empty()) else {
            return Err(format!("No component is labelled `{label}` in this scope."));
        };
        if found.next().is_some() {
            return Err(format!(
                "The label `{label}` is ambiguous. Use its component index."
            ));
        }
        return Ok(id);
    }
    node_index(
        reference.get("index").unwrap_or(reference),
        circuit.nodes.len(),
    )
}

pub(super) fn scope_path<'a>(
    mut circuit: &'a Circuit,
    value: &Value,
) -> Result<(Vec<usize>, &'a Circuit), String> {
    let references = value
        .as_array()
        .ok_or("A path must be an array of subcircuit labels or indices.")?;
    let mut path = Vec::with_capacity(references.len());
    for reference in references {
        let index = component_index(circuit, reference)?;
        let node = &circuit.nodes[index];
        if !node.module_usable() {
            return Err(format!("Component {index} is not a usable subcircuit."));
        }
        path.push(index);
        circuit = &node.module.as_ref().unwrap().circuit;
    }
    Ok((path, circuit))
}

fn labels(circuit: &Circuit) -> HashMap<&str, usize> {
    let mut counts = HashMap::new();
    for node in &circuit.nodes {
        *counts.entry(node.label.as_str()).or_default() += 1;
    }
    counts
}

pub(super) fn pin_number(
    circuit: &Circuit,
    index: usize,
    pin: Option<&Value>,
) -> Result<usize, String> {
    let node = &circuit.nodes[index];
    let pins: Vec<_> = node.positioned_pins().collect();
    match pin.filter(|pin| !pin.is_null()) {
        None if pins.len() == 1 => Ok(0),
        None => Err(format!(
            "Component {index} has {} pins. Name one.",
            pins.len()
        )),
        Some(Value::String(name)) => {
            let mut matches = pins
                .iter()
                .enumerate()
                .filter(|(_, (pin, _))| node.pin_name(pin).eq_ignore_ascii_case(name));
            match (matches.next(), matches.next()) {
                (Some((i, _)), None) => Ok(i),
                (Some(_), Some(_)) => Err(format!(
                    "Component {index} has several pins named `{name}`. Use its pin index."
                )),
                _ => Err(format!(
                    "Component {index} has no pin `{name}`. its pins are: {}.",
                    pins.iter()
                        .map(|(pin, _)| node.pin_name(pin))
                        .collect::<Vec<_>>()
                        .join(", ")
                )),
            }
        }
        Some(pin) => node_index(pin, pins.len())
            .map_err(|_| format!("Component {index} has {} pins.", pins.len())),
    }
}

pub(super) fn pin_location(
    circuit: &Circuit,
    index: usize,
    pin: Option<&Value>,
) -> Result<Point, String> {
    let pin = pin_number(circuit, index, pin)?;
    Ok(circuit.nodes[index].positioned_pins().nth(pin).unwrap().1)
}

struct Member {
    endpoint: Value,
    driver: bool,
    load: bool,
    alias: Option<String>,
}

impl Workbench {
    pub(super) fn visible_component(&self, value: &Value) -> Result<usize, String> {
        if let Some(request) = value.get("path") {
            let (path, _) = scope_path(self.circuit(), request)?;
            let active = self
                .module_view()
                .map_or_else(Vec::new, |view| view.path.clone());
            if path != active {
                return Err(
                    "The component is in another scope. Open that instance with set_view.".into(),
                );
            }
        }
        component_index(self.visible_circuit(), value)
    }

    pub(super) fn component_list(&self, value: &Value) -> Result<Vec<usize>, String> {
        let mut ids = value
            .as_array()
            .ok_or("Expected an array of component references.")?
            .iter()
            .map(|value| self.visible_component(value))
            .collect::<Result<Vec<_>, _>>()?;
        ids.sort_unstable();
        ids.dedup();
        Ok(ids)
    }

    pub(super) fn component_indices(
        &self,
        args: &Args,
        key: &str,
    ) -> Result<Option<Vec<usize>>, String> {
        let value = args.get(key).filter(|value| !value.is_null());
        if value
            .and_then(Value::as_array)
            .is_some_and(|items| items.iter().all(Value::is_number))
        {
            return super::indices(args, key, self.visible_circuit().nodes.len());
        }
        value.map(|value| self.component_list(value)).transpose()
    }

    /// Traverses the expanded terminal graph once. After expansion, for P
    /// pins, L links, N expanded nodes and H parent label visits while
    /// resolving paths, uses expected O(P log P + L + N + H) time and
    /// O(P + L + N) space plus the stored reference paths.
    pub(super) fn tool_netlist(&self, a: &Args) -> Reply {
        if self.circuit().analog.is_some() {
            return Err("Netlist currently describes digital circuits.".into());
        }
        let active = self
            .module_view()
            .map_or_else(Vec::new, |view| view.path.clone());
        let path_argument = a.get("path").filter(|value| !value.is_null());
        let (path, local) = match path_argument {
            Some(value) => scope_path(self.circuit(), value)?,
            None => (active, self.visible_circuit()),
        };
        let expanded = ExpandedCircuit::new(self.circuit());
        let connections = Connectivity::new(&expanded);
        let wanted_scope = if path.is_empty() {
            ROOT_SCOPE
        } else {
            *expanded
                .scopes
                .get(&path)
                .ok_or("The requested subcircuit was not expanded.")?
        };
        let wanted = if let Some(anchor) = a.get("anchor").filter(|value| !value.is_null()) {
            let reference = anchor
                .get("component")
                .ok_or("A net anchor needs a component and pin.")?;
            if let Some(anchor_path) = reference.get("path")
                && scope_path(self.circuit(), anchor_path)?.0 != path
            {
                return Err("The anchor belongs to a different scope.".into());
            }
            let index = component_index(local, reference)?;
            let point = pin_location(local, index, anchor.get("pin"))?;
            let &net = connections
                .points
                .get(&(wanted_scope, point))
                .ok_or("No net at that pin.")?;
            BTreeSet::from([net])
        } else {
            connections
                .points
                .iter()
                .filter_map(|(&(scope, _), &net)| (scope == wanted_scope).then_some(net))
                .collect()
        };
        let mut numeric_paths = vec![&[][..]; expanded.scopes.len() + 1];
        for (path, &scope) in &expanded.scopes {
            numeric_paths[scope] = path;
        }
        let mut scopes = Vec::with_capacity(numeric_paths.len());
        for indexes in numeric_paths {
            let mut parent = self.circuit();
            let mut references = Vec::with_capacity(indexes.len());
            for &index in indexes {
                let node = &parent.nodes[index];
                let unique = !node.label.is_empty()
                    && !parent
                        .nodes
                        .iter()
                        .enumerate()
                        .any(|(i, n)| i != index && n.label == node.label);
                references.push(if unique {
                    json!(node.label)
                } else {
                    json!(index)
                });
                parent = &node.module.as_ref().unwrap().circuit;
            }
            scopes.push((references, labels(parent)));
        }
        let include_geometry = super::flag(a, "geometry");
        let mut nets = BTreeMap::<_, Vec<Member>>::new();
        for entry in &expanded.nodes {
            let (path, counts) = &scopes[entry.scope];
            for (i, (pin, at)) in entry.node.positioned_pins().enumerate() {
                let Some(&net) = connections.points.get(&(entry.scope, at)) else {
                    continue;
                };
                if !wanted.contains(&net) {
                    continue;
                }
                let node = &entry.node;
                let label = node.label.as_str();
                let reference = if !label.is_empty() && counts.get(label) == Some(&1) {
                    json!({"path":path,"label":label})
                } else {
                    json!({"path":path,"index":entry.index})
                };
                let port = node.module.as_ref().and_then(|module| module.ports.get(i));
                let bidirectional = port.is_some_and(|port| port.bidirectional);
                let tunnel = node.kind == Kind::Tunnel;
                let driver = !tunnel
                    && port.is_none()
                    && !entry.driven_in_parent()
                    && (pin.output || bidirectional);
                let boundary_input = entry.driven_in_parent();
                let load = !tunnel && (!pin.output || bidirectional || boundary_input);
                let mut endpoint = json!({"component":reference,"pin":i,"name":node.pin_name(&pin),
                    "kind":crate::format::kind_id(node.kind),"bits":pin.bits,"boundary":port.is_some() || boundary_input});
                if include_geometry {
                    endpoint["at"] = json!([at.0, at.1]);
                }
                nets.entry(net).or_default().push(Member {
                    endpoint,
                    driver,
                    load,
                    alias: (tunnel && !label.is_empty()).then(|| label.to_owned()),
                });
            }
        }
        let offset = index_or(a, "offset", 0)?;
        let limit = index_or(a, "limit", 128)?.clamp(1, 4096);
        let rows = nets
            .iter()
            .skip(offset)
            .take(limit)
            .map(|(&net, members)| {
                let aliases = members
                    .iter()
                    .filter_map(|m| m.alias.as_deref())
                    .collect::<BTreeSet<_>>();
                let drivers = members
                    .iter()
                    .enumerate()
                    .filter_map(|(i, m)| m.driver.then_some(i))
                    .collect::<Vec<_>>();
                let loads = members
                    .iter()
                    .enumerate()
                    .filter_map(|(i, m)| m.load.then_some(i))
                    .collect::<Vec<_>>();
                let mask = connections.width_masks[net];
                let widths = (0..64)
                    .filter_map(|bit| ((mask >> bit) & 1 != 0).then_some(bit + 1))
                    .collect::<Vec<_>>();
                json!({"net":net,"aliases":aliases,"widths":widths,"drivers":drivers,"loads":loads,
                "terminals":members.iter().map(|m| &m.endpoint).collect::<Vec<_>>()})
            })
            .collect::<Vec<_>>();
        Ok(
            json!({"path":scopes[wanted_scope].0,"revision":self.document_revision(),
            "offset":offset,"total":nets.len(),"truncated":expanded.truncated,"nets":rows}),
        )
    }
}
