//! Readability checks over a digital schematic. [Rules](../../../docs/diagram-lint.md)
use crate::geometry::digital_local_bounds;
use logicraft_circuit::circuit::{Circuit, GRID, Kind, Node, Pin, Point, Wire};
use std::collections::{HashMap, HashSet};

/// A rule of the schematic lint, named by its identifier in the rule list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rule {
    /// G1: two component bodies intersect.
    BodyOverlap,
    /// G2: a wire runs through a component body or a tunnel label.
    WireThroughBody,
    /// C1: a wire end touches no pin and no other wire end.
    DanglingWire,
    /// P5: a pin lies in the interior of a wire segment.
    PinOnWire,
    /// C2: a pin has nothing attached and no no-connect marker.
    OpenPin,
    /// R5: a wire meets a pin from the side, along the edge of its body.
    PinEnteredSideways,
    /// R6: several wires end on one pin.
    JunctionOnPin,
    /// R7: two wires of one net cross without joining.
    NetCrossesItself,
    /// R8: two equivalent gate inputs can be exchanged to remove a crossing.
    CrossedSymmetricInputs,
    /// S7: a wire runs beside a body, closer than one grid step.
    WireCrowdsBody,
    /// A1: a terminal is off the axis of the only pin it joins.
    TerminalOffAxis,
    /// A2: two terminals side by side or stacked are almost aligned.
    NearMissAlignment,
    /// O1: a ground does not point down, or a power symbol up.
    SupplyOrientation,
    /// O2: a supply symbol is far from every pin it serves.
    SupplyFarAway,
}

impl Rule {
    pub fn id(self) -> &'static str {
        match self {
            Self::BodyOverlap => "G1",
            Self::WireThroughBody => "G2",
            Self::DanglingWire => "C1",
            Self::PinOnWire => "P5",
            Self::OpenPin => "C2",
            Self::PinEnteredSideways => "R5",
            Self::JunctionOnPin => "R6",
            Self::NetCrossesItself => "R7",
            Self::CrossedSymmetricInputs => "R8",
            Self::WireCrowdsBody => "S7",
            Self::TerminalOffAxis => "A1",
            Self::NearMissAlignment => "A2",
            Self::SupplyOrientation => "O1",
            Self::SupplyFarAway => "O2",
        }
    }

    /// Whether the defect makes part of the schematic unreadable or
    /// ambiguous. The other rules report what makes it harder to read.
    pub fn is_error(self) -> bool {
        matches!(
            self,
            Self::BodyOverlap | Self::WireThroughBody | Self::DanglingWire | Self::PinOnWire
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub rule: Rule,
    /// A point of the schematic that shows the problem.
    pub at: Point,
    pub components: Vec<usize>,
    pub wire: Option<usize>,
    pub message: String,
}

/// An axis-aligned box in circuit units, with `min` at or below `max` on
/// both axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub min: Point,
    pub max: Point,
}

/// A wire may overlap a body by this much where it meets a pin.
const PIN_REACH: i32 = 4;
/// A supply symbol serves a pin within this distance.
const SUPPLY_REACH: i32 = 4 * GRID;
/// Terminals further apart than this are not compared for alignment.
const ALIGNMENT_REACH: i32 = 10 * GRID;
/// Side of a bucket of the spatial index.
const CELL: i32 = 8 * GRID;

impl Bounds {
    fn of(first: Point, second: Point) -> Self {
        Self {
            min: Point(first.0.min(second.0), first.1.min(second.1)),
            max: Point(first.0.max(second.0), first.1.max(second.1)),
        }
    }

    fn shrink(self, by: i32) -> Self {
        Self {
            min: Point(self.min.0 + by, self.min.1 + by),
            max: Point(self.max.0 - by, self.max.1 - by),
        }
    }

    pub fn grow(self, by: i32) -> Self {
        self.shrink(-by)
    }

    /// Whether a wire from `from` to `to` would run through the box, beyond
    /// the reach of a pin on its edge.
    pub fn blocks(self, from: Point, to: Point) -> bool {
        self.shrink(2).covered(from, to) > PIN_REACH
    }

    /// Whether a wire from `from` to `to` runs beside the box for more than a
    /// grid step, closer than one step and without entering it.
    fn crowds(self, from: Point, to: Point) -> bool {
        self.within_clearance(from, to) && !self.blocks(from, to)
    }

    pub(crate) fn blocks_or_crowds(self, from: Point, to: Point) -> bool {
        self.blocks(from, to) || self.within_clearance(from, to)
    }

    fn within_clearance(self, from: Point, to: Point) -> bool {
        self.grow(GRID - 1).covered(from, to) > GRID + PIN_REACH
    }

    fn centre(self) -> Point {
        Point((self.min.0 + self.max.0) / 2, (self.min.1 + self.max.1) / 2)
    }

    fn shifted(self, by: Point) -> Self {
        Self {
            min: self.min + by,
            max: self.max + by,
        }
    }

    pub fn intersects(self, other: Self) -> bool {
        self.min.0 < other.max.0
            && other.min.0 < self.max.0
            && self.min.1 < other.max.1
            && other.min.1 < self.max.1
    }

    /// Length of the part of an axis-aligned segment inside the box. Zero for
    /// a diagonal segment.
    fn covered(self, from: Point, to: Point) -> i32 {
        let span = |a: i32, b: i32, low: i32, high: i32| a.max(b).min(high) - a.min(b).max(low);
        if from.1 == to.1 && self.min.1 < from.1 && from.1 < self.max.1 {
            span(from.0, to.0, self.min.0, self.max.0).max(0)
        } else if from.0 == to.0 && self.min.0 < from.0 && from.0 < self.max.0 {
            span(from.1, to.1, self.min.1, self.max.1).max(0)
        } else {
            0
        }
    }

