//! Diagram commands and the topology check shared by interactive and MCP edits.
use super::{Circuit, GRID, Kind, Point, Workbench, lint, routing};
use crate::circuit::Wire;
use crate::circuit::topology::{Connectivity, ExpandedCircuit};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Axis {
    Horizontal,
    Vertical,
}

impl Axis {
    fn along(self, Point(x, y): Point) -> i32 {
        match self {
            Self::Horizontal => x,
            Self::Vertical => y,
        }
    }

    fn at(self, Point(x, y): Point, along: i32) -> Point {
        match self {
            Self::Horizontal => Point(along, y),
            Self::Vertical => Point(x, along),
        }
    }

    fn perpendicular(self) -> Self {
        match self {
            Self::Horizontal => Self::Vertical,
            Self::Vertical => Self::Horizontal,
        }
    }
}

pub(super) enum Arrangement {
    Align { axis: Axis, anchor: usize },
    Distribute(Axis, bool),
    Move(Point),
}

struct Group<'a> {
    nodes: &'a [usize],
    anchor: Point,
    bounds: lint::Bounds,
    delta: Point,
}

impl Arrangement {
    /// For N selected components in G groups, takes O(N + G log G)
    /// time and O(N + G) space, including the sort for distribution.
    fn placements(
        self,
        circuit: &Circuit,
        groups: &[Vec<usize>],
    ) -> Result<Vec<(usize, Point)>, String> {
        let minimum = match self {
            Self::Align { .. } => 2,
            Self::Distribute(..) => 3,
            Self::Move(_) => 1,
        };
        if groups.len() < minimum || groups.iter().any(Vec::is_empty) {
            return Err(format!(
                "This operation needs at least {minimum} nonempty selections."
            ));
        }
        let mut seen = HashSet::new();
        let mut groups = groups
            .iter()
            .map(|ids| {
                let mut bounds = None::<lint::Bounds>;
                for &id in ids {
                    if !seen.insert(id) {
                        return Err(format!("Component {id} belongs to more than one group."));
                    }
                    let node = circuit
                        .nodes
                        .get(id)
                        .ok_or_else(|| format!("No component {id}."))?;
                    let body = lint::body(node).unwrap_or(lint::Bounds {
                        min: node.pos,
                        max: node.pos,
                    });
                    bounds = Some(bounds.map_or(body, |old| lint::Bounds {
                        min: Point(old.min.0.min(body.min.0), old.min.1.min(body.min.1)),
                        max: Point(old.max.0.max(body.max.0), old.max.1.max(body.max.1)),
                    }));
                }
                Ok(Group {
                    nodes: ids,
                    anchor: circuit.nodes[ids[0]].pos,
                    bounds: bounds.unwrap(),
                    delta: Point(0, 0),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;

        match self {
            Self::Align { axis, anchor } => {
                if !seen.contains(&anchor) {
                    return Err("The alignment anchor must be in the selection.".into());
                }
                let perpendicular = axis.perpendicular();
                let level = perpendicular.along(circuit.nodes[anchor].pos);
                for group in &mut groups {
                    if !group.nodes.contains(&anchor) {
                        group.delta = perpendicular
                            .at(Point(0, 0), level - perpendicular.along(group.anchor));
                    }
                }
            }
            Self::Distribute(axis, gaps) => {
                let start =
                    |group: &Group| axis.along(if gaps { group.bounds.min } else { group.anchor });
                let width = |group: &Group| {
                    if gaps {
                        i64::from(axis.along(group.bounds.max) - axis.along(group.bounds.min))
                    } else {
                        0
                    }
                };
                groups.sort_by_key(|group| (start(group), group.nodes[0]));
                let first = i64::from(start(&groups[0]));
                let count = groups.len();
                let free = i64::from(start(&groups[count - 1])) + width(&groups[count - 1])
                    - first
                    - groups.iter().map(width).sum::<i64>();
                let intervals = (count - 1) as i64;
                let grid = i64::from(GRID);
                if free < if gaps { 0 } else { intervals * grid } {
                    return Err("The outside groups leave too little room to distribute.".into());
                }
                let mut occupied = width(&groups[0]);
                for (i, group) in groups.iter_mut().enumerate().skip(1).take(count - 2) {
                    let delta =
                        (first + occupied - i64::from(start(group))) * intervals + free * i as i64;
                    let quantum = intervals * grid;
                    let steps = (delta + quantum / 2).div_euclid(quantum);
                    group.delta = axis.at(Point(0, 0), (steps * grid) as i32);
                    occupied += width(group);
                }
            }
            Self::Move(delta) => {
                for group in &mut groups {
                    group.delta = delta;
                }
            }
        }

        let mut positions = Vec::new();
        for group in groups {
            if group.delta == Point(0, 0) {
                continue;
            }
            for &id in group.nodes {
                let at = circuit.nodes[id].pos + group.delta;
                if !routing::on_circuit_grid(at) {
                    return Err(format!(
                        "Component {id} would move outside the circuit limits."
                    ));
                }
                positions.push((id, at));
            }
        }
        Ok(positions)
    }
}

pub(super) struct ArrangementDraft {
    pub(super) circuit: Circuit,
    pub(super) changed: usize,
}

pub(super) struct ArrangeError {
    pub(super) message: String,
    pub(super) blocked: Option<(Point, Point, Vec<ArrangePin>)>,
}

pub(super) struct ArrangePin {
    pub(super) component: usize,
    pub(super) label: String,
    pub(super) pin: String,
    pub(super) at: Point,
    pub(super) moving: bool,
    pub(super) tunnel: bool,
}

impl From<String> for ArrangeError {
    fn from(message: String) -> Self {
        Self {
            message,
            blocked: None,
        }
    }
}

impl From<&str> for ArrangeError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

/// Find physically attached tunnel components without following tunnel aliases.
/// Expected O(P + W + R) time and space for P pins, W wires and R total
/// contact and wire visits across all requested groups.
pub(super) fn attach_tunnels(circuit: &Circuit, groups: &mut [Vec<usize>]) {
    let mut adjacent = HashMap::<Point, Vec<Point>>::new();
    for &Wire(a, b) in &circuit.wires {
        adjacent.entry(a).or_default().push(b);
        adjacent.entry(b).or_default().push(a);
    }
    let mut pins = HashMap::<Point, Vec<(usize, Kind)>>::new();
    for (id, node) in circuit.nodes.iter().enumerate() {
        for (_, at) in node.positioned_pins() {
            pins.entry(at).or_default().push((id, node.kind));
        }
    }
    for group in groups {
        let members = group.iter().copied().collect::<HashSet<_>>();
        let mut seen = HashSet::new();
        let mut added = BTreeSet::new();
        let mut open = group
            .iter()
            .flat_map(|&id| circuit.nodes[id].positioned_pins().map(|(_, at)| at))
            .collect::<Vec<_>>();
        while let Some(point) = open.pop() {
            if !seen.insert(point) {
                continue;
            }
            if let Some(ends) = pins.get(&point) {
                added.extend(
                    ends.iter()
                        .filter(|(id, kind)| *kind == Kind::Tunnel && !members.contains(id))
                        .map(|&(id, _)| id),
                );
                if ends.iter().any(|(id, _)| !members.contains(id)) {
                    continue;
                }
            }
            if let Some(neighbours) = adjacent.get(&point) {
                open.extend(neighbours);
            }
        }
        group.extend(added);
    }
}

impl Workbench {
    pub(super) fn plan_arrangement(
        &self,
        groups: &[Vec<usize>],
        arrangement: Arrangement,
    ) -> Result<ArrangementDraft, ArrangeError> {
        if self.circuit.analog.is_some() {
            return Err("Arrange is available for digital circuits.".into());
        }
        let placements = arrangement.placements(&self.circuit, groups)?;
        let circuit = if placements.is_empty() {
            self.circuit.clone()
        } else {
            reposition(&self.circuit, &placements)?
        };
        Ok(ArrangementDraft {
            circuit,
            changed: placements.len(),
        })
    }

    pub(super) fn apply_arrangement(&mut self, draft: ArrangementDraft) {
        if draft.changed != 0 {
            self.edit(|circuit| *circuit = draft.circuit);
            // The edit may rebuild the wire vector. Retain component selection.
            let mut selection = self.selection();
            selection.wires.clear();
            self.select_region(selection);
        }
    }
}

/// Use old contacts as bookmarks while removing the wire runs that follow
/// moving pins. Degree-two wire bends do not constrain the replacement path.
/// Junctions, other pins, and the ends of dangling wires keep their identity.
/// For P pins and W wires, preparing the edit takes expected O((P + W) log(P + W + 1))
/// time and O(P + W) space, before routing, contact joining and validation.
fn reposition(before: &Circuit, placements: &[(usize, Point)]) -> Result<Circuit, ArrangeError> {
    let mut candidate = before.clone();
    for &(index, at) in placements {
        candidate.nodes[index].pos = at;
    }

    let mut pins = BTreeMap::<Point, BTreeSet<Point>>::new();
    for (old, new) in before.nodes.iter().zip(&candidate.nodes) {
        for ((_, from), (_, to)) in old.positioned_pins().zip(new.positioned_pins()) {
            pins.entry(from).or_default().insert(to);
        }
    }
    let target = |at| {
        pins.get(&at).map_or(at, |destinations| {
            if destinations.contains(&at) {
                at
            } else {
                *destinations.first().unwrap()
            }
        })
    };

    let mut incident = HashMap::<Point, Vec<usize>>::new();
    for (index, &Wire(a, b)) in before.wires.iter().enumerate() {
        incident.entry(a).or_default().push(index);
        incident.entry(b).or_default().push(index);
    }
    let mut removed = HashSet::new();
    let mut translated = HashMap::new();
    let mut run = Vec::new();
    let mut links = BTreeSet::new();
    let mut preserved: Vec<_> = pins
        .iter()
        .flat_map(|(&from, targets)| targets.iter().map(move |&to| (from, to)))
        .collect();
    let mut join = |a: Point, b: Point| {
        if a != b {
            links.insert((a.min(b), a.max(b)));
        }
    };
    for (&start, destinations) in &pins {
        let new_start = target(start);
        for &new_pin in destinations {
            join(new_start, new_pin);
        }
        if start == new_start {
            continue;
        }
        for &index in incident.get(&start).into_iter().flatten() {
            run.clear();
            let mut from = start;
            let mut edge = index;
            while removed.insert(edge) {
                run.push(edge);
                let Wire(a, b) = before.wires[edge];
                let to = if a == from { b } else { a };
                if to == start {
                    // This loop touches the rest of the circuit only at the pin.
                    // Keep its shape by moving all its segments with that contact.
                    let delta = new_start - start;
                    for &index in &run {
                        let Wire(a, b) = before.wires[index];
                        let (a, b) = (a + delta, b + delta);
                        if !routing::on_circuit_grid(a) || !routing::on_circuit_grid(b) {
                            return Err("A wire loop would move outside the circuit limits.".into());
                        }
                        translated.insert(index, Wire(a, b));
                    }
                    break;
                }
                let neighbours = &incident[&to];
                if pins.contains_key(&to) || neighbours.len() != 2 {
                    let new_end = target(to);
                    join(new_start, new_end);
                    preserved.push((to, new_end));
                    break;
                }
                from = to;
                edge = if neighbours[0] == edge {
                    neighbours[1]
                } else {
                    neighbours[0]
                };
            }
        }
    }

    candidate.wires = before
        .wires
        .iter()
        .enumerate()
        .filter_map(|(index, &wire)| {
            let updated = translated
                .get(&index)
                .copied()
                .or_else(|| (!removed.contains(&index)).then_some(wire))?;
            preserved.extend([(wire.0, updated.0), (wire.1, updated.1)]);
            Some(updated)
        })
        .collect();
    let mut router = routing::Router::new(&candidate);
    for (from, to) in links {
        let path = router.best_path(&candidate, &[(from, to)]).ok_or_else(|| {
            let moved: HashSet<_> = placements.iter().map(|&(id, _)| id).collect();
            let pins: Vec<_> = candidate
                .nodes
                .iter()
                .enumerate()
                .flat_map(|(id, node)| {
                    node.positioned_pins()
                        .filter(|&(_, at)| at == from || at == to)
                        .map({
                            let moved = &moved;
                            move |(pin, at)| ArrangePin {
                                component: id,
                                label: node.display_label().to_owned(),
                                pin: node.pin_name(&pin),
                                at,
                                moving: moved.contains(&id),
                                tunnel: node.kind == Kind::Tunnel,
                            }
                        })
                })
                .collect();
            let names = pins
                .iter()
                .map(|pin| format!("{}.{}", pin.label, pin.pin))
                .collect::<Vec<_>>();
            let endpoints = if names.is_empty() {
                format!("[{}, {}] and [{}, {}]", from.0, from.1, to.0, to.1)
            } else {
                names.join(" and ")
            };
            let suggestion = if pins.iter().any(|pin| pin.tunnel && !pin.moving) {
                " Include the fixed attached tunnel or leave more space."
            } else {
                " Leave more space around the endpoints."
            };
            ArrangeError {
                message: format!("No clear route between {endpoints}.{suggestion}"),
                blocked: Some((from, to, pins)),
            }
        })?;
        router.add_path(&mut candidate, &path);
    }
    candidate.join_new_contacts(before);

    let old = Connectivity::new(&ExpandedCircuit::new(before));
    let new = Connectivity::new(&ExpandedCircuit::new(&candidate));
    if let Some((Point(x, y), change)) = routing::connection_changes(&old, &new, preserved).next() {
        let issue = match change {
            routing::ConnectionChange::Lost => "lose an existing endpoint",
            routing::ConnectionChange::Merged => "join previously separate nets",
            routing::ConnectionChange::Split => "disconnect an existing branch",
        };
        return Err(format!("The arrangement would {issue} at [{x}, {y}].").into());
    }

    if let Some(finding) = introduced_error(before, &candidate, &translated) {
        return Err(format!(
            "The arrangement would introduce {}: {}.",
            finding.rule.id(),
            finding.message
        )
        .into());
    }
    Ok(candidate)
}

type WireEnds = (Point, Point);
type PinAddress = (usize, usize);

#[derive(PartialEq, Eq, Hash)]
enum LayoutError {
    Overlap(usize, usize),
    WireThroughBody(usize, WireEnds),
    DanglingEnd(Point),
    PinOnWire(PinAddress, WireEnds),
}

fn error_pins(circuit: &Circuit, findings: &[lint::Finding]) -> HashMap<Point, Vec<PinAddress>> {
    let mut pins: HashMap<Point, Vec<PinAddress>> = findings
        .iter()
        .filter(|finding| finding.rule == lint::Rule::PinOnWire)
        .map(|finding| (finding.at, Vec::new()))
        .collect();
    if !pins.is_empty() {
        for (id, node) in circuit.nodes.iter().enumerate() {
            for (pin, (_, at)) in node.positioned_pins().enumerate() {
                if let Some(contacts) = pins.get_mut(&at) {
                    contacts.push((id, pin));
                }
            }
        }
    }
    pins
}

fn error_subjects(
    finding: &lint::Finding,
    wire: Option<Wire>,
    pins: &HashMap<Point, Vec<PinAddress>>,
) -> impl Iterator<Item = LayoutError> {
    let ends = move || {
        let Wire(a, b) = wire.unwrap();
        (a.min(b), a.max(b))
    };
    let subject = match finding.rule {
        lint::Rule::BodyOverlap => Some(LayoutError::Overlap(
            finding.components[0],
            finding.components[1],
        )),
        lint::Rule::WireThroughBody => {
            Some(LayoutError::WireThroughBody(finding.components[0], ends()))
        }
        // The dangling end of a rerouted run stays at its original contact.
        lint::Rule::DanglingWire => Some(LayoutError::DanglingEnd(finding.at)),
        _ => None,
    };
    let contacts = if finding.rule == lint::Rule::PinOnWire {
        pins[&finding.at].as_slice()
    } else {
        &[]
    };
    subject.into_iter().chain(
        contacts
            .iter()
            .map(move |&pin| LayoutError::PinOnWire(pin, ends())),
    )
}

/// Position and wire indices can change. Component and pin indices survive,
/// and retained wire segments can be matched at their resulting coordinates.
/// Beyond linting, expected O(N + P + F + K) time and O(F + K) space for N
/// components, P pins, F findings and K reported pin/wire contacts.
fn introduced_error(
    before: &Circuit,
    after: &Circuit,
    translated: &HashMap<usize, Wire>,
) -> Option<lint::Finding> {
    let after_findings = lint::lint(after);
    if !after_findings.iter().any(|finding| finding.rule.is_error()) {
        return None;
    }
    let before_findings = lint::lint(before);
    let before_pins = error_pins(before, &before_findings);
    let after_pins = error_pins(after, &after_findings);
    let existing: HashSet<_> = before_findings
        .iter()
        .filter(|finding| finding.rule.is_error())
        .flat_map(|finding| {
            let wire = finding.wire.map(|index| {
                translated
                    .get(&index)
                    .copied()
                    .unwrap_or(before.wires[index])
            });
            error_subjects(finding, wire, &before_pins)
        })
        .collect();
    after_findings
        .into_iter()
        .filter(|finding| finding.rule.is_error())
        .find(|finding| {
            let wire = finding.wire.map(|index| after.wires[index]);
            error_subjects(finding, wire, &after_pins).any(|subject| !existing.contains(&subject))
        })
}
