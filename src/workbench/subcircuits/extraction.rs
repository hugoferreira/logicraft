//! Preserve the selected region's connectivity while replacing it with an instance.
use super::{definitions::embedded_definitions, unique_name};
use crate::circuit::{
    Circuit, GRID, Kind, Node, Point, Symbol, Wire,
    topology::{Connectivity, ExpandedCircuit, ROOT_SCOPE},
};
use crate::subcircuit::{MAX_PUBLIC_PORTS, Module, ModuleSetting, component};
use crate::workbench::{Region, lint};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone)]
struct Boundary {
    /// The contacts of each fragment of the net left inside the selection.
    inside: Vec<Vec<Point>>,
    /// The contacts of each fragment left outside it.
    outside: Vec<Vec<Point>>,
    port: ExtractionPort,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::workbench) enum PortDirection {
    Input,
    Output,
    Bidirectional,
}

#[derive(Clone)]
pub(in crate::workbench) struct ExtractionPort {
    pub(in crate::workbench) name: String,
    pub(in crate::workbench) bits: u8,
    pub(in crate::workbench) direction: PortDirection,
}

#[derive(Clone)]
pub(in crate::workbench) struct Extraction {
    inner: Circuit,
    outer: Circuit,
    boundary: Vec<Boundary>,
    origin: Point,
}

pub(super) enum InvalidName<'a> {
    EmptyDefinition,
    PathSeparator,
    PinCount,
    EmptyPin,
    DuplicatePin(&'a str),
}

/// Distance between inferred terminals in a column. Their bodies are taller
/// than one grid step, and a gap of a full step keeps them apart.
const TERMINAL_PITCH: i32 = 3 * GRID;
/// Least distance from the selection to the column of inferred terminals.
/// The channel grows by a track for each terminal in the column: the tracks
/// in front of the terminals and of the selection's pins stay free for their
/// stubs.
const TERMINAL_CHANNEL: i32 = 3 * GRID;
/// Width a pin name takes per character inside a block, in circuit units.
const PIN_NAME_ADVANCE: usize = 6;
/// Widest block body extraction asks for, in grid steps.
const BLOCK_WIDTH_LIMIT: u16 = 12;
/// Pairs of fragment contact and target tried before falling back to tunnels.
const ROUTE_ATTEMPTS: usize = 64;
/// Grid steps searched in each direction for a free block position.
const BLOCK_SEARCH: i32 = 16;

fn contacts(circuit: &Circuit) -> BTreeSet<Point> {
    circuit
        .nodes
        .iter()
        .flat_map(|node| node.positioned_pins().map(|(_, at)| at))
        .chain(circuit.wires.iter().flat_map(|wire| [wire.0, wire.1]))
        .collect()
}

// A selection may cut several branches of a net. Keep the contacts of every
// surviving fragment on each side, including connections through tunnels.
fn fragments(circuit: &Circuit, original: &Connectivity) -> BTreeMap<usize, Vec<Vec<Point>>> {
    let current = Connectivity::new(&ExpandedCircuit::new(circuit));
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for point in contacts(circuit) {
        let key = (ROOT_SCOPE, point);
        if let (Some(&old), Some(&new)) = (original.points.get(&key), current.points.get(&key)) {
            groups.entry((old, new)).or_default().push(point);
        }
    }
    let mut nets = BTreeMap::<_, Vec<_>>::new();
    for ((old, _), points) in groups {
        nets.entry(old).or_default().push(points);
    }
    nets
}

/// Wire ends that touch no pin and no other wire end.
fn loose_ends(circuit: &Circuit) -> HashSet<Point> {
    let mut ends = HashMap::<Point, u32>::new();
    for wire in &circuit.wires {
        for end in [wire.0, wire.1] {
            *ends.entry(end).or_default() += 1;
        }
    }
    for node in &circuit.nodes {
        for (_, at) in node.positioned_pins() {
            ends.remove(&at);
        }
    }
    ends.into_iter()
        .filter_map(|(at, count)| (count == 1).then_some(at))
        .collect()
}

