//! Diagram commands and the topology check shared by interactive and MCP edits.
use super::{Circuit, GRID, Point, Workbench, lint, routing};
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
    Distribute(Axis),
    Move(Point),
}

impl Arrangement {
    /// Calculate new component anchors in O(S log S) time and O(S) space
    /// for S selected components, including the sort for distribution.
    fn placements(
        self,
        circuit: &Circuit,
        components: &[usize],
    ) -> Result<Vec<(usize, Point)>, String> {
        let mut positions: Vec<_> = components
            .iter()
            .map(|&i| (i, circuit.nodes[i].pos))
            .collect();
        match self {
            Self::Align { axis, anchor } => {
                let perpendicular = axis.perpendicular();
                let level = perpendicular.along(circuit.nodes[anchor].pos);
                for (_, at) in &mut positions {
                    *at = perpendicular.at(*at, level);
                }
            }
            Self::Distribute(axis) => {
                positions.sort_by_key(|&(i, at)| (axis.along(at), i));
                let first = axis.along(positions[0].1);
                let count = positions.len();
                let last = axis.along(positions[count - 1].1);
                let intervals = (count - 1) as i64;
                let span = i64::from(last) - i64::from(first);
                if span < intervals * i64::from(GRID) {
                    return Err(
                        "The outside components are too close to distribute on the grid.".into(),
                    );
                }
                let denominator = intervals * i64::from(GRID);
                for (i, (_, at)) in positions.iter_mut().enumerate().skip(1).take(count - 2) {
                    let steps = (span * i as i64 + denominator / 2) / denominator;
                    *at = axis.at(*at, first + GRID * steps as i32);
                }
            }
            Self::Move(delta) => {
                for (_, at) in &mut positions {
                    *at = *at + delta;
                }
            }
        }
        for &(index, at) in &positions {
            if !routing::on_circuit_grid(at) {
                return Err(format!(
                    "Component {index} would move outside the circuit limits."
                ));
            }
        }
        positions.retain(|&(i, at)| circuit.nodes[i].pos != at);
        Ok(positions)
    }
}

impl Workbench {
    pub(super) fn arrange_components(
        &mut self,
        components: &[usize],
        arrangement: Arrangement,
    ) -> Result<usize, String> {
        if self.circuit.analog.is_some() {
            return Err("Arrange is available for digital circuits.".into());
        }
        let placements = arrangement.placements(&self.circuit, components)?;
        if placements.is_empty() {
            return Ok(0);
        }
        let candidate = reposition(&self.circuit, &placements)?;
        self.edit(|circuit| *circuit = candidate);
        Ok(placements.len())
    }
}

/// Use old contacts as bookmarks while removing the wire runs that follow
/// moving pins. Degree-two wire bends do not constrain the replacement path.
/// Junctions, other pins, and the ends of dangling wires keep their identity.
fn reposition(before: &Circuit, placements: &[(usize, Point)]) -> Result<Circuit, String> {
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
            let mut from = start;
            let mut edge = index;
            while removed.insert(edge) {
                let Wire(a, b) = before.wires[edge];
                let to = if a == from { b } else { a };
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
        .filter_map(|(index, &wire)| (!removed.contains(&index)).then_some(wire))
        .collect();
    preserved.extend(
        candidate
            .wires
            .iter()
            .flat_map(|&Wire(a, b)| [(a, a), (b, b)]),
    );
    for (from, to) in links {
        let path = routing::best_path(&candidate, &[(from, to)]).ok_or_else(|| {
            format!("No clear route between [{}, {}] and [{}, {}]. Try moving fewer components or leaving more space.", from.0, from.1, to.0, to.1)
        })?;
        routing::add_path(&mut candidate, &path);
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
        return Err(format!("The arrangement would {issue} at [{x}, {y}]."));
    }

    let existing_errors: HashSet<_> = lint::lint(before)
        .into_iter()
        .filter(|f| f.rule.is_error())
        .map(|f| (f.rule.id(), f.at))
        .collect();
    if let Some(finding) = lint::lint(&candidate)
        .into_iter()
        .find(|f| f.rule.is_error() && !existing_errors.contains(&(f.rule.id(), f.at)))
    {
        return Err(format!(
            "The arrangement would introduce {}: {}.",
            finding.rule.id(),
            finding.message
        ));
    }
    Ok(candidate)
}
