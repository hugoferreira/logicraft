//! Digital connectivity derived from the schematic before evaluation.
use super::connections::NetPoints;
use super::{Circuit, GRID, Kind, Node, Point};
use crate::subcircuit::Port;
use std::collections::{BTreeMap, HashMap, HashSet};

pub const ROOT_SCOPE: usize = 0;
const MAX_EXPANDED_NODES: usize = 100_000;

type NetPoint = (usize, Point);
pub type ScopedNode = (usize, usize);

pub struct ExpandedNode {
    pub node: Node,
    pub scope: usize,
    pub index: usize,
    driven_in_parent: bool,
}

impl ExpandedNode {
    pub fn scoped_index(&self) -> ScopedNode {
        (self.scope, self.index)
    }

    pub fn driven_in_parent(&self) -> bool {
        self.driven_in_parent
    }
}

#[derive(Default)]
pub struct ExpandedCircuit {
    pub nodes: Vec<ExpandedNode>,
    links: Vec<(NetPoint, NetPoint)>,
    next_scope: usize,
    pub scopes: HashMap<Vec<usize>, usize>,
    pub scope_starts: Vec<usize>,
    pub truncated: bool,
}

impl ExpandedCircuit {
    pub fn new(circuit: &Circuit) -> Self {
        let mut expanded = Self::default();
        expanded.append(circuit, ROOT_SCOPE, &[], &[], None);
        expanded
    }

    fn append(
        &mut self,
        circuit: &Circuit,
        scope: usize,
        path: &[usize],
        ports: &[Port],
        overrides: Option<&BTreeMap<u64, u64>>,
    ) {
        if scope != ROOT_SCOPE {
            self.scopes.insert(path.to_vec(), scope);
            // Non-root scope IDs follow the expansion order.
            self.scope_starts.push(self.nodes.len());
        }
        self.nodes
            .extend(circuit.nodes.iter().enumerate().map(|(i, node)| {
                let mut node = node.clone();
                if let Some(value) = overrides.and_then(|values| values.get(&node.parameter_id()?))
                {
                    node.initial = *value;
                }
                ExpandedNode {
                    node,
                    scope,
                    index: i,
                    driven_in_parent: ports
                        .iter()
                        .any(|port| port.node == i && port.driven_from_parent()),
                }
            }));
        self.links.extend(
            circuit
                .wires
                .iter()
                .map(|wire| ((scope, wire.0), (scope, wire.1))),
        );
        let mut tunnels = HashMap::new();
        for (index, node) in circuit.nodes.iter().enumerate() {
            if node.kind == Kind::Fuse && node.initial == 0 {
                self.links
                    .push(((scope, node.pos), (scope, node.transform(Point(GRID, 0)))));
            }
            if node.kind == Kind::Tunnel {
                let name = node.label.trim();
                if !name.is_empty()
                    && let Some(previous) = tunnels.insert(name, node.pos)
                {
                    self.links.push(((scope, previous), (scope, node.pos)));
                }
            }
            if !node.module_usable() {
                continue;
            }
            let module = node.module.as_ref().unwrap();
            if self.nodes.len().saturating_add(module.circuit.nodes.len()) > MAX_EXPANDED_NODES {
                self.truncated = true;
                continue;
            }
            self.next_scope += 1;
            let child_scope = self.next_scope;
            for (port, (_, outer)) in module.ports.iter().zip(node.positioned_pins()) {
                let inner = module.circuit.nodes[port.node].pos;
                self.links.push(((scope, outer), (child_scope, inner)));
            }
            let mut child_path = path.to_vec();
            child_path.push(index);
            self.append(
                &module.circuit,
                child_scope,
                &child_path,
                &module.ports,
                node.parameter_overrides(),
            );
        }
    }
}

pub struct NodePins {
    pub nets: Vec<usize>,
    input_count: usize,
    pub primary_net: Option<usize>,
}

impl NodePins {
    #[inline(always)]
    pub fn inputs(&self) -> &[usize] {
        &self.nets[..self.input_count]
    }

    #[inline(always)]
    pub fn outputs(&self) -> &[usize] {
        &self.nets[self.input_count..]
    }
}

#[derive(Default)]
pub struct Connectivity {
    pub points: HashMap<NetPoint, usize>,
    pub pins: Vec<NodePins>,
    pub width_masks: Vec<u64>,
}