/// Remove the wire stubs a cut left behind, back to the nearest pin or
/// junction. Ends that were already loose in `original` stay.
fn prune_stubs(circuit: &mut Circuit, original: &Circuit) {
    let kept = loose_ends(original);
    loop {
        let loose = loose_ends(circuit);
        let before = circuit.wires.len();
        circuit.wires.retain(|wire| {
            ![wire.0, wire.1]
                .iter()
                .any(|end| loose.contains(end) && !kept.contains(end))
        });
        if circuit.wires.len() == before {
            break;
        }
    }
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

fn on_circuit_grid(point: Point) -> bool {
    i64::from(point.0).abs().max(i64::from(point.1).abs()) <= crate::format::MAX_COORDINATE
}

fn snap(value: i32) -> i32 {
    (value as f32 / GRID as f32).round() as i32 * GRID
}

fn manhattan(a: Point, b: Point) -> i32 {
    (a.0 - b.0).abs() + (a.1 - b.1).abs()
}

/// Paths from `from` to `to` with one bend, then with two bends through a
/// track up to twelve grid steps to either side, nearest tracks first.
fn routes(from: Point, to: Point) -> Vec<Vec<Point>> {
    let mut paths = vec![
        vec![from, Point(from.0, to.1), to],
        vec![from, Point(to.0, from.1), to],
    ];
    for step in 1..=12 {
        for offset in [step * GRID, -step * GRID] {
            for x in [from.0 + offset, to.0 + offset] {
                paths.push(vec![from, Point(x, from.1), Point(x, to.1), to]);
            }
            for y in [from.1 + offset, to.1 + offset] {
                paths.push(vec![from, Point(from.0, y), Point(to.0, y), to]);
            }
        }
    }
    for path in &mut paths {
        path.dedup();
    }
    paths
}

/// Whether two axis-aligned segments lie on one line and share more than a
/// point.
fn overlapping(a: Wire, b: Wire) -> bool {
    let shared = |a0: i32, a1: i32, b0: i32, b1: i32| {
        a0.max(a1).min(b0.max(b1)) > a0.min(a1).max(b0.min(b1))
    };
    (a.0.1 == a.1.1 && b.0.1 == b.1.1 && a.0.1 == b.0.1 && shared(a.0.0, a.1.0, b.0.0, b.1.0))
        || (a.0.0 == a.1.0
            && b.0.0 == b.1.0
            && a.0.0 == b.0.0
            && shared(a.0.1, a.1.1, b.0.1, b.1.1))
}

/// Whether new wires along `path` touch nothing but its two ends: no other
/// contact, no wire they would join or run along, and no component body.
fn clear(
    circuit: &Circuit,
    occupied: &BTreeSet<Point>,
    bodies: &[lint::Bounds],
    path: &[Point],
) -> bool {
    let (from, to) = (path[0], path[path.len() - 1]);
    let legs: Vec<_> = path.windows(2).map(|leg| Wire(leg[0], leg[1])).collect();
    // The route does not fold back over itself or over its own ends.
    let folded = legs.iter().enumerate().any(|(index, &leg)| {
        (index > 0 && leg.contains(from))
            || (index + 1 < legs.len() && leg.contains(to))
            || legs[index + 1..]
                .iter()
                .any(|&later| overlapping(leg, later))
    });
    !folded
        && path[1..path.len() - 1]
            .iter()
            .all(|&bend| !circuit.wires.iter().any(|wire| wire.contains(bend)))
        && on_circuit_grid_path(path)
        && !occupied
            .iter()
            .any(|&at| at != from && at != to && legs.iter().any(|leg| leg.contains(at)))
        && !legs.iter().any(|&leg| {
            circuit.wires.iter().any(|&wire| overlapping(leg, wire))
                || bodies
                    .iter()
                    .any(|body| body.blocks(leg.0, leg.1) || body.crowds(leg.0, leg.1))
        })
}

fn on_circuit_grid_path(path: &[Point]) -> bool {
    path.iter().all(|&point| on_circuit_grid(point))
}

/// What a route costs to read: its length, two grid steps for each bend, and
/// four for each wire it crosses.
fn route_cost(circuit: &Circuit, path: &[Point]) -> i32 {
    let legs = path.windows(2).map(|leg| Wire(leg[0], leg[1]));
    let length: i32 = legs.clone().map(|leg| manhattan(leg.0, leg.1)).sum();
    let crossings = legs
        .flat_map(|leg| {
            circuit
                .wires
                .iter()
                .filter(move |&&wire| lint::crossing(leg, wire))
        })
        .count() as i32;
    length + 2 * GRID * (path.len() as i32 - 2) + 4 * GRID * crossings
}

/// Divide the wire that has `at` in its interior, so another can end there.
fn split_at(circuit: &mut Circuit, at: Point) {
    if let Some(index) = circuit
        .wires
        .iter()
        .position(|wire| wire.contains(at) && wire.0 != at && wire.1 != at)
    {
        let Wire(start, end) = circuit.wires[index];
        circuit.wires[index] = Wire(start, at);
        circuit.wires.push(Wire(at, end));
    }
}

/// The grid points strictly between the ends of an axis-aligned wire.
fn interior(wire: Wire) -> Vec<Point> {
    let Point(dx, dy) = wire.1 - wire.0;
    let mut points = Vec::new();
    if (dx == 0) != (dy == 0) && dx % GRID == 0 && dy % GRID == 0 {
        let step = Point(dx.signum() * GRID, dy.signum() * GRID);
        let mut at = wire.0 + step;
        while at != wire.1 {
            points.push(at);
            at = at + step;
        }
    }
    points
}

/// Drop a point that lies on the straight line between its neighbours.
fn straighten(path: &mut Vec<Point>) {
    path.dedup();
    let mut index = 1;
    while index + 1 < path.len() {
        let (a, b, c) = (path[index - 1], path[index], path[index + 1]);
        // Only a point between its neighbours: a route that doubles back
        // keeps its corner and is rejected as folded.
        let between = |a: i32, b: i32, c: i32| a.min(c) < b && b < a.max(c);
        if (a.0 == b.0 && b.0 == c.0 && between(a.1, b.1, c.1))
            || (a.1 == b.1 && b.1 == c.1 && between(a.0, b.0, c.0))
        {
            path.remove(index);
        } else {
            index += 1;
        }
    }
}

/// Join a net fragment, given by its contacts in `candidates`, to the net of
/// a pin. `targets` holds that pin first, then the grid points of the wires
/// already routed to it, and gains those of the new route.
///
/// A route leaves and reaches a pin head-on, through a stub one grid step
/// long. A pin that already has a wire is not joined again: the route starts
/// or ends on the wire instead, which is divided there. The shortest route
/// that touches nothing else is used. Routes without stubs are the second
/// choice, and a pair of tunnels preserves the net when no route exists.
fn attach(circuit: &mut Circuit, candidates: &[Point], targets: &mut Vec<Point>, label: &str) {
    let pin = targets[0];
    if candidates.is_empty() || candidates.iter().any(|point| targets.contains(point)) {
        return;
    }
    let exits = lint::pin_exits(circuit);
    let pins: HashSet<Point> = circuit
        .nodes
        .iter()
        .flat_map(|node| node.positioned_pins().map(|(_, at)| at))
        .collect();
    let wired: HashSet<Point> = circuit
        .wires
        .iter()
        .flat_map(|wire| [wire.0, wire.1])
        .collect();
    let members: HashSet<Point> = candidates.iter().copied().collect();
    let free = |point: &Point| !(pins.contains(point) && wired.contains(point));
    let mut sources: Vec<Point> = candidates.iter().copied().filter(free).collect();
    for &wire in &circuit.wires {
        if members.contains(&wire.0) && members.contains(&wire.1) {
            sources.extend(interior(wire));
        }
    }
    if sources.is_empty() {
        sources = candidates.to_vec();
    }
    let mut goals: Vec<Point> = targets.iter().copied().filter(free).collect();
    if goals.is_empty() {
        goals = targets.clone();
    }
    let mut pairs: Vec<_> = sources
        .iter()
        .flat_map(|&from| goals.iter().map(move |&to| (from, to)))
        .collect();
    pairs.sort_by_key(|&(from, to)| (manhattan(from, to), to != pin, from, to));
    pairs.truncate(ROUTE_ATTEMPTS);
    let occupied = contacts(circuit);
    let bodies: Vec<_> = circuit.nodes.iter().filter_map(lint::body).collect();
    let stub = |point: Point| {
        exits
            .get(&point)
            .map(|exit| point + Point(exit.0 * GRID, exit.1 * GRID))
    };
    // The point in front of every pin is kept free for that pin's own stub.
    let fronts: BTreeSet<Point> = exits.keys().filter_map(|&at| stub(at)).collect();
    for head_on in [true, false] {
        // The cheapest clear route over every pair, not the first one found:
        // the nearest pair may only be joined by a detour.
        let mut best: Option<(i32, Vec<Point>)> = None;
        for &(from, to) in &pairs {
            let (start, end) = if head_on {
                (stub(from), stub(to))
            } else {
                (None, None)
            };
            let mut occupied = occupied.clone();
            occupied.extend(
                fronts
                    .iter()
                    .filter(|&&front| Some(front) != stub(from) && Some(front) != stub(to)),
            );
            for middle in routes(start.unwrap_or(from), end.unwrap_or(to)) {
                let mut path = vec![from];
                path.extend(middle);
                path.push(to);
                straighten(&mut path);
                if path.len() < 2 {
                    continue;
                }
                let cost = route_cost(circuit, &path);
                if best.as_ref().is_none_or(|(least, _)| cost < *least)
                    && clear(circuit, &occupied, &bodies, &path)
                {
                    best = Some((cost, path));
                }
            }
        }
        if let Some((_, path)) = best {
            let (from, to) = (path[0], path[path.len() - 1]);
            // Wires join only at their ends.
            split_at(circuit, from);
            split_at(circuit, to);
            for leg in path.windows(2) {
                let wire = Wire(leg[0], leg[1]);
                circuit.wires.push(wire);
                // Later fragments may join anywhere along this route.
                targets.push(leg[0]);
                targets.extend(interior(wire));
            }
            return;
        }
    }
    let mut nearest = candidates.to_vec();
    nearest.sort_by_key(|&point| (manhattan(point, pin), point));
    for at in [nearest[0], pin] {
        if circuit
            .nodes
            .iter()
            .any(|node| node.kind == Kind::Tunnel && node.pos == at && node.label == label)
        {
            continue;
        }
        // Turn the label toward the side with the fewest bodies and wires.
        let mut tunnel = Node::new(Kind::Tunnel, at, label);
        let crowding = |tunnel: &Node| {
            let label = lint::body(tunnel).unwrap();
            bodies.iter().filter(|body| body.intersects(label)).count()
                + circuit
                    .wires
                    .iter()
                    .filter(|wire| label.blocks(wire.0, wire.1))
                    .count()
        };
        tunnel.rotation = [0, 2, 1, 3]
            .into_iter()
            .min_by_key(|&rotation| {
                tunnel.rotation = rotation;
                crowding(&tunnel)
            })
            .unwrap();
        circuit.nodes.push(tunnel);
    }
}

/// Computes the extent of the selection, including contacts and component bodies.
fn selection_bounds(circuit: &Circuit, origin: Point) -> lint::Bounds {
    let mut extents = contacts(circuit)
        .into_iter()
        .map(|at| lint::Bounds { min: at, max: at })
        .chain(circuit.nodes.iter().filter_map(lint::body));
    let first = extents.next().unwrap_or(lint::Bounds {
        min: origin,
        max: origin,
    });
    extents.fold(first, |bounds, next| lint::Bounds {
        min: Point(bounds.min.0.min(next.min.0), bounds.min.1.min(next.min.1)),
        max: Point(bounds.max.0.max(next.max.0), bounds.max.1.max(next.max.1)),
    })
}

/// Places inputs to the left and outputs to the right in O(P log P + C)
/// expected time and O(P) auxiliary space, after indexing the pin exits.
/// P is the number of boundary pins and C is their total fragment contacts.
fn terminal_positions(
    circuit: &Circuit,
    boundary: &[Boundary],
    bounds: lint::Bounds,
) -> Result<Vec<Point>, String> {
    let exits = lint::pin_exits(circuit);
    let mut columns = [Vec::new(), Vec::new()];
    for (index, port) in boundary.iter().enumerate() {
        let output = port.port.direction == PortDirection::Output;
        let facing = Point(if output { 1 } else { -1 }, 0);
        let mut joined = port.inside.iter().flatten();
        let level = joined
            .clone()
            .find(|at| exits.get(at) == Some(&facing))
            .or_else(|| joined.next())
            .map_or((bounds.min.1 + bounds.max.1) / 2, |at| at.1);
        columns[usize::from(output)].push((level, index));
    }
    let mut positions = vec![Point(0, 0); boundary.len()];
    let [inputs, outputs] = columns;
    for (output, mut column) in [(false, inputs), (true, outputs)] {
        let channel = TERMINAL_CHANNEL + GRID * column.len() as i32;
        let x = if output {
            snap(bounds.max.0) + channel
        } else {
            snap(bounds.min.0) - channel
        };
        column.sort_unstable();
        let mut next = i32::MIN;
        for (level, index) in column {
            let y = snap(level).max(next);
            let at = Point(x, y);
            if !on_circuit_grid(at) {
                return Err(
                    "There is no room for the inferred pins in the schematic coordinate range."
                        .into(),
                );
            }
            positions[index] = at;
            next = y + TERMINAL_PITCH;
        }
    }
    Ok(positions)
}

fn symbol_width<'a>(ports: impl Iterator<Item = &'a ExtractionPort>, names: &[String]) -> u16 {
    let mut longest = [0; 2];
    for (port, name) in ports.zip(names) {
        let side = usize::from(port.direction == PortDirection::Output);
        longest[side] = longest[side].max(name.trim().chars().count());
    }
    let width =
        ((longest[0] + longest[1]) * PIN_NAME_ADVANCE + 2 * GRID as usize).div_ceil(GRID as usize);
    width.clamp(
        usize::from(Symbol::DEFAULT_WIDTH),
        usize::from(BLOCK_WIDTH_LIMIT),
    ) as u16
}

