//! Orthogonal routing with pin approaches shared by schematic edits.
use super::{Circuit, GRID, Point, lint};
use crate::circuit::Wire;
use std::collections::BTreeSet;

pub(super) fn contacts(circuit: &Circuit) -> BTreeSet<Point> {
    circuit
        .nodes
        .iter()
        .flat_map(|node| node.positioned_pins().map(|(_, at)| at))
        .chain(circuit.wires.iter().flat_map(|wire| [wire.0, wire.1]))
        .collect()
}

pub(super) fn on_circuit_grid(point: Point) -> bool {
    i64::from(point.0).abs().max(i64::from(point.1).abs()) <= crate::format::MAX_COORDINATE
}

pub(super) fn manhattan(a: Point, b: Point) -> i32 {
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
pub(super) fn interior(wire: Wire) -> Vec<Point> {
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

/// Try head-on pin approaches first, then allow side approaches. Rank clear
/// paths by length, bend count and crossings within each group. Search a fixed
/// number of tracks per pair. For K pairs, P pin/end contacts and W wires,
/// overhead is O((K + 1) * ((P + W) log(P + W) + N)) time and O(P + W + N)
/// scratch, excluding the shared pin-exit index, for N component bodies.
pub(super) fn best_path(circuit: &Circuit, pairs: &[(Point, Point)]) -> Option<Vec<Point>> {
    let exits = lint::pin_exits(circuit);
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
        for &(from, to) in pairs {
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
            return Some(path);
        }
    }
    None
}

pub(super) fn add_path(circuit: &mut Circuit, path: &[Point]) {
    // Wires join only at their ends.
    split_at(circuit, path[0]);
    split_at(circuit, *path.last().unwrap());
    circuit
        .wires
        .extend(path.windows(2).map(|leg| Wire(leg[0], leg[1])));
}

#[derive(Clone, Copy)]
pub(super) enum ConnectionChange {
    Lost,
    Merged,
    Split,
}

/// Compare the partition of corresponding contacts. Net numbers are local to
/// each circuit. For P contact pairs this takes expected O(P) time and space.
pub(super) fn connection_changes(
    before: &crate::circuit::topology::Connectivity,
    after: &crate::circuit::topology::Connectivity,
    contacts: impl IntoIterator<Item = (Point, Point)>,
) -> impl Iterator<Item = (Point, ConnectionChange)> {
    use crate::circuit::topology::ROOT_SCOPE;
    use std::collections::HashMap;

    let mut old_by_new = HashMap::new();
    let mut new_by_old = HashMap::new();
    contacts.into_iter().filter_map(move |(from, to)| {
        let &old = before.points.get(&(ROOT_SCOPE, from))?;
        let Some(&new) = after.points.get(&(ROOT_SCOPE, to)) else {
            return Some((to, ConnectionChange::Lost));
        };
        let merged = old_by_new.insert(new, old).is_some_and(|seen| seen != old);
        let split = new_by_old.insert(old, new).is_some_and(|seen| seen != new);
        if merged {
            Some((to, ConnectionChange::Merged))
        } else if split {
            Some((to, ConnectionChange::Split))
        } else {
            None
        }
    })
}