    fn outward_at(self, at: Point) -> Point {
        [
            (at.0 - self.min.0, Point(-1, 0)),
            (self.max.0 - at.0, Point(1, 0)),
            (at.1 - self.min.1, Point(0, -1)),
            (self.max.1 - at.1, Point(0, 1)),
        ]
        .into_iter()
        .min_by_key(|&(depth, _)| depth)
        .unwrap()
        .1
    }

    fn reaches_edge(self, at: Point, exit: Point) -> bool {
        match exit {
            Point(-1, 0) => at.0 <= self.min.0,
            Point(1, 0) => at.0 >= self.max.0,
            Point(0, -1) => at.1 <= self.min.1,
            Point(0, 1) => at.1 >= self.max.1,
            _ => false,
        }
    }

    fn cells(self) -> impl Iterator<Item = (i32, i32)> {
        let [x0, x1] = [self.min.0, self.max.0].map(|x| x.div_euclid(CELL));
        let [y0, y1] = [self.min.1, self.max.1].map(|y| y.div_euclid(CELL));
        (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
    }
}

// Diagonal segments cannot match either of the orthogonal intersection checks.
fn orthogonal_cells(wire: Wire, margin: i32) -> impl Iterator<Item = (i32, i32)> {
    (wire.0.0 == wire.1.0 || wire.0.1 == wire.1.1)
        .then(|| Bounds::of(wire.0, wire.1).grow(margin))
        .into_iter()
        .flat_map(Bounds::cells)
}

/// Whether two axis-aligned segments cross at a point inside both.
pub fn crossing(a: Wire, b: Wire) -> bool {
    crossing_at(a, b).is_some()
}

fn crossing_at(a: Wire, b: Wire) -> Option<Point> {
    let inside = |value: i32, from: i32, to: i32| from.min(to) < value && value < from.max(to);
    let (horizontal, vertical) = if a.0.1 == a.1.1 && b.0.0 == b.1.0 {
        (a, b)
    } else if b.0.1 == b.1.1 && a.0.0 == a.1.0 {
        (b, a)
    } else {
        return None;
    };
    let at = Point(vertical.0.0, horizontal.0.1);
    (inside(at.0, horizontal.0.0, horizontal.1.0) && inside(at.1, vertical.0.1, vertical.1.1))
        .then_some(at)
}

/// The box a component is drawn in, with a tunnel's label. `None` for
/// annotations, which may frame or sit under other parts.
pub fn body(node: &Node) -> Option<Bounds> {
    if matches!(node.kind, Kind::Note | Kind::Rectangle | Kind::Analog(_)) {
        return None;
    }
    let (first, second) = digital_local_bounds(node);
    Some(Bounds::of(node.transform(first), node.transform(second)))
}

fn pin_exit(node: &Node, bounds: Bounds, pin: &Pin, at: Point) -> Point {
    if (node.kind.has_selector() || node.kind == Kind::BitSelect)
        && node.pin_layout_columns().is_none()
        && pin.name == "Select"
        && pin.offset.1 != 0
    {
        // The default selector leads leave vertically in the symbol's own
        // coordinates. A tall rectangle can put a side edge closer to the pin.
        return node.transform(Point(0, pin.offset.1.signum())) - node.pos;
    }
    bounds.outward_at(at)
}

/// The unit step that leads away from the body at each pin: the direction a
/// wire leaves it head-on. A pin inside the bounds takes its nearest edge.
/// Pins of annotations, and a point where pins disagree, are left out.
///
/// Time and space O(P) for P pins.
pub fn pin_exits(circuit: &Circuit) -> HashMap<Point, Point> {
    let mut exits = HashMap::new();
    let mut contested = HashSet::new();
    for node in &circuit.nodes {
        let Some(body) = body(node) else { continue };
        for (pin, at) in node.positioned_pins() {
            let exit = pin_exit(node, body, &pin, at);
            if exits.insert(at, exit).is_some_and(|other| other != exit) {
                contested.insert(at);
            }
        }
    }
    for at in contested {
        exits.remove(&at);
    }
    exits
}

/// The representative of `index` in a union-find forest, halving the path.
fn root(parent: &mut [usize], mut index: usize) -> usize {
    while parent[index] != index {
        parent[index] = parent[parent[index]];
        index = parent[index];
    }
    index
}

fn describe(node: &Node) -> String {
    let name = node.name();
    if node.label.is_empty() || node.label == name {
        name.to_owned()
    } else {
        format!("{name} {}", node.label)
    }
}

struct InputLead {
    pin: usize,
    at: Point,
    exit: Point,
    wire: usize,
    other: Point,
}

struct SymmetricInputs<'a> {
    circuit: &'a Circuit,
    ends: &'a HashMap<Point, Vec<usize>>,
    sharing: &'a HashMap<Point, usize>,
    bodies: &'a [Option<Bounds>],
    body_cells: &'a HashMap<(i32, i32), Vec<usize>>,
    wire_cells: &'a HashMap<(i32, i32), Vec<usize>>,
}

