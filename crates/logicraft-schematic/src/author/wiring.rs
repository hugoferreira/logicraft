//! Pin allocation, wire routing, and terminal partition validation.

use super::{NetIntent, PinChoice};
use crate::routing;
use logicraft_circuit::circuit::topology::{Connectivity, ExpandedCircuit, ROOT_SCOPE};
use logicraft_circuit::circuit::{Circuit, GRID, Kind, Node, Point, Wire};
use logicraft_circuit::connections::NetGroups;
use std::collections::{BTreeSet, HashMap};

pub(super) type Terminal = (usize, usize);
pub(super) type Assignments = HashMap<Terminal, usize>;

/// A pair of indices into the declared nets and their terminals.
type NetSlot = (usize, usize);

#[derive(Clone)]
pub(super) struct Net {
    pub(super) id: String,
    pub(super) terminals: Vec<Terminal>,
}

impl Net {
    /// O(T × P) time for T terminals with up to P pins per component.
    /// Pin enumeration uses O(P) scratch.
    pub(super) fn drivers<'a>(
        &'a self,
        circuit: &'a Circuit,
    ) -> impl Iterator<Item = Terminal> + 'a {
        self.terminals
            .iter()
            .copied()
            .filter(move |&(id, pin)| output(&circuit.nodes[id], pin))
    }
}

struct RequestedTerminal {
    component: usize,
    pin: Option<usize>,
}

pub(super) struct NetGraph {
    pub(super) nets: Vec<Net>,
    pub(super) assignments: Assignments,
    pub(super) automatic: Vec<Vec<NetSlot>>,
}