fn place_instance(
    circuit: &Circuit,
    module: &Arc<Module>,
    bounds: lint::Bounds,
) -> Result<Node, String> {
    let occupied = contacts(circuit);
    let bodies: Vec<_> = circuit.nodes.iter().filter_map(lint::body).collect();
    let mut block = component(module.clone(), Point(0, 0));
    // Centre the block on the selection, then take the nearest position
    // where it covers no body and no wire and its pins touch nothing.
    let size = lint::body(&block).map_or(Point(0, 0), |body| body.max - body.min);
    let centre = Point(
        snap((bounds.min.0 + bounds.max.0 - size.0) / 2),
        snap((bounds.min.1 + bounds.max.1 - size.1) / 2),
    );
    let mut offsets: Vec<_> = (-BLOCK_SEARCH..=BLOCK_SEARCH)
        .flat_map(|dx| (-BLOCK_SEARCH..=BLOCK_SEARCH).map(move |dy| Point(dx * GRID, dy * GRID)))
        .collect();
    offsets.sort_by_key(|offset| (offset.0.abs() + offset.1.abs(), offset.1, offset.0));
    let position = offsets
        .into_iter()
        .map(|offset| centre + offset)
        .find(|&position| {
            block.pos = position;
            let Some(body) = lint::body(&block) else {
                return false;
            };
            // A pin and the point in front of it, where its stub ends.
            let centre = (body.min.0 + body.max.0) / 2;
            let free = |at: Point| {
                on_circuit_grid(at)
                    && !occupied.contains(&at)
                    && !circuit.wires.iter().any(|wire| wire.contains(at))
            };
            on_circuit_grid(position)
                && block.positioned_pins().all(|(_, at)| {
                    let front = Point(if at.0 < centre { -GRID } else { GRID }, 0);
                    free(at) && free(at + front)
                })
                && !bodies
                    .iter()
                    .any(|other| other.intersects(body.grow(GRID / 2)))
                && !circuit
                    .wires
                    .iter()
                    .any(|wire| body.grow(GRID / 2).blocks(wire.0, wire.1))
        })
        .ok_or("There is no room near the selection for the block.")?;
    block.pos = position;
    Ok(block)
}