impl SymmetricInputs<'_> {
    /// Checks crossing pairs of head-on inputs with the same facing direction.
    /// For N components, P input pins and Q candidate pairs, uses expected
    /// O(N + P + Q + V) time and O(P + Q) space, with V the local pin, body
    /// and wire visits needed to check that detours have room.
    fn check(
        &self,
        exits: &HashMap<Point, Point>,
        mut same_net: impl FnMut(Point, Point) -> bool,
        findings: &mut Vec<Finding>,
    ) {
        for (component, node) in self.circuit.nodes.iter().enumerate() {
            if !node.kind.has_interchangeable_inputs() {
                continue;
            }
            let mut inputs = Vec::new();
            for (pin_index, (pin, at)) in node.positioned_pins().enumerate() {
                if pin.output || self.sharing[&at] != 1 {
                    continue;
                }
                let (Some(&exit), Some(&[index])) =
                    (exits.get(&at), self.ends.get(&at).map(Vec::as_slice))
                else {
                    continue;
                };
                let Wire(a, b) = self.circuit.wires[index];
                let other = if a == at { b } else { a };
                let Point(x, y) = other - at;
                if Point(x.signum(), y.signum()) == exit {
                    inputs.push(InputLead {
                        pin: pin_index,
                        at,
                        exit,
                        wire: index,
                        other,
                    });
                }
            }
            let mut reported = HashSet::new();
            for lead in &inputs {
                let bend = lead.other;
                let Some(&[a, b]) = self.ends.get(&bend).map(Vec::as_slice) else {
                    continue;
                };
                if self.sharing.contains_key(&bend) {
                    continue;
                }
                let leg = if a == lead.wire { b } else { a };
                for peer in &inputs {
                    let pair = (lead.pin.min(peer.pin), lead.pin.max(peer.pin));
                    if lead.pin == peer.pin || lead.exit != peer.exit || reported.contains(&pair) {
                        continue;
                    }
                    let Some(crossing) =
                        crossing_at(self.circuit.wires[leg], self.circuit.wires[peer.wire])
                    else {
                        continue;
                    };
                    if same_net(lead.at, peer.at) || self.sharing.contains_key(&crossing) {
                        continue;
                    }
                    // Terminate the bent feed at the crossing and follow the
                    // other lead to its pin. Turn the other feed one grid step
                    // earlier so it can reach the first pin on a separate track.
                    let offset = Point(lead.exit.0 * GRID, lead.exit.1 * GRID);
                    let before = crossing + offset;
                    let aligned = bend + offset;
                    if crossing.0 % GRID != 0
                        || crossing.1 % GRID != 0
                        || !Wire(peer.other, crossing).contains(before)
                        || before == peer.other
                    {
                        continue;
                    }
                    let replaced = [lead.wire, leg, peer.wire];
                    if !self.clear(Wire(crossing, crossing), replaced)
                        || !self.clear(Wire(before, aligned), replaced)
                        || !self.clear(Wire(aligned, bend), replaced)
                    {
                        continue;
                    }
                    reported.insert(pair);
                    findings.push(Finding {
                        rule: Rule::CrossedSymmetricInputs,
                        at: crossing,
                        components: vec![component],
                        wire: Some(leg),
                        message: format!(
                            "swapping input pins {} and {} on {} can remove this crossing",
                            pair.0,
                            pair.1,
                            node.display_label()
                        ),
                    });
                }
            }
        }
    }

    fn clear(&self, wire: Wire, replaced: [usize; 3]) -> bool {
        for cell in orthogonal_cells(wire, GRID) {
            for &component in self.body_cells.get(&cell).into_iter().flatten() {
                let body = self.bodies[component].unwrap();
                if body.blocks_or_crowds(wire.0, wire.1)
                    || self.circuit.nodes[component]
                        .positioned_pins()
                        .any(|(_, at)| wire.contains(at))
                {
                    return false;
                }
            }
        }
        for cell in orthogonal_cells(wire, 0) {
            for &index in self.wire_cells.get(&cell).into_iter().flatten() {
                if replaced.contains(&index) {
                    continue;
                }
                let fixed = self.circuit.wires[index];
                if crossing(wire, fixed)
                    || [wire.0, wire.1].into_iter().any(|at| fixed.contains(at))
                    || [fixed.0, fixed.1].into_iter().any(|at| wire.contains(at))
                {
                    return false;
                }
            }
        }
        true
    }
}