impl NetGraph {
    pub(super) fn new(
        circuit: &Circuit,
        components: &[&str],
        declared: &[NetIntent],
    ) -> Result<Self, String> {
        let mut names = BTreeSet::new();
        let mut assignments = HashMap::new();
        let mut pending = Vec::with_capacity(declared.len());
        let mut automatic = vec![Vec::new(); circuit.nodes.len()];
        let pin_counts: Vec<_> = circuit
            .nodes
            .iter()
            .map(|node| node.positioned_pins().count())
            .collect();
        for (index, entry) in declared.iter().enumerate() {
            let id = entry.id.as_str();
            if id.trim().is_empty() {
                return Err("Each net needs a nonempty id.".into());
            }
            if !names.insert(id) {
                return Err(format!("Duplicate net id `{id}`."));
            }
            if entry.pins.len() < 2 {
                return Err(format!("Net `{id}` needs at least two terminals."));
            }
            let terminals = entry
                .pins
                .iter()
                .enumerate()
                .map(|(slot, terminal)| {
                    let component = terminal.component;
                    let node = circuit
                        .nodes
                        .get(component)
                        .ok_or_else(|| format!("No declared component {component}."))?;
                    let name = components[component];
                    let pin = match terminal.pin {
                        PinChoice::Interchangeable if node.kind.has_interchangeable_inputs() => {
                            automatic[component].push((index, slot));
                            return Ok(RequestedTerminal {
                                component,
                                pin: None,
                            });
                        }
                        PinChoice::Interchangeable => {
                            return Err(format!(
                                "Component {name:?} has no interchangeable inputs."
                            ));
                        }
                        PinChoice::Fixed(pin) if pin < pin_counts[component] => pin,
                        PinChoice::Fixed(pin) => {
                            return Err(format!("Component {name:?} has no pin {pin}."));
                        }
                    };
                    if assignments.insert((component, pin), index).is_some() {
                        return Err(format!(
                            "Terminal {pin} of `{name}` appears more than once."
                        ));
                    }
                    Ok(RequestedTerminal {
                        component,
                        pin: Some(pin),
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            pending.push((id, terminals));
        }

        for (component, requested) in automatic.iter().enumerate() {
            if requested.is_empty() {
                continue;
            }
            let available: Vec<_> = circuit.nodes[component]
                .positioned_pins()
                .enumerate()
                .filter(|&(index, (pin, _))| {
                    !pin.output && !assignments.contains_key(&(component, index))
                })
                .map(|(index, _)| index)
                .collect();
            if requested.len() > available.len() {
                let name = components[component];
                return Err(format!(
                    "Component {name:?} has too few free interchangeable inputs."
                ));
            }
            for (&(net, slot), pin) in requested.iter().zip(available) {
                pending[net].1[slot].pin = Some(pin);
                assignments.insert((component, pin), net);
            }
        }

        let nets = pending
            .into_iter()
            .map(|(id, terminals)| Net {
                id: id.to_owned(),
                terminals: terminals
                    .into_iter()
                    .map(|terminal| {
                        (
                            terminal.component,
                            terminal.pin.expect("every delegated pin was assigned"),
                        )
                    })
                    .collect(),
            })
            .collect();
        Ok(Self {
            nets,
            assignments,
            automatic,
        })
    }
}

pub(super) fn output(node: &Node, pin: usize) -> bool {
    node.kind != Kind::Tunnel
        && node
            .positioned_pins()
            .nth(pin)
            .is_some_and(|(pin, _)| pin.output)
}

pub(super) fn terminal(circuit: &Circuit, (id, pin): Terminal) -> Point {
    circuit.nodes[id].positioned_pins().nth(pin).unwrap().1
}

/// Attach each terminal to a nearby point of the growing tree. At most 16
/// candidates are passed to the router each time. For T terminals in a net
/// the tree candidate scan costs O(T² log T) time and O(T) scratch space.
pub(super) fn route_nets<'a>(
    circuit: &mut Circuit,
    nets: impl Iterator<Item = &'a Net>,
    priority: routing::RoutePriority,
) -> Result<(), &'a Net> {
    let mut router = routing::Router::new(circuit);
    for net in nets {
        let source = net.drivers(circuit).next().unwrap_or(net.terminals[0]);
        let from = terminal(circuit, source);
        let mut contacts = BTreeSet::from([from]);
        let mut tree = Vec::<Wire>::new();
        for &pin in net.terminals.iter() {
            let to = terminal(circuit, pin);
            if contacts.contains(&to) || tree.iter().any(|wire| wire.contains(to)) {
                contacts.insert(to);
                continue;
            }
            let mut pairs = contacts
                .iter()
                .copied()
                .map(|point| (point, to))
                .collect::<Vec<_>>();
            for &Wire(a, b) in &tree {
                let (a, b) = (a.min(b), a.max(b));
                let x = (to.0.div_euclid(GRID) * GRID).clamp(a.0, b.0);
                let y = (to.1.div_euclid(GRID) * GRID).clamp(a.1, b.1);
                let projection = Point(x, y);
                if projection != a && projection != b {
                    pairs.push((projection, to));
                }
                let middle = Point(
                    if a.0 == b.0 {
                        a.0
                    } else {
                        ((a.0 + b.0) / 2).div_euclid(GRID) * GRID
                    },
                    if a.1 == b.1 {
                        a.1
                    } else {
                        ((a.1 + b.1) / 2).div_euclid(GRID) * GRID
                    },
                );
                if middle != a && middle != b {
                    pairs.push((middle, to));
                }
                // Leave room to branch near a terminal. With only the
                // projection and midpoint, a clear junction just past the
                // pin can be missed when the middle of the trunk is crowded.
                let step = Point((b.0 - a.0).signum() * GRID, (b.1 - a.1).signum() * GRID);
                for distance in 1..=3 {
                    let offset = Point(step.0 * distance, step.1 * distance);
                    for tap in [a + offset, b - offset] {
                        if tap != a && tap != b && Wire(a, b).contains(tap) {
                            pairs.push((tap, to));
                        }
                    }
                }
            }
            pairs.sort_by_key(|&(from, to)| (routing::manhattan(from, to), from, to));
            pairs.dedup();
            pairs.truncate(16);
            let path = router
                .best_path_with_priority(circuit, &pairs, priority)
                .ok_or(net)?;
            router.add_path(circuit, &path);
            contacts.extend(path.iter().copied());
            tree.extend(path.windows(2).map(|leg| Wire(leg[0], leg[1])));
        }
    }
    // Normalize contacts using the same endpoint rules as the editor commit.
    circuit.join_contacts();
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum IntendedNet<'a> {
    Declared(usize),
    Tunnel(&'a str),
    Unconnected(Terminal),
}

/// Compare the entire physical terminal partition to the declared partition.
/// Only explicit nets and named tunnels can join intended terminals. After
/// expansion and indexing, expected time is O(N + P + B + U) and space is
/// O(P) for N components, P pins, B tunnel-label bytes hashed or trimmed,
/// and U union-find path steps.
pub(super) fn verify_nets(circuit: &Circuit, assignments: &Assignments) -> Result<(), String> {
    let expanded = ExpandedCircuit::new(circuit);
    if expanded.truncated {
        return Err("Circuit expansion is incomplete.".into());
    }
    let actual = Connectivity::new(&expanded);
    let mut declared_by_tunnel = HashMap::new();
    let mut aliases = None;
    for (id, node) in circuit.nodes.iter().enumerate() {
        if let Some(name) = node.tunnel_name()
            && let Some(&net) = assignments.get(&(id, 0))
            && let Some(previous) = declared_by_tunnel.insert(name, net)
            && previous != net
        {
            aliases
                .get_or_insert_with(|| {
                    NetGroups::new(assignments.values().max().map_or(0, |last| last + 1))
                })
                .join_into(previous, net);
        }
    }

    let mut declared_by_actual = HashMap::new();
    let mut actual_by_declared = HashMap::new();
    for (id, node) in circuit.nodes.iter().enumerate() {
        let tunnel = node.tunnel_name();
        for (pin, (_, at)) in node.positioned_pins().enumerate() {
            let declared_net = assignments
                .get(&(id, pin))
                .or_else(|| tunnel.and_then(|name| declared_by_tunnel.get(name)));
            let declared = match (declared_net, tunnel) {
                (Some(&net), _) => {
                    IntendedNet::Declared(aliases.as_mut().map_or(net, |groups| groups.root(net)))
                }
                (None, Some(name)) => IntendedNet::Tunnel(name),
                (None, None) => IntendedNet::Unconnected((id, pin)),
            };
            let Some(&net) = actual.points.get(&(ROOT_SCOPE, at)) else {
                if matches!(declared, IntendedNet::Declared(_)) {
                    return Err(format!("Component {id} pin {pin} has no routed net."));
                }
                continue;
            };
            if declared_by_actual
                .insert(net, declared)
                .is_some_and(|other| other != declared)
            {
                return Err(format!(
                    "Component {id} pin {pin} joins a separate intended net."
                ));
            }
            if actual_by_declared
                .insert(declared, net)
                .is_some_and(|other| other != net)
            {
                return Err(format!(
                    "Component {id} pin {pin} is disconnected from its intended net."
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Assignments, verify_nets};
    use logicraft_circuit::circuit::{Circuit, Kind, Node, Point, Wire};

    #[test]
    fn tunnel_aliases_compose_without_masking_a_short_or_disconnect() {
        let mut circuit = Circuit {
            nodes: vec![
                Node::new(Kind::Input, Point(0, 0), "A"),
                Node::new(Kind::Tunnel, Point(160, 0), "X"),
                Node::new(Kind::Tunnel, Point(0, 160), " X "),
                Node::new(Kind::Tunnel, Point(160, 160), "Z"),
                Node::new(Kind::Tunnel, Point(0, 320), "Z"),
                Node::new(Kind::Output, Point(160, 320), "Y"),
                Node::new(Kind::Tunnel, Point(320, 160), "X"),
                Node::new(Kind::Input, Point(320, 320), "B"),
            ],
            wires: vec![
                Wire(Point(0, 0), Point(160, 0)),
                Wire(Point(0, 160), Point(160, 160)),
                Wire(Point(0, 320), Point(160, 320)),
            ],
            ..Circuit::default()
        };
        let assignments = Assignments::from_iter((0..6).map(|id| ((id, 0), id / 2)));
        assert_eq!(verify_nets(&circuit, &assignments), Ok(()));

        circuit.wires.push(Wire(Point(320, 160), Point(320, 320)));
        let error = verify_nets(&circuit, &assignments).unwrap_err();
        assert!(error.contains("joins a separate intended net"), "{error}");

        circuit.wires.pop();
        circuit.wires.pop();
        let error = verify_nets(&circuit, &assignments).unwrap_err();
        assert!(
            error.contains("disconnected from its intended net"),
            "{error}"
        );
    }
}
