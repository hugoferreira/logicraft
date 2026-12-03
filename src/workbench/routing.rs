//! Orthogonal routing with pin approaches shared by schematic edits.
use super::{Circuit, GRID, Point, lint};
use crate::circuit::Wire;
use std::collections::{BTreeSet, HashMap, HashSet};

const CELL: i32 = 8 * GRID;
const MAX_INDEX_CELLS: i64 = 128;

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

// A short route sees only nearby objects. Very long wires use a separate
// list, keeping index size bounded for large coordinate ranges.
struct Cells<T> {
    buckets: HashMap<(i32, i32), Vec<T>>,
    wide: Vec<T>,
}

impl<T> Default for Cells<T> {
    fn default() -> Self {
        Self {
            buckets: HashMap::new(),
            wide: Vec::new(),
        }
    }
}

fn cells(a: Point, b: Point) -> Option<impl Iterator<Item = (i32, i32)>> {
    let [x0, x1] = [a.0.min(b.0), a.0.max(b.0)].map(|x| x.div_euclid(CELL));
    let [y0, y1] = [a.1.min(b.1), a.1.max(b.1)].map(|y| y.div_euclid(CELL));
    (i64::from(x1 - x0 + 1) * i64::from(y1 - y0 + 1) <= MAX_INDEX_CELLS)
        .then(|| (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y))))
}

impl<T: Copy + Eq + std::hash::Hash> Cells<T> {
    fn insert(&mut self, a: Point, b: Point, value: T) {
        if let Some(cells) = cells(a, b) {
            for cell in cells {
                self.buckets.entry(cell).or_default().push(value);
            }
        } else {
            self.wide.push(value);
        }
    }

    fn near(&self, a: Point, b: Point) -> impl Iterator<Item = T> + '_ {
        let selected = cells(a, b);
        let all = selected.is_none();
        let mut seen = HashSet::new();
        selected
            .into_iter()
            .flatten()
            .filter_map(|cell| self.buckets.get(&cell))
            .flat_map(|entries| entries.iter().copied())
            .chain(
                self.buckets
                    .values()
                    .take(if all { self.buckets.len() } else { 0 })
                    .flat_map(|entries| entries.iter().copied()),
            )
            .chain(self.wide.iter().copied())
            .filter(move |&value| seen.insert(value))
    }
}

pub(super) struct Router {
    exits: HashMap<Point, Point>,
    fronts: Cells<Point>,
    points: Cells<Point>,
    bodies: Vec<lint::Bounds>,
    body_cells: Cells<usize>,
    wires: Cells<usize>,
}

impl Router {
    /// Indexes P pin contacts, N bodies and W wires in expected O(P + N + W)
    /// time and space. The per-object number of indexed cells is bounded.
    pub(super) fn new(circuit: &Circuit) -> Self {
        let mut router = Self {
            exits: lint::pin_exits(circuit),
            fronts: Cells::default(),
            points: Cells::default(),
            bodies: circuit.nodes.iter().filter_map(lint::body).collect(),
            body_cells: Cells::default(),
            wires: Cells::default(),
        };
        for node in &circuit.nodes {
            for (_, point) in node.positioned_pins() {
                router.points.insert(point, point, point);
            }
        }
        for &point in router.exits.keys() {
            let stub = router.stub(point).unwrap();
            router.fronts.insert(stub, stub, stub);
        }
        for (id, bounds) in router.bodies.iter().enumerate() {
            let area = bounds.grow(GRID);
            router.body_cells.insert(area.min, area.max, id);
        }
        for (id, &wire) in circuit.wires.iter().enumerate() {
            router.index_wire(id, wire);
        }
        router
    }

    fn stub(&self, point: Point) -> Option<Point> {
        self.exits
            .get(&point)
            .map(|exit| point + Point(exit.0 * GRID, exit.1 * GRID))
    }

    fn index_wire(&mut self, id: usize, Wire(a, b): Wire) {
        self.wires.insert(a, b, id);
        self.points.insert(a, a, a);
        self.points.insert(b, b, b);
    }