impl Extraction {
    pub(in crate::workbench) fn prepare(
        circuit: &Circuit,
        region: &Region,
    ) -> Result<Self, String> {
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
        let mut inner = region.fragment(circuit);
        let mut outer = circuit.clone();
        region.remove(&mut outer);
        // Fragments are found before the stubs of the cut are removed, so a
        // net that only a wire carried across the boundary is still seen.
        let mut inner_groups = fragments(&inner, &original);
        let mut outer_groups = fragments(&outer, &original);
        prune_stubs(&mut inner, circuit);
        prune_stubs(&mut outer, circuit);
        for (groups, side) in [(&mut inner_groups, &inner), (&mut outer_groups, &outer)] {
            let remaining = contacts(side);
            for fragments in groups.values_mut() {
                for points in fragments.iter_mut() {
                    points.retain(|point| remaining.contains(point));
                }
                fragments.retain(|points| !points.is_empty());
            }
        }
        let inner_driven = driven_nets(&inner, &original);
        let outer_driven = driven_nets(&outer, &original);
        let known_names = net_names(circuit, &original);
        let mut used = BTreeSet::new();
        let mut boundary = Vec::new();
        for (net, inside) in inner_groups {
            let Some(outside) = outer_groups.get(&net) else {
                continue;
            };
            // A side with no contact left needs a pin only to keep two
            // fragments of the other side joined.
            if (inside.is_empty() && outside.len() < 2) || (outside.is_empty() && inside.len() < 2)
            {
                continue;
            }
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
                port: ExtractionPort {
                    direction: match (internal, external) {
                        (true, true) => PortDirection::Bidirectional,
                        (true, false) => PortDirection::Output,
                        (false, _) => PortDirection::Input,
                    },
                    bits: (u64::BITS - original.width_masks[net].leading_zeros()).max(1) as u8,
                    name: unique_name(&mut used, known_names.get(&net).unwrap_or(&fallback)),
                },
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

    pub(in crate::workbench) fn ports(&self) -> impl ExactSizeIterator<Item = &ExtractionPort> {
        self.boundary.iter().map(|boundary| &boundary.port)
    }

    pub(in crate::workbench) fn names(&self) -> Vec<String> {
        self.ports().map(|port| port.name.clone()).collect()
    }

    pub(super) fn validate_names<'a>(
        &self,
        name: &str,
        pins: &'a [String],
    ) -> Result<(), InvalidName<'a>> {
        let name = name.trim();
        if name.is_empty() {
            return Err(InvalidName::EmptyDefinition);
        }
        if name.contains(['/', '\\']) {
            return Err(InvalidName::PathSeparator);
        }
        if self.boundary.len() != pins.len() {
            return Err(InvalidName::PinCount);
        }
        let mut seen = BTreeSet::new();
        for pin in pins {
            let pin = pin.trim();
            if pin.is_empty() {
                return Err(InvalidName::EmptyPin);
            }
            if !seen.insert(pin) {
                return Err(InvalidName::DuplicatePin(pin));
            }
        }
        Ok(())
    }