/// The findings of every implemented rule, ordered by rule and position.
///
/// For N components, P pins, W wires, C cell visits, K candidate-pair
/// visits, S wire grid steps, U union-find path steps, F findings and B
/// formatted message bytes, expected time is
/// O(N + P + W + C + K + S + U + F log(F + 1) + B + T log(T + 1) + A + NL + G + Q + V).
/// Space is O(N + P + W + C + F + B). Repeated visits count separately in C
/// and K. T is the number of terminals, A the pairs of terminals within the
/// alignment reach of each other along x, and L the terminals that face a
/// single pin off their axis, each checked against every body. G counts the
/// group pins visited across all supply checks. R8 adds Q input-pair checks
/// and V local visits for plausible swaps. Runs on request.
pub fn lint(circuit: &Circuit) -> Vec<Finding> {
    let mut findings = Vec::new();
    if circuit.analog.is_some() {
        return findings;
    }
    let bodies: Vec<_> = circuit.nodes.iter().map(body).collect();
    let mut buckets = HashMap::<(i32, i32), Vec<usize>>::new();
    for (index, bounds) in bodies.iter().enumerate() {
        for cell in bounds.iter().flat_map(|bounds| bounds.cells()) {
            buckets.entry(cell).or_default().push(index);
        }
    }

    let mut pairs = HashSet::new();
    for members in buckets.values() {
        for (position, &first) in members.iter().enumerate() {
            for &second in &members[position + 1..] {
                let [a, b] = [first, second].map(|index| bodies[index].unwrap().shrink(1));
                if a.intersects(b) && pairs.insert((first.min(second), first.max(second))) {
                    let [low, high] = [first.min(second), first.max(second)];
                    findings.push(Finding {
                        rule: Rule::BodyOverlap,
                        at: circuit.nodes[high].pos,
                        components: vec![low, high],
                        wire: None,
                        message: format!(
                            "{} overlaps {}",
                            describe(&circuit.nodes[high]),
                            describe(&circuit.nodes[low])
                        ),
                    });
                }
            }
        }
    }

    let mut pins = HashSet::new();
    let mut component_exits = HashMap::new();
    for (index, node) in circuit.nodes.iter().enumerate() {
        for (pin, at) in node.positioned_pins() {
            pins.insert(at);
            if let Some(bounds) = bodies[index] {
                component_exits.insert((index, at), pin_exit(node, bounds, &pin, at));
            }
        }
    }
    let mut ends = HashMap::<Point, Vec<usize>>::new();
    for (index, wire) in circuit.wires.iter().enumerate() {
        for end in [wire.0, wire.1] {
            ends.entry(end).or_default().push(index);
        }
    }
    for (index, wire) in circuit.wires.iter().enumerate() {
        let mut through = HashSet::new();
        let mut beside = HashSet::new();
        for cell in orthogonal_cells(*wire, GRID) {
            for &component in buckets.get(&cell).into_iter().flatten() {
                // A wire that ends on a pin of the body is judged by how it
                // meets the pin, not by its distance.
                let own = component_exits.contains_key(&(component, wire.0))
                    || component_exits.contains_key(&(component, wire.1));
                // A no-connect marker is a mark on a pin, not a body to avoid.
                if !own
                    && circuit.nodes[component].kind != Kind::NoConnect
                    && bodies[component].unwrap().crowds(wire.0, wire.1)
                    && beside.insert(component)
                {
                    findings.push(Finding {
                        rule: Rule::WireCrowdsBody,
                        at: wire.0,
                        components: vec![component],
                        wire: Some(index),
                        message: format!(
                            "a wire runs closer than one grid step to {}",
                            describe(&circuit.nodes[component])
                        ),
                    });
                }
            }
        }
        let Point(dx, dy) = wire.1 - wire.0;
        let direction = Point(dx.signum(), dy.signum());
        let pin_approaches = [
            (wire.0, wire.1, direction),
            (wire.1, wire.0, Point(-direction.0, -direction.1)),
        ];
        for cell in orthogonal_cells(*wire, 0) {
            for &component in buckets.get(&cell).into_iter().flatten() {
                let bounds = bodies[component].unwrap();
                if bounds.blocks(wire.0, wire.1)
                    && !pin_approaches.iter().any(|&(pin, other, exit)| {
                        component_exits.get(&(component, pin)) == Some(&exit)
                            && bounds.reaches_edge(other, exit)
                    })
                    && through.insert(component)
                {
                    findings.push(Finding {
                        rule: Rule::WireThroughBody,
                        at: wire.0,
                        components: vec![component],
                        wire: Some(index),
                        message: format!(
                            "a wire runs through {}",
                            describe(&circuit.nodes[component])
                        ),
                    });
                }
            }
        }
        for end in [wire.0, wire.1] {
            if ends[&end].len() == 1 && !pins.contains(&end) {
                findings.push(Finding {
                    rule: Rule::DanglingWire,
                    at: end,
                    components: Vec::new(),
                    wire: Some(index),
                    message: "a wire ends without a connection".into(),
                });
            }
        }
        if (dx == 0) != (dy == 0) {
            let step = Point(dx.signum() * GRID, dy.signum() * GRID);
            let mut at = wire.0 + step;
            // Pins are on the grid, so a wire that starts off it passes none.
            while wire.0.0 % GRID == 0 && wire.0.1 % GRID == 0 && wire.contains(at) && at != wire.1
            {
                if pins.contains(&at) {
                    findings.push(Finding {
                        rule: Rule::PinOnWire,
                        at,
                        components: Vec::new(),
                        wire: Some(index),
                        message: "a wire passes over a pin without ending on it".into(),
                    });
                }
                at = at + step;
            }
        }
    }
    // Wires joined end to end are one group. A group that crosses itself took
    // a detour around its own trunk.
    let mut group = HashMap::<Point, usize>::new();
    let mut parent: Vec<usize> = Vec::new();
    let mut wire_cells = HashMap::<(i32, i32), Vec<usize>>::new();
    for (index, wire) in circuit.wires.iter().enumerate() {
        let [a, b] = [wire.0, wire.1].map(|end| {
            *group.entry(end).or_insert_with(|| {
                parent.push(parent.len());
                parent.len() - 1
            })
        });
        let (a, b) = (root(&mut parent, a), root(&mut parent, b));
        parent[a] = b;
        for cell in orthogonal_cells(*wire, 0) {
            wire_cells.entry(cell).or_default().push(index);
        }
    }
    let mut crossed = HashSet::new();
    for members in wire_cells.values() {
        for (position, &first) in members.iter().enumerate() {
            for &second in &members[position + 1..] {
                let (a, b) = (circuit.wires[first], circuit.wires[second]);
                if crossing(a, b)
                    && root(&mut parent, group[&a.0]) == root(&mut parent, group[&b.0])
                    && crossed.insert((first.min(second), first.max(second)))
                {
                    let (horizontal, vertical) = if a.0.1 == a.1.1 { (a, b) } else { (b, a) };
                    findings.push(Finding {
                        rule: Rule::NetCrossesItself,
                        at: Point(vertical.0.0, horizontal.0.1),
                        components: Vec::new(),
                        wire: Some(first.min(second)),
                        message: "a net crosses its own wire without joining it".into(),
                    });
                }
            }
        }
    }

    // A pin that nothing touches. A no-connect marker is a part with its pin
    // on the unused one, so a marked pin counts as attached.
    let mut sharing = HashMap::<Point, usize>::new();
    for node in &circuit.nodes {
        for (_, at) in node.positioned_pins() {
            *sharing.entry(at).or_default() += 1;
        }
    }
    for (index, node) in circuit.nodes.iter().enumerate() {
        if bodies[index].is_none() || matches!(node.kind, Kind::NoConnect) {
            continue;
        }
        let package = node.module.as_ref().is_some_and(|module| module.built_in);
        for (pin, at) in node.positioned_pins() {
            // The supply pins of a chip package are drawn for reference.
            let reference = package && matches!(pin.name, "VCC" | "GND");
            if !reference && sharing[&at] == 1 && !ends.contains_key(&at) {
                findings.push(Finding {
                    rule: Rule::OpenPin,
                    at,
                    components: vec![index],
                    wire: None,
                    message: format!(
                        "pin {} of {} is open; connect it or mark it as unused",
                        node.pin_name(&pin),
                        describe(node)
                    ),
                });
            }
        }
    }

    let exits = pin_exits(circuit);
    SymmetricInputs {
        circuit,
        ends: &ends,
        sharing: &sharing,
        bodies: &bodies,
        body_cells: &buckets,
        wire_cells: &wire_cells,
    }
    .check(
        &exits,
        |a, b| root(&mut parent, group[&a]) == root(&mut parent, group[&b]),
        &mut findings,
    );
    // A pull resistor has one pin, which sits on the wire it pulls.
    let on_wire: HashSet<Point> = circuit
        .nodes
        .iter()
        .filter(|node| node.kind.pull())
        .flat_map(|node| node.positioned_pins().map(|(_, at)| at))
        .collect();
    for (index, wire) in circuit.wires.iter().enumerate() {
        for (end, other) in [(wire.0, wire.1), (wire.1, wire.0)] {
            let Point(dx, dy) = other - end;
            if !on_wire.contains(&end)
                && exits
                    .get(&end)
                    .is_some_and(|&exit| Point(dx.signum(), dy.signum()) != exit)
            {
                findings.push(Finding {
                    rule: Rule::PinEnteredSideways,
                    at: end,
                    components: Vec::new(),
                    wire: Some(index),
                    message: "a wire meets a pin from the side".into(),
                });
            }
        }
    }
    for (&at, wires) in &ends {
        let count = wires.len();
        if count > 1 && pins.contains(&at) && !on_wire.contains(&at) {
            findings.push(Finding {
                rule: Rule::JunctionOnPin,
                at,
                components: Vec::new(),
                wire: None,
                message: format!("{count} wires end on one pin"),
            });
        }
    }
    // The pins on each group of joined wires.
    let mut joined = HashMap::<usize, Vec<Point>>::new();
    for &at in &pins {
        if let Some(&index) = group.get(&at) {
            joined.entry(root(&mut parent, index)).or_default().push(at);
        }
    }
    let mut group_pins = |at: Point| -> &[Point] {
        group
            .get(&at)
            .map(|&index| root(&mut parent, index))
            .and_then(|index| joined.get(&index))
            .map_or(&[], Vec::as_slice)
    };

    // A terminal with one pin, and the only pin it joins when the two face
    // each other. `None` for a terminal that joins several pins or none.
    let terminal = |node: &Node| matches!(node.kind, Kind::Input | Kind::Output | Kind::Clock);
    let mut level = vec![false; circuit.nodes.len()];
    let mut terminals = Vec::new();
    for (index, node) in circuit.nodes.iter().enumerate() {
        let (Some(body), true) = (bodies[index], terminal(node)) else {
            continue;
        };
        terminals.push(index);
        let mut own = node.positioned_pins().map(|(_, at)| at);
        let (Some(pin), None) = (own.next(), own.next()) else {
            continue;
        };
        let (&[first, second], Some(&exit), Some(&[_])) = (
            group_pins(pin),
            exits.get(&pin),
            ends.get(&pin).map(Vec::as_slice),
        ) else {
            continue;
        };
        let peer = if first == pin { second } else { first };
        if exits.get(&peer) != Some(&Point(-exit.0, -exit.1)) {
            continue;
        }
        // Across the direction the two pins face.
        let offset = if exit.0 != 0 {
            Point(0, peer.1 - pin.1)
        } else {
            Point(peer.0 - pin.0, 0)
        };
        if offset == Point(0, 0) {
            level[index] = true;
        } else if !bodies.iter().enumerate().any(|(other, bounds)| {
            // With the gap of a grid step that stacked bodies need.
            other != index
                && bounds.is_some_and(|bounds| bounds.intersects(body.shifted(offset).grow(GRID)))
        }) {
            findings.push(Finding {
                rule: Rule::TerminalOffAxis,
                at: pin,
                components: vec![index],
                wire: None,
                message: format!("{} could be level with the pin it joins", describe(node)),
            });
        }
    }

    // Terminals of one kind that share part of a row or a column without
    // sharing its line. One that is level with its pin has a reason.
    terminals.sort_by_key(|&index| bodies[index].unwrap().min.0);
    for (position, &first) in terminals.iter().enumerate() {
        let a = bodies[first].unwrap();
        for &second in &terminals[position + 1..] {
            let b = bodies[second].unwrap();
            if b.min.0 - a.max.0 > ALIGNMENT_REACH {
                break;
            }
            let (one, two) = (&circuit.nodes[first], &circuit.nodes[second]);
            if one.kind != two.kind || one.rotation != two.rotation || level[first] || level[second]
            {
                continue;
            }
            let rows = a.min.1 < b.max.1 && b.min.1 < a.max.1;
            let columns = a.min.0 < b.max.0 && b.min.0 < a.max.0;
            let gap = (b.min.1 - a.max.1).max(a.min.1 - b.max.1);
            let staggered = (rows && !columns && one.pos.1 != two.pos.1)
                || (columns && !rows && one.pos.0 != two.pos.0 && gap <= ALIGNMENT_REACH);
            if staggered {
                findings.push(Finding {
                    rule: Rule::NearMissAlignment,
                    at: two.pos,
                    components: vec![first, second],
                    wire: None,
                    message: format!("{} and {} are almost aligned", describe(one), describe(two)),
                });
            }
        }
    }

    for (index, node) in circuit.nodes.iter().enumerate() {
        let (Some(body), true) = (
            bodies[index],
            matches!(node.kind, Kind::Ground | Kind::Power),
        ) else {
            continue;
        };
        let Some((_, pin)) = node.positioned_pins().next() else {
            continue;
        };
        let Point(dx, dy) = body.centre() - pin;
        let upright = dx.abs() < dy.abs() && (dy > 0) == (node.kind == Kind::Ground);
        if !upright {
            findings.push(Finding {
                rule: Rule::SupplyOrientation,
                at: pin,
                components: vec![index],
                wire: None,
                message: if node.kind == Kind::Ground {
                    "a ground symbol does not point down".into()
                } else {
                    "a power symbol does not point up".into()
                },
            });
        }
        let served = group_pins(pin);
        if served.len() > 1
            && served
                .iter()
                .copied()
                .filter(|&at| at != pin)
                .all(|at| (at.0 - pin.0).abs() + (at.1 - pin.1).abs() > SUPPLY_REACH)
        {
            findings.push(Finding {
                rule: Rule::SupplyFarAway,
                at: pin,
                components: vec![index],
                wire: None,
                message: format!("{} is far from the pin it serves", describe(node)),
            });
        }
    }
    findings.sort_by(|a, b| {
        (a.rule, a.at.0, a.at.1, a.wire)
            .cmp(&(b.rule, b.at.0, b.at.1, b.wire))
            .then_with(|| a.components.cmp(&b.components))
    });
    findings
}