    /// For a fixed number of orthogonal legs, inspection is expected O(C)
    /// time and space for C visited index entries, including wide objects.
    fn path_cost(&self, circuit: &Circuit, path: &[Point]) -> Option<(i32, i32)> {
        let from = path[0];
        let to = *path.last()?;
        let legs: Vec<_> = path.windows(2).map(|leg| Wire(leg[0], leg[1])).collect();
        if legs.is_empty()
            || path.iter().any(|&point| !on_circuit_grid(point))
            || path[1..path.len() - 1].iter().any(|&bend| {
                self.wires
                    .near(bend, bend)
                    .any(|i| circuit.wires[i].contains(bend))
            })
        {
            return None;
        }
        let mut cost = 0;
        let mut crossings = 0;
        let start_stub = self.stub(from);
        let end_stub = self.stub(to);
        for (i, &leg @ Wire(a, b)) in legs.iter().enumerate() {
            if (i > 0 && leg.contains(from))
                || (i + 1 < legs.len() && leg.contains(to))
                || legs[i + 1..].iter().any(|&later| overlapping(leg, later))
                || self
                    .points
                    .near(a, b)
                    .any(|p| p != from && p != to && leg.contains(p))
                || self.fronts.near(a, b).any(|p| {
                    p != from
                        && p != to
                        && Some(p) != start_stub
                        && Some(p) != end_stub
                        && leg.contains(p)
                })
                || self.body_cells.near(a, b).any(|id| {
                    let body = self.bodies[id];
                    body.blocks(a, b) || body.crowds(a, b)
                })
            {
                return None;
            }
            cost += manhattan(a, b);
            for candidate in self.wires.near(a, b).map(|id| circuit.wires[id]) {
                if overlapping(leg, candidate) {
                    return None;
                }
                if lint::crossing(leg, candidate) {
                    crossings += 1;
                }
            }
        }
        Some((crossings, cost + 2 * GRID * (path.len() as i32 - 2)))
    }

    /// Try a fixed number of tracks per pair, preferring head-on approaches.
    /// Work is O(K + V) for K endpoint pairs and V visited index entries
    /// across candidates. Scratch is bounded by the largest path inspection.
    pub(super) fn best_path(
        &self,
        circuit: &Circuit,
        pairs: &[(Point, Point)],
    ) -> Option<Vec<Point>> {
        self.best_path_with_priority(circuit, pairs, false)
    }

    pub(super) fn best_path_with_priority(
        &self,
        circuit: &Circuit,
        pairs: &[(Point, Point)],
        prefer_fewer_crossings: bool,
    ) -> Option<Vec<Point>> {
        for head_on in [true, false] {
            let mut best = None::<((i32, i32), Vec<Point>)>;
            for &(from, to) in pairs {
                let (start, end) = if head_on {
                    (self.stub(from).unwrap_or(from), self.stub(to).unwrap_or(to))
                } else {
                    (from, to)
                };
                for middle in routes(start, end) {
                    let mut path = vec![from];
                    path.extend(middle);
                    path.push(to);
                    straighten(&mut path);
                    let minimum = path
                        .windows(2)
                        .map(|leg| manhattan(leg[0], leg[1]))
                        .sum::<i32>()
                        + 2 * GRID * (path.len() as i32 - 2);
                    if best
                        .as_ref()
                        .is_some_and(|(least, _)| *least <= (0, minimum))
                    {
                        continue;
                    }
                    if let Some((crossings, cost)) = self.path_cost(circuit, &path) {
                        let score = if prefer_fewer_crossings {
                            (crossings, cost)
                        } else {
                            (0, cost + crossings * 4 * GRID)
                        };
                        if best.as_ref().is_none_or(|(least, _)| score < *least) {
                            best = Some((score, path));
                        }
                    }
                }
            }
            if let Some((_, path)) = best {
                return Some(path);
            }
        }
        None
    }

    pub(super) fn add_path(&mut self, circuit: &mut Circuit, path: &[Point]) {
        for &at in [path[0], path[path.len() - 1]].iter() {
            let split = self
                .wires
                .near(at, at)
                .filter(|&id| {
                    let wire = circuit.wires[id];
                    wire.0 != at && wire.1 != at && wire.contains(at)
                })
                .min();
            if let Some(id) = split {
                let Wire(start, end) = circuit.wires[id];
                // The shortened wire is a subset of its original cells.
                // Its old index entries remain safe until this batch ends.
                circuit.wires[id] = Wire(start, at);
                self.push_wire(circuit, Wire(at, end));
            }
        }
        for leg in path.windows(2) {
            self.push_wire(circuit, Wire(leg[0], leg[1]));
        }
    }

    fn push_wire(&mut self, circuit: &mut Circuit, wire: Wire) {
        self.index_wire(circuit.wires.len(), wire);
        circuit.wires.push(wire);
    }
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