    fn place_terminals(
        &mut self,
        bounds: lint::Bounds,
        names: &[String],
    ) -> Result<Vec<String>, String> {
        let positions = terminal_positions(&self.inner, &self.boundary, bounds)?;
        let mut tunnels: BTreeSet<_> = self
            .inner
            .nodes
            .iter()
            .chain(&self.outer.nodes)
            .filter(|node| node.kind == Kind::Tunnel)
            .map(|node| node.label.clone())
            .collect();

        let mut labels = Vec::with_capacity(positions.len());
        // Place all terminals first so routing one net cannot use the site
        // of a terminal that is still to be added.
        for (i, ((boundary, name), &at)) in
            self.boundary.iter().zip(names).zip(&positions).enumerate()
        {
            let direction = boundary.port.direction;
            let mut terminal = Node::new(
                if direction == PortDirection::Output {
                    Kind::Output
                } else {
                    Kind::Input
                },
                at,
                name.trim(),
            );
            terminal.module_setting = Some(Arc::new(ModuleSetting::Port(i as u64 + 1)));
            terminal.bits = boundary.port.bits;
            if direction == PortDirection::Bidirectional {
                terminal.bidirectional = Some(true);
                terminal.three_state = true;
                terminal.high_z = true;
            }
            labels.push(unique_name(&mut tunnels, name.trim()));
            self.inner.nodes.push(terminal);
        }
        for ((boundary, at), label) in self.boundary.iter().zip(positions).zip(&labels) {
            let mut targets = vec![at];
            for points in &boundary.inside {
                attach(&mut self.inner, points, &mut targets, label);
            }
        }
        Ok(labels)
    }

