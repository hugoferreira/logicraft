//! Orthogonal routing with pin approaches shared by schematic edits.
use super::{Circuit, GRID, Point, lint};
use crate::circuit::Wire;
use std::collections::{BTreeSet, HashMap};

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

/// The two middle points for each one- or two-bend route, in tie-break order.
/// A repeated corner encodes a one-bend route. The number of tracks is fixed.
fn route_tracks(start: Point, end: Point) -> impl Iterator<Item = [Point; 2]> {
    [[Point(start.0, end.1); 2], [Point(end.0, start.1); 2]]
        .into_iter()
        .chain((1..=12).flat_map(move |step| {
            [step * GRID, -step * GRID]
                .into_iter()
                .flat_map(move |offset| {
                    let left = start.0 + offset;
                    let right = end.0 + offset;
                    let top = start.1 + offset;
                    let bottom = end.1 + offset;
                    [
                        [Point(left, start.1), Point(left, end.1)],
                        [Point(right, start.1), Point(right, end.1)],
                        [Point(start.0, top), Point(end.0, top)],
                        [Point(start.0, bottom), Point(end.0, bottom)],
                    ]
                })
        }))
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

/// Remove repeated points and intermediate straight points from a fixed-size
/// route. A fold stays in the route so validation can reject its overlap.
fn straighten(path: &mut [Point; 6]) -> &[Point] {
    let mut len = 1;
    for index in 1..path.len() {
        let point = path[index];
        if point != path[len - 1] {
            path[len] = point;
            len += 1;
        }
    }
    let mut index = 1;
    while index + 1 < len {
        let (a, b, c) = (path[index - 1], path[index], path[index + 1]);
        let between = |a: i32, b: i32, c: i32| a.min(c) < b && b < a.max(c);
        if (a.0 == b.0 && b.0 == c.0 && between(a.1, b.1, c.1))
            || (a.1 == b.1 && b.1 == c.1 && between(a.0, b.0, c.0))
        {
            path.copy_within(index + 1..len, index);
            len -= 1;
        } else {
            index += 1;
        }
    }
    &path[..len]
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

impl<T: Copy> Cells<T> {
    fn insert(&mut self, a: Point, b: Point, value: T) {
        if let Some(cells) = cells(a, b) {
            for cell in cells {
                self.buckets.entry(cell).or_default().push(value);
            }
        } else {
            self.wide.push(value);
        }
    }

    /// A point query visits the entries in its cell and the wide objects.
    fn at(&self, point: Point) -> impl Iterator<Item = T> + '_ {
        let cell = (point.0.div_euclid(CELL), point.1.div_euclid(CELL));
        self.buckets
            .get(&cell)
            .into_iter()
            .flatten()
            .chain(&self.wide)
            .copied()
    }

    /// Visit entries until the predicate succeeds. Entries in more than one
    /// cell may recur. For C visited cells and E entries this takes expected
    /// O(C + E) time and O(1) scratch.
    fn any_near(&self, a: Point, b: Point, mut predicate: impl FnMut(T) -> bool) -> bool {
        if let Some(cells) = cells(a, b) {
            for cell in cells {
                if let Some(entries) = self.buckets.get(&cell)
                    && entries.iter().copied().any(&mut predicate)
                {
                    return true;
                }
            }
        } else {
            for entries in self.buckets.values() {
                if entries.iter().copied().any(&mut predicate) {
                    return true;
                }
            }
        }
        self.wide.iter().copied().any(predicate)
    }
}

#[derive(Clone, Copy)]
pub(super) enum RoutePriority {
    Balanced,
    FewestCrossings,
}

impl RoutePriority {
    fn score(self, crossings: i32, cost: i32) -> (i32, i32) {
        match self {
            Self::Balanced => (0, cost + crossings * 4 * GRID),
            Self::FewestCrossings => (crossings, cost),
        }
    }
}

#[derive(Clone, Copy)]
enum Contact {
    Endpoint(Point),
    Stub(Point),
}

pub(super) struct Router {
    exits: HashMap<Point, Point>,
    contacts: Cells<Contact>,
    bodies: Vec<lint::Bounds>,
    body_cells: Cells<usize>,
    wires: Cells<usize>,
    wire_visits: Vec<usize>,
    visit_epoch: usize,
}

impl Router {
    /// Indexes P pin contacts, N bodies and W wires in expected O(P + N + W)
    /// time and space. The per-object number of indexed cells is bounded.
    pub(super) fn new(circuit: &Circuit) -> Self {
        let mut router = Self {
            exits: lint::pin_exits(circuit),
            contacts: Cells::default(),
            bodies: circuit.nodes.iter().filter_map(lint::body).collect(),
            body_cells: Cells::default(),
            wires: Cells::default(),
            wire_visits: Vec::with_capacity(circuit.wires.len()),
            visit_epoch: 0,
        };
        for node in &circuit.nodes {
            for (_, point) in node.positioned_pins() {
                router
                    .contacts
                    .insert(point, point, Contact::Endpoint(point));
            }
        }
        for &point in router.exits.keys() {
            let stub = router.stub(point).unwrap();
            router.contacts.insert(stub, stub, Contact::Stub(stub));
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
        self.wire_visits.push(0);
        self.contacts.insert(a, a, Contact::Endpoint(a));
        self.contacts.insert(b, b, Contact::Endpoint(b));
    }

    /// Inspect the fixed number of route legs in expected O(C + E) time for
    /// C index cells and E candidate entries. Reuses one visit mark per wire
    /// and requires O(1) additional scratch. Epoch rollover clears W wire
    /// marks once after exhausting the integer counter, in O(W) time.
    fn score_path(
        &mut self,
        circuit: &Circuit,
        path: &[Point],
        base_cost: i32,
        priority: RoutePriority,
        best: Option<(i32, i32)>,
    ) -> Option<(i32, i32)> {
        let from = path[0];
        let to = path[path.len() - 1];
        if path.iter().any(|&point| !on_circuit_grid(point))
            || path[1..path.len() - 1].iter().any(|&bend| {
                self.wires
                    .at(bend)
                    .any(|id| circuit.wires[id].contains(bend))
            })
        {
            return None;
        }

        let start_stub = self.stub(from);
        let end_stub = self.stub(to);
        let mut crossings = 0;
        for (index, leg) in path.windows(2).enumerate() {
            let [a, b] = [leg[0], leg[1]];
            let wire = Wire(a, b);
            if (index > 0 && wire.contains(from))
                || (index + 2 < path.len() && wire.contains(to))
                || path[index + 1..]
                    .windows(2)
                    .any(|later| overlapping(wire, Wire(later[0], later[1])))
                || self.contacts.any_near(a, b, |contact| {
                    let p = match contact {
                        Contact::Endpoint(p) => p,
                        Contact::Stub(p) if Some(p) == start_stub || Some(p) == end_stub => {
                            return false;
                        }
                        Contact::Stub(p) => p,
                    };
                    p != from && p != to && wire.contains(p)
                })
                || self
                    .body_cells
                    .any_near(a, b, |id| self.bodies[id].blocks_or_crowds(a, b))
            {
                return None;
            }

            self.visit_epoch = self.visit_epoch.wrapping_add(1);
            if self.visit_epoch == 0 {
                self.wire_visits.fill(0);
                self.visit_epoch = 1;
            }
            let epoch = self.visit_epoch;
            let visits = &mut self.wire_visits;
            if self.wires.any_near(a, b, |id| {
                if visits[id] == epoch {
                    return false;
                }
                visits[id] = epoch;
                let existing = circuit.wires[id];
                if overlapping(wire, existing) {
                    return true;
                }
                if lint::crossing(wire, existing) {
                    crossings += 1;
                    // Additional legs cannot reduce the cost already accrued.
                    return best.is_some_and(|score| priority.score(crossings, base_cost) >= score);
                }
                false
            }) {
                return None;
            }
        }
        Some(priority.score(crossings, base_cost))
    }

    pub(super) fn best_path(
        &mut self,
        circuit: &Circuit,
        pairs: &[(Point, Point)],
    ) -> Option<Vec<Point>> {
        self.best_path_with_priority(circuit, pairs, RoutePriority::Balanced)
    }

    /// Try a fixed number of tracks for each pair, preferring head-on routes.
    /// For K pairs and V visits to index cells and entries across all tracks,
    /// uses expected O(K + V) time and O(1) additional scratch.
    pub(super) fn best_path_with_priority(
        &mut self,
        circuit: &Circuit,
        pairs: &[(Point, Point)],
        priority: RoutePriority,
    ) -> Option<Vec<Point>> {
        for head_on in [true, false] {
            let mut best = None::<((i32, i32), [Point; 6], usize)>;
            for &(from, to) in pairs {
                let lower_bound = (0, manhattan(from, to));
                if best.is_some_and(|(score, ..)| score <= lower_bound) {
                    continue;
                }
                let (start, end) = if head_on {
                    (self.stub(from).unwrap_or(from), self.stub(to).unwrap_or(to))
                } else {
                    (from, to)
                };
                for [first, second] in route_tracks(start, end) {
                    let mut points = [from, start, first, second, end, to];
                    let path = straighten(&mut points);
                    let len = path.len();
                    if len < 2 {
                        continue;
                    }
                    let base_cost = path
                        .windows(2)
                        .map(|leg| manhattan(leg[0], leg[1]))
                        .sum::<i32>()
                        + 2 * GRID * (len as i32 - 2);
                    let best_score = best.map(|(score, ..)| score);
                    if best_score.is_some_and(|score| (0, base_cost) >= score) {
                        continue;
                    }
                    if let Some(score) =
                        self.score_path(circuit, path, base_cost, priority, best_score)
                        && best_score.is_none_or(|least| score < least)
                    {
                        best = Some((score, points, len));
                        if score == lower_bound {
                            break;
                        }
                    }
                }
            }
            if let Some((_, points, len)) = best {
                return Some(points[..len].to_vec());
            }
        }
        None
    }

    /// O(E + L) expected time for E entries at the endpoints and L new legs.
    /// Index entries added per leg are bounded, using O(L) additional space.
    pub(super) fn add_path(&mut self, circuit: &mut Circuit, path: &[Point]) {
        for &at in [path[0], path[path.len() - 1]].iter() {
            let split = self
                .wires
                .at(at)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_query_counts_each_crossing_once() {
        let circuit = Circuit {
            wires: vec![Wire(Point(0, -2 * CELL), Point(0, 2 * CELL))],
            ..Circuit::default()
        };
        let left = Point(-100 * CELL, 0);
        let right = Point(100 * CELL, 0);
        let path = [left, right];
        let length = manhattan(left, right);
        let mut router = Router::new(&circuit);
        assert_eq!(
            router.score_path(
                &circuit,
                &path,
                length,
                RoutePriority::FewestCrossings,
                None
            ),
            Some((1, length))
        );
        assert_eq!(
            router.score_path(&circuit, &path, length, RoutePriority::Balanced, None),
            Some((0, length + 4 * GRID))
        );
    }
}