impl Connectivity {
    pub fn new(circuit: &ExpandedCircuit) -> Self {
        let mut points = NetPoints::new(0);
        let wires: Vec<_> = circuit
            .links
            .iter()
            .map(|&(a, b)| (points.intern(a), points.intern(b)))
            .collect();
        let raw_pins: Vec<_> = circuit
            .nodes
            .iter()
            .map(|entry| {
                let pins = entry.node.simulation_pins();
                let primary = pins
                    .iter()
                    .position(|pin| pin.output)
                    .or_else(|| (!pins.is_empty()).then_some(0));
                let externally_driven =
                    entry.driven_in_parent || entry.node.kind == Kind::Subcircuit;
                let input_count = if externally_driven {
                    pins.len()
                } else {
                    pins.iter().take_while(|pin| !pin.output).count()
                };
                let points: Vec<_> = pins
                    .into_iter()
                    .map(|pin| {
                        let point = entry.node.transform(pin.offset);
                        (points.intern((entry.scope, point)), pin.bits)
                    })
                    .collect();
                (points, input_count, primary)
            })
            .collect();
        let (mut points, mut groups) = points.finish();
        for (a, b) in wires {
            groups.join_into(a, b);
        }
        let mut width_masks = vec![0_u64; groups.len()];
        let pins: Vec<_> = raw_pins
            .into_iter()
            .map(|(points, input_count, primary)| {
                let nets: Vec<_> = points
                    .into_iter()
                    .map(|(index, bits)| {
                        let net = groups.root(index);
                        if let Some(bits) = bits {
                            width_masks[net] |= 1 << (bits - 1);
                        }
                        net
                    })
                    .collect();
                NodePins {
                    primary_net: primary.map(|index| nets[index]),
                    input_count,
                    nets,
                }
            })
            .collect();
        for index in points.values_mut() {
            *index = groups.root(*index);
        }
        Self {
            points,
            pins,
            width_masks,
        }
    }
}

pub fn bidirectional_ports(circuit: &Circuit) -> HashSet<usize> {
    let mut bidirectional = HashSet::new();
    let mut floating_inputs = Vec::new();
    for (index, node) in circuit.nodes.iter().enumerate() {
        if node.kind != Kind::Input {
            continue;
        }
        match node.bidirectional {
            Some(true) => {
                bidirectional.insert(index);
            }
            None if node.high_z && node.three_state => floating_inputs.push(index),
            _ => {}
        }
    }
    if floating_inputs.is_empty() {
        return bidirectional;
    }
    // Digital libraries encode shared bus pins as inputs that start disconnected.
    // Count actual internal drivers, including ones reached through tunnels or nested modules.
    let expanded = ExpandedCircuit::new(circuit);
    let connections = Connectivity::new(&expanded);
    let mut driven = vec![false; connections.width_masks.len()];
    for (index, entry) in expanded.nodes.iter().enumerate() {
        if !matches!(entry.node.kind, Kind::Input | Kind::Clock) && !entry.node.kind.pull() {
            for &net in connections.pins[index].outputs() {
                driven[net] = true;
            }
        }
    }
    bidirectional.extend(floating_inputs.into_iter().filter(|&index| {
        connections
            .points
            .get(&(ROOT_SCOPE, circuit.nodes[index].pos))
            .is_some_and(|&net| driven[net])
    }));
    bidirectional
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subcircuit::{Module, component};
    use std::sync::Arc;

    #[test]
    fn subcircuit_ports_infer_nested_drivers_through_tunnels() {
        let driver = Node::new(Kind::Constant, Point(0, 0), "");
        let (_, driver_output) = driver
            .positioned_pins()
            .find(|(pin, _)| pin.output)
            .unwrap();
        let child = Circuit {
            nodes: vec![driver, Node::new(Kind::Output, driver_output, "Q")],
            ..Circuit::default()
        };
        let child = Module::from_circuit("driver.logicraft".into(), child).unwrap();
        let instance = component(Arc::new(child), Point(60, 0));
        let (_, output) = instance.positioned_pins().next().unwrap();
        let root_bus = Point(-60, 0);
        let mut inferred = Node::new(Kind::Input, root_bus, "Bus");
        inferred.high_z = true;
        inferred.three_state = true;
        let mut explicit_input = inferred.clone();
        explicit_input.label = "Input only".into();
        explicit_input.bidirectional = Some(false);
        let mut undriven = inferred.clone();
        undriven.label = "Undriven".into();
        undriven.pos = Point(-60, 60);

        let parent = Circuit {
            nodes: vec![
                inferred,
                explicit_input,
                undriven,
                Node::new(Kind::Tunnel, root_bus, "shared"),
                Node::new(Kind::Tunnel, output, "shared"),
                instance,
            ],
            ..Circuit::default()
        };
        let module = Module::from_circuit("parent.logicraft".into(), parent).unwrap();
        let ports: Vec<_> = module
            .ports
            .iter()
            .map(|port| (port.name.as_str(), port.bidirectional))
            .collect();
        assert_eq!(
            ports,
            [("Bus", true), ("Input only", false), ("Undriven", false)]
        );
    }
}