/// Totals that let two layouts of one circuit be compared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Metrics {
    /// Corners where two wires meet at a right angle away from any pin.
    pub bends: usize,
    /// Points where two wires cross without joining.
    pub crossings: usize,
    /// Total wire length in circuit units.
    pub wire_length: i64,
}

/// Bends, crossings and wire length of a digital schematic.
///
/// Expected O(P + W + C + K) time and O(P + W + C + J) space for P pins,
/// W wires, C wire-to-cell entries, K candidate pair visits and J distinct
/// crossing pairs. Runs on request.
pub fn metrics(circuit: &Circuit) -> Metrics {
    let mut metrics = Metrics::default();
    let pins: HashSet<Point> = circuit
        .nodes
        .iter()
        .flat_map(|node| node.positioned_pins().map(|(_, at)| at))
        .collect();
    let mut ends = HashMap::<Point, Vec<Option<bool>>>::new();
    let mut cells = HashMap::<(i32, i32), Vec<usize>>::new();
    for (index, wire) in circuit.wires.iter().enumerate() {
        let Point(dx, dy) = wire.1 - wire.0;
        metrics.wire_length += i64::from(dx.abs()) + i64::from(dy.abs());
        let horizontal = ((dx == 0) != (dy == 0)).then_some(dy == 0);
        for end in [wire.0, wire.1] {
            ends.entry(end).or_default().push(horizontal);
        }
        for cell in orthogonal_cells(*wire, 0) {
            cells.entry(cell).or_default().push(index);
        }
    }
    metrics.bends = ends
        .iter()
        .filter(|(at, directions)| {
            matches!(&directions[..], [Some(a), Some(b)] if a != b) && !pins.contains(at)
        })
        .count();
    let mut crossed = HashSet::new();
    for members in cells.values() {
        for (position, &first) in members.iter().enumerate() {
            for &second in &members[position + 1..] {
                if crossing(circuit.wires[first], circuit.wires[second]) {
                    crossed.insert((first.min(second), first.max(second)));
                }
            }
        }
    }
    metrics.crossings = crossed.len();
    metrics
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotated_mirrored_body_uses_the_same_local_extent() {
        let mut gate = Node::new(Kind::And, Point(100, 60), "");
        assert_eq!(digital_local_bounds(&gate), (Point(8, -10), Point(52, 50)));
        assert_eq!(
            body(&gate).map(|bounds| (bounds.min, bounds.max)),
            Some((Point(108, 50), Point(152, 110)))
        );

        gate.rotation = 1;
        gate.mirrored = true;
        assert_eq!(
            body(&gate).map(|bounds| (bounds.min, bounds.max)),
            Some((Point(50, 8), Point(110, 52)))
        );
    }

    fn crossed_inputs(kind: Kind) -> (Circuit, [Point; 3]) {
        let gate = Node::new(kind, Point(360, 0), "Carry");
        let pins: Vec<_> = gate.positioned_pins().collect();
        // A mux also has a selector pin before its data inputs.
        let first = usize::from(kind == Kind::Mux);
        let upper = pins[first].1;
        let lower = pins[first + 1].1;
        let output = pins.iter().find(|(pin, _)| pin.output).unwrap().1;
        let a = Point(0, lower.1 + 160);
        let b = Point(0, lower.1);
        let start = Point(upper.0 - 80, a.1);
        let bend = Point(start.0, upper.1);
        let y = Point(640, output.1);
        (
            Circuit {
                nodes: vec![
                    Node::new(Kind::Input, a, "A"),
                    Node::new(Kind::Input, b, "B"),
                    gate,
                    Node::new(Kind::Output, y, "Y"),
                ],
                wires: vec![
                    Wire(a, start),
                    Wire(start, bend),
                    Wire(bend, upper),
                    Wire(b, lower),
                    Wire(output, y),
                ],
                ..Default::default()
            },
            [start, upper, lower],
        )
    }

    #[test]
    fn symmetric_input_swap_removes_a_crossing_and_preserves_the_truth_table() {
        for kind in [
            Kind::And,
            Kind::Nand,
            Kind::Or,
            Kind::Nor,
            Kind::Xor,
            Kind::Xnor,
        ] {
            let (mut circuit, [start, upper, lower]) = crossed_inputs(kind);
            let crossing = Point(start.0, lower.1);
            let found: Vec<_> = lint(&circuit)
                .into_iter()
                .filter(|finding| finding.rule == Rule::CrossedSymmetricInputs)
                .collect();
            assert_eq!(found.len(), 1, "{kind:?}");
            assert_eq!(found[0].at, crossing);
            assert_eq!(found[0].components, [2]);
            assert_eq!(found[0].wire, Some(1));
            assert!(!found[0].rule.is_error());
            assert!(found[0].message.contains("input pins 0 and 1 on Carry"));
            let table = logicraft_digital::sim::TruthTable::analyze(&circuit).unwrap();
            assert_eq!(metrics(&circuit).crossings, 1);

            let before = Point(start.0 - GRID, lower.1);
            let aligned = Point(before.0, upper.1);
            circuit.wires.splice(
                1..4,
                [
                    Wire(start, crossing),
                    Wire(crossing, lower),
                    Wire(circuit.nodes[1].pos, before),
                    Wire(before, aligned),
                    Wire(aligned, upper),
                ],
            );
            assert_eq!(metrics(&circuit).crossings, 0);
            assert!(lint(&circuit).iter().all(|finding| {
                finding.rule != Rule::CrossedSymmetricInputs && !finding.rule.is_error()
            }));
            assert_eq!(
                logicraft_digital::sim::TruthTable::analyze(&circuit)
                    .unwrap()
                    .rows,
                table.rows
            );
        }
    }

    #[test]
    fn symmetric_input_swap_follows_the_rotated_pin_approach() {
        let (mut circuit, [start, _, lower]) = crossed_inputs(Kind::Or);
        let rotate = |Point(x, y)| Point(y, -x);
        for entry in &mut circuit.nodes {
            entry.rotation = 1;
            entry.pos = rotate(entry.pos);
        }
        for Wire(a, b) in &mut circuit.wires {
            *a = rotate(*a);
            *b = rotate(*b);
        }
        assert!(lint(&circuit).iter().any(|finding| {
            finding.rule == Rule::CrossedSymmetricInputs
                && finding.at == rotate(Point(start.0, lower.1))
        }));
    }

    #[test]
    fn no_symmetric_input_swap_is_reported_for_muxes_blocked_routes_or_one_net() {
        let (mux, _) = crossed_inputs(Kind::Mux);
        assert_eq!(metrics(&mux).crossings, 1);

        let (mut blocked, [start, upper, _]) = crossed_inputs(Kind::Or);
        let corner = Point(start.0 - GRID, upper.1);
        blocked
            .wires
            .push(Wire(corner, corner + Point(0, -2 * GRID)));

        let (mut same_net, _) = crossed_inputs(Kind::Or);
        same_net
            .wires
            .push(Wire(same_net.nodes[0].pos, same_net.nodes[1].pos));
        assert!(
            lint(&same_net)
                .iter()
                .any(|finding| finding.rule == Rule::NetCrossesItself)
        );
        for circuit in [mux, blocked, same_net] {
            assert!(
                lint(&circuit)
                    .iter()
                    .all(|finding| finding.rule != Rule::CrossedSymmetricInputs)
            );
        }
    }

    #[test]
    fn a_wire_along_a_pin_column_and_a_branch_at_a_pin_are_reported() {
        let gate = Node::new(Kind::And, Point(0, 0), "G");
        let pins: Vec<_> = gate.positioned_pins().map(|(_, at)| at).collect();
        let exits = pin_exits(&Circuit {
            nodes: vec![gate.clone()],
            ..Default::default()
        });
        assert_eq!(exits[&pins[0]], Point(-1, 0));
        assert_eq!(exits[&pins[2]], Point(1, 0));

        // The first input is entered from above, and the output branches at
        // the pin.
        let above = pins[0] + Point(0, -GRID);
        let circuit = Circuit {
            wires: vec![
                Wire(Point(-200, above.1), above),
                Wire(above, pins[0]),
                Wire(Point(-200, pins[1].1), pins[1]),
                Wire(pins[2], Point(200, pins[2].1)),
                Wire(pins[2], pins[2] + Point(0, 100)),
                Wire(pins[2] + Point(0, 100), Point(200, pins[2].1 + 100)),
            ],
            nodes: vec![
                Node::new(Kind::Input, Point(-200, above.1), "A"),
                Node::new(Kind::Input, Point(-200, pins[1].1), "B"),
                Node::new(Kind::Output, Point(200, pins[2].1), "Y"),
                Node::new(Kind::Output, Point(200, pins[2].1 + 100), "Z"),
                gate,
            ],
            ..Default::default()
        };
        let findings = lint(&circuit);
        assert!(findings.iter().all(|finding| !finding.rule.is_error()));
        let found: Vec<_> = findings
            .iter()
            .map(|finding| (finding.rule, finding.at))
            .collect();
        assert_eq!(
            found,
            [
                (Rule::PinEnteredSideways, pins[0]),
                (Rule::PinEnteredSideways, pins[2]),
                (Rule::JunctionOnPin, pins[2]),
            ]
        );
    }

    #[test]
    fn a_net_that_loops_over_its_own_wire_is_reported() {
        // A branch leaves the trunk backwards and crosses it on the way down.
        let circuit = Circuit {
            nodes: vec![
                Node::new(Kind::Input, Point(-200, 0), "A"),
                Node::new(Kind::Output, Point(200, 0), "Y"),
                Node::new(Kind::Output, Point(200, 100), "Z"),
            ],
            wires: vec![
                Wire(Point(-200, 0), Point(100, 0)),
                Wire(Point(100, 0), Point(200, 0)),
                Wire(Point(100, 0), Point(100, -40)),
                Wire(Point(100, -40), Point(0, -40)),
                Wire(Point(0, -40), Point(0, 100)),
                Wire(Point(0, 100), Point(200, 100)),
            ],
            ..Default::default()
        };
        let found: Vec<_> = lint(&circuit)
            .into_iter()
            .map(|finding| (finding.rule, finding.at))
            .collect();
        assert_eq!(found, [(Rule::NetCrossesItself, Point(0, 0))]);
    }

    fn rules(circuit: &Circuit) -> Vec<Rule> {
        lint(circuit)
            .into_iter()
            .map(|finding| finding.rule)
            .collect()
    }

    #[test]
    fn each_rule_reports_its_defect_and_a_tidy_circuit_reports_none() {
        let gate = Node::new(Kind::And, Point(0, 0), "G");
        let pins: Vec<_> = gate.positioned_pins().map(|(_, at)| at).collect();
        let tidy = Circuit {
            wires: vec![
                Wire(Point(-200, pins[0].1), pins[0]),
                Wire(Point(-200, pins[1].1), pins[1]),
                Wire(pins[2], Point(200, pins[2].1)),
            ],
            nodes: vec![
                Node::new(Kind::Input, Point(-200, pins[0].1), "A"),
                Node::new(Kind::Input, Point(-200, pins[1].1), "B"),
                Node::new(Kind::Output, Point(200, pins[2].1), "Y"),
                gate,
            ],
            ..Default::default()
        };
        assert_eq!(lint(&tidy), []);

        let mut overlapping = tidy.clone();
        overlapping
            .nodes
            .push(Node::new(Kind::And, Point(GRID, 0), "H"));
        assert!(rules(&overlapping).contains(&Rule::BodyOverlap));

        let mut crossing = tidy.clone();
        crossing
            .wires
            .push(Wire(Point(-200, GRID), Point(200, GRID)));
        assert!(rules(&crossing).contains(&Rule::WireThroughBody));

        let mut dangling = tidy.clone();
        dangling.wires.pop();
        dangling.wires.push(Wire(pins[2], Point(100, pins[2].1)));
        // The output it no longer reaches is left open.
        assert_eq!(rules(&dangling), [Rule::DanglingWire, Rule::OpenPin]);

        let mut passing = tidy.clone();
        passing.wires[0] = Wire(Point(-200, pins[0].1), Point(-100, pins[0].1));
        passing
            .wires
            .push(Wire(Point(-100, pins[0].1), Point(-100, 300)));
        passing.wires.push(Wire(Point(-100, 300), Point(-100, 400)));
        passing
            .nodes
            .push(Node::new(Kind::Output, Point(-100, 400), "Tap"));
        passing
            .nodes
            .push(Node::new(Kind::Input, Point(-100, 200), "Stray"));
        assert!(rules(&passing).contains(&Rule::PinOnWire));
    }

    #[test]
    fn a_tunnel_label_over_its_own_wire_is_a_wire_through_a_body() {
        let circuit = Circuit {
            nodes: vec![
                Node::new(Kind::Tunnel, Point(0, 0), "net"),
                Node::new(Kind::Output, Point(200, 0), "Y"),
            ],
            wires: vec![Wire(Point(0, 0), Point(200, 0))],
            ..Default::default()
        };
        assert_eq!(
            rules(&circuit),
            [Rule::WireThroughBody, Rule::PinEnteredSideways]
        );
    }

    #[test]
    fn a_head_on_wire_can_reach_an_inset_select_pin() {
        use logicraft_circuit::examples::Example;

        for example in [Example::Router, Example::Decoder] {
            let circuit = example.circuit();
            let through = lint(&circuit)
                .into_iter()
                .filter(|finding| finding.rule == Rule::WireThroughBody)
                .flat_map(|finding| finding.components)
                .map(|index| circuit.nodes[index].kind)
                .collect::<Vec<_>>();
            assert!(
                through
                    .iter()
                    .all(|kind| !matches!(kind, Kind::Mux | Kind::Demux | Kind::Decoder)),
                "{}: {through:?}",
                example.title()
            );
        }
    }

    #[test]
    fn dense_overlaps_produce_one_stable_finding_per_pair() {
        let size = 32;
        let circuit = Circuit {
            nodes: vec![Node::new(Kind::And, Point(0, 0), "G"); size],
            ..Default::default()
        };
        let findings = lint(&circuit);
        assert_eq!(findings.len(), size * (size - 1) / 2);
        assert!(
            findings
                .iter()
                .all(|finding| finding.rule == Rule::BodyOverlap)
        );
        assert_eq!(findings, lint(&circuit));
    }

    #[test]
    fn diagonal_wires_keep_their_length_without_creating_orthogonal_bends() {
        let diagonal = Wire(Point(-10_000_000, -10_000_000), Point(0, 0));
        assert_eq!(orthogonal_cells(diagonal, GRID).next(), None);
        let circuit = Circuit {
            wires: vec![
                diagonal,
                Wire(Point(0, 0), Point(40, 0)),
                Wire(Point(40, 0), Point(40, 40)),
            ],
            ..Default::default()
        };
        assert_eq!(
            metrics(&circuit),
            Metrics {
                bends: 1,
                crossings: 0,
                wire_length: 20_000_080,
            }
        );
    }

    /// Finding counts for the built-in examples, as a record of how the rules
    /// behave on circuits drawn by hand. Run with `--nocapture` to print them.
    #[test]
    fn built_in_examples_are_linted_without_panicking() {
        for (group, examples) in logicraft_circuit::examples::Example::GROUPS {
            for example in *examples {
                let circuit = example.circuit();
                let mut counts = std::collections::BTreeMap::new();
                for finding in lint(&circuit) {
                    *counts.entry(finding.rule.id()).or_insert(0) += 1;
                }
                println!("{group} / {}: {counts:?}", example.title());
            }
        }
    }
}