    pub(in crate::workbench) fn finish(
        mut self,
        name: &str,
        names: &[String],
    ) -> Result<(Circuit, usize), String> {
        match self.validate_names(name, names) {
            Err(InvalidName::EmptyDefinition | InvalidName::PathSeparator) => {
                return Err("Give the subcircuit a name without path separators.".into());
            }
            Err(InvalidName::PinCount) => {
                return Err("Supply one name per public pin.".into());
            }
            Err(InvalidName::EmptyPin | InvalidName::DuplicatePin(_)) => {
                return Err("Subcircuit inputs, outputs, and clocks need distinct labels.".into());
            }
            Ok(()) => {}
        }
        let mut used_names = embedded_definitions(&self.outer)
            .into_iter()
            .chain(embedded_definitions(&self.inner))
            .map(|module| module.path.to_string_lossy().into_owned())
            .collect();
        let name = unique_name(&mut used_names, name.trim());
        let bounds = selection_bounds(&self.inner, self.origin);
        let labels = self.place_terminals(bounds, names)?;
        self.inner.symbol.explicit_ports = true;
        self.inner.symbol.width = symbol_width(self.ports(), names);
        let mut module = Module::from_circuit(PathBuf::from(&name), self.inner)?;
        module.embedded = true;
        let module = Arc::new(module);
        let block = place_instance(&self.outer, &module, bounds)?;
        // The block is in place before its pins are wired, so a route to one
        // pin cannot run over another.
        let pins: Vec<_> = block.positioned_pins().map(|(_, at)| at).collect();
        let index = self.outer.nodes.len();
        self.outer.nodes.push(block);
        for (port, at) in module.ports.iter().zip(pins) {
            let boundary = port.id.unwrap() as usize - 1;
            let mut targets = vec![at];
            for points in &self.boundary[boundary].outside {
                attach(&mut self.outer, points, &mut targets, &labels[boundary]);
            }
        }
        self.outer.subcircuits.push(module);
        if ExpandedCircuit::new(&self.outer).truncated {
            return Err("The extracted circuit would exceed the connectivity limit.".into());
        }
        Ok((self.outer, index))
    }
}

#[cfg(test)]
#[test]
fn very_long_pin_names_clamp_to_the_widest_block_before_narrowing() {
    let port = ExtractionPort {
        name: String::new(),
        bits: 1,
        direction: PortDirection::Input,
    };
    let label = "A".repeat(usize::from(u16::MAX) * GRID as usize / PIN_NAME_ADVANCE);
    assert_eq!(
        symbol_width(std::iter::once(&port), &[label]),
        BLOCK_WIDTH_LIMIT
    );
}
