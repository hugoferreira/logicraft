//! Definition edits and extraction shared by the editor and MCP.
use super::{
    Align, Arc, Circuit, Color32, Context, DIM, FontId, Frame, GRID, Key, Kind, Layout, MINT,
    MINT_BG, MUTED, Margin, Module, Node, ORANGE, PathBuf, Point, Region, RichText, Selected,
    TEXT, Tool, Ui, Workbench, egui, section, text,
};
use crate::circuit::{
    Wire,
    topology::{Connectivity, ExpandedCircuit, ROOT_SCOPE},
};
use super::lint;
use crate::circuit::Symbol;
use crate::subcircuit::{MAX_PUBLIC_PORTS, ModuleSetting, component};
use crate::widgets::{hint, warning};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Weak;

/// Retains revision identities while the draft and undo history own the definitions.
pub(super) type DefinitionRevision = (Weak<Module>, Weak<Module>);

#[derive(Default)]
pub(super) struct DialogTextField {
    request_focus: bool,
    composing: bool,
}

impl DialogTextField {
    pub(super) fn focused() -> Self {
        Self {
            request_focus: true,
            composing: false,
        }
    }

    /// Draws a single-line field and reports deliberate Return confirmation.
    /// For E input events, the keyboard check takes O(E) time and O(1) space.
    pub(super) fn show(&mut self, ui: &mut Ui, edit: egui::TextEdit<'_>) -> bool {
        // The text edit must process an entire composition frame without a
        // Return event surrendering focus before the committed text arrives.
        let field = ui.add(edit.return_key(None));
        if std::mem::take(&mut self.request_focus) {
            field.request_focus();
            return false;
        }
        if !field.has_focus() {
            self.composing = false;
            return false;
        }
        let gained_focus = field.gained_focus();
        ui.input_mut(|input| {
            let mut composition_frame = self.composing;
            let mut confirm = false;
            for event in &input.events {
                match event {
                    egui::Event::Ime(egui::ImeEvent::Preedit { text, .. })
                        if !matches!(text.as_str(), "\n" | "\r") =>
                    {
                        self.composing = !text.is_empty();
                        composition_frame |= self.composing;
                    }
                    egui::Event::Ime(egui::ImeEvent::Commit(text))
                        if !matches!(text.as_str(), "\n" | "\r") =>
                    {
                        self.composing = false;
                        composition_frame |= !text.is_empty();
                    }
                    egui::Event::Key {
                        key: Key::Enter,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } if modifiers.matches_logically(egui::Modifiers::NONE) => confirm = true,
                    _ => {}
                }
            }
            input.consume_key(egui::Modifiers::NONE, Key::Enter);
            confirm && !composition_frame && !gained_focus
        })
    }
}

pub(super) struct ExtractionDialog {
    original: Circuit,
    draft: Extraction,
    name: String,
    names: Vec<String>,
    /// Names of the definitions already embedded in the document.
    taken: BTreeSet<String>,
    components: usize,
    wires: usize,
    name_field: DialogTextField,
    error: Option<String>,
}

pub(super) struct DefinitionEdit {
    target: Arc<Module>,
    pub(super) editor: Box<Workbench>,
    instances: usize,
    /// The discard button was clicked with unapplied changes.
    confirm_discard: bool,
    error: Option<String>,
}

/// An embedded definition and how the document uses it.
pub(super) struct DefinitionUse {
    pub(super) module: Arc<Module>,
    /// Instances in the expanded hierarchy.
    pub(super) instances: usize,
    /// No component refers to it, and the document itself keeps it.
    pub(super) removable: bool,
}

/// `count` followed by `noun`, pluralized with an s.
pub(super) fn counted(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

/// `name` cut to `limit` characters, with an ellipsis when it was longer.
pub(super) fn elided(name: &str, limit: usize) -> std::borrow::Cow<'_, str> {
    match name.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", &name[..end]).into(),
        None => name.into(),
    }
}

/// A button for the action that completes a dialog or an edit.
fn primary_button(ui: &mut Ui, enabled: bool, title: &str) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(title).color(MINT)).fill(MINT_BG),
    )
}

#[derive(Clone)]
struct Boundary {
    /// The contacts of each fragment of the net left inside the selection.
    inside: Vec<Vec<Point>>,
    /// The contacts of each fragment left outside it.
    outside: Vec<Vec<Point>>,
    output: bool,
    bidirectional: bool,
    bits: u8,
    name: String,
}

#[derive(Clone)]
pub(super) struct Extraction {
    inner: Circuit,
    outer: Circuit,
    boundary: Vec<Boundary>,
    origin: Point,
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

fn unique_name(names: &mut BTreeSet<String>, base: &str) -> String {
    if names.insert(base.into()) {
        return base.into();
    }
    (2..)
        .find_map(|suffix| {
            let candidate = format!("{base} {suffix}");
            names.insert(candidate.clone()).then_some(candidate)
        })
        .unwrap()
}

fn names_in(circuit: &Circuit) -> Vec<Arc<Module>> {
    fn collect(circuit: &Circuit, found: &mut Vec<Arc<Module>>, seen: &mut HashSet<*const Module>) {
        for module in circuit
            .subcircuits
            .iter()
            .chain(circuit.nodes.iter().filter_map(|node| node.module.as_ref()))
        {
            if module.embedded && seen.insert(Arc::as_ptr(module)) {
                found.push(module.clone());
                collect(&module.circuit, found, seen);
            }
        }
    }
    let mut found = Vec::new();
    collect(circuit, &mut found, &mut HashSet::new());
    found
}

fn placed_definitions(circuit: &Circuit) -> impl Iterator<Item = &Arc<Module>> {
    circuit
        .nodes
        .iter()
        .filter_map(|node| node.module.as_ref())
        .filter(|module| module.embedded)
}

/// The embedded definitions of `circuit` with their instance counts.
///
/// Time O(N) and O(D) auxiliary space, for N components in the document and
/// in each of its D distinct embedded definitions. The component library
/// calls it once per frame while it is visible.
fn definition_usage(circuit: &Circuit) -> Vec<DefinitionUse> {
    fn visit(
        module: &Arc<Module>,
        seen: &mut HashSet<*const Module>,
        order: &mut Vec<Arc<Module>>,
    ) {
        if seen.insert(Arc::as_ptr(module)) {
            for child in placed_definitions(&module.circuit) {
                visit(child, seen, order);
            }
            order.push(module.clone());
        }
    }
    // Children precede their parents in `order`, so the reverse pass has the
    // final count of a definition before it reaches the parts inside it.
    let mut order = Vec::new();
    let mut seen = HashSet::new();
    let mut counts = HashMap::<*const Module, usize>::new();
    for module in placed_definitions(circuit) {
        visit(module, &mut seen, &mut order);
        *counts.entry(Arc::as_ptr(module)).or_default() += 1;
    }
    for parent in order.iter().rev() {
        let instances = counts[&Arc::as_ptr(parent)];
        for child in placed_definitions(&parent.circuit) {
            let count = counts.entry(Arc::as_ptr(child)).or_default();
            *count = count.saturating_add(instances);
        }
    }
    let definitions = names_in(circuit);
    let kept: HashSet<_> = circuit.subcircuits.iter().map(Arc::as_ptr).collect();
    let referenced: HashSet<_> = definitions
        .iter()
        .flat_map(|module| placed_definitions(&module.circuit))
        .map(Arc::as_ptr)
        .collect();
    definitions
        .into_iter()
        .map(|module| {
            let key = Arc::as_ptr(&module);
            let instances = counts.get(&key).copied().unwrap_or(0);
            DefinitionUse {
                removable: instances == 0 && !referenced.contains(&key) && kept.contains(&key),
                instances,
                module,
            }
        })
        .collect()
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
    let shared = |a0: i32, a1: i32, b0: i32, b1: i32| a0.max(a1).min(b0.max(b1)) > a0.min(a1).max(b0.min(b1));
    (a.0.1 == a.1.1 && b.0.1 == b.1.1 && a.0.1 == b.0.1 && shared(a.0.0, a.1.0, b.0.0, b.1.0))
        || (a.0.0 == a.1.0 && b.0.0 == b.1.0 && a.0.0 == b.0.0 && shared(a.0.1, a.1.1, b.0.1, b.1.1))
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
            || legs[index + 1..].iter().any(|&later| overlapping(leg, later))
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
        .flat_map(|leg| circuit.wires.iter().filter(move |&&wire| lint::crossing(leg, wire)))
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

impl Extraction {
    pub(super) fn prepare(circuit: &Circuit, region: &Region) -> Result<Self, String> {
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
            if (inside.is_empty() && outside.len() < 2)
                || (outside.is_empty() && inside.len() < 2)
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
                output: internal && !external,
                bidirectional: internal && external,
                bits: (u64::BITS - original.width_masks[net].leading_zeros()).max(1) as u8,
                name: unique_name(&mut used, known_names.get(&net).unwrap_or(&fallback)),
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

    pub(super) fn names(&self) -> Vec<String> {
        self.boundary.iter().map(|port| port.name.clone()).collect()
    }

    pub(super) fn preview(&self) -> Vec<serde_json::Value> {
        self.boundary.iter().map(|port| serde_json::json!({
            "name": port.name, "bits": port.bits,
            "direction": if port.bidirectional { "inout" } else if port.output { "output" } else { "input" },
        })).collect()
    }

    pub(super) fn finish(
        mut self,
        name: &str,
        names: &[String],
    ) -> Result<(Circuit, usize), String> {
        let name = name.trim();
        if name.is_empty() || name.contains(['/', '\\']) {
            return Err("Give the subcircuit a name without path separators.".into());
        }
        if self.boundary.len() != names.len() {
            return Err("Supply one name per public pin.".into());
        }
        let mut used_names = names_in(&self.outer)
            .into_iter()
            .chain(names_in(&self.inner))
            .map(|module| module.path.to_string_lossy().into_owned())
            .collect();
        let name = unique_name(&mut used_names, name);
        // The extent of the selection, with tunnel labels and bodies.
        let mut extent = contacts(&self.inner)
            .into_iter()
            .map(|at| (at, at))
            .chain(
                self.inner
                    .nodes
                    .iter()
                    .filter_map(lint::body)
                    .map(|body| (body.min, body.max)),
            )
            .peekable();
        let (mut low, mut high) = *extent.peek().unwrap_or(&(self.origin, self.origin));
        for (min, max) in extent {
            low = Point(low.0.min(min.0), low.1.min(min.1));
            high = Point(high.0.max(max.0), high.1.max(max.1));
        }
        let mut tunnels: BTreeSet<_> = self
            .inner
            .nodes
            .iter()
            .chain(&self.outer.nodes)
            .filter(|node| node.kind == Kind::Tunnel)
            .map(|node| node.label.clone())
            .collect();
        // Inputs stand in a column left of the selection and outputs right of
        // it. Each terminal is level with a pin it joins that faces its
        // column, so the wire between them is straight, and moves down only
        // to keep the pitch. The channel beside the column leaves tracks for
        // the other routes.
        let exits = lint::pin_exits(&self.inner);
        let level: Vec<i32> = self
            .boundary
            .iter()
            .map(|port| {
                let facing = Point(if port.output { 1 } else { -1 }, 0);
                let mut joined = port.inside.iter().flatten();
                joined
                    .clone()
                    .find(|at| exits.get(at) == Some(&facing))
                    .or_else(|| joined.next())
                    .map_or((low.1 + high.1) / 2, |at| at.1)
            })
            .collect();
        let mut rows = vec![0; self.boundary.len()];
        for output in [false, true] {
            let mut column: Vec<_> = (0..rows.len())
                .filter(|&index| self.boundary[index].output == output)
                .collect();
            column.sort_by_key(|&index| (level[index], index));
            let mut next = i32::MIN;
            for index in column {
                rows[index] = snap(level[index]).max(next);
                next = rows[index] + TERMINAL_PITCH;
            }
        }
        // Every terminal is in place before any is wired, so a route cannot
        // run over the pin of a terminal that is added after it.
        let mut terminals = Vec::new();
        for (i, (port, label)) in self.boundary.iter().zip(names).enumerate() {
            let channel = TERMINAL_CHANNEL
                + GRID
                    * self
                        .boundary
                        .iter()
                        .filter(|other| other.output == port.output)
                        .count() as i32;
            let at = Point(
                if port.output {
                    snap(high.0) + channel
                } else {
                    snap(low.0) - channel
                },
                rows[i],
            );
            if !on_circuit_grid(at) {
                return Err(
                    "There is no room for the inferred pins in the schematic coordinate range."
                        .into(),
                );
            }
            let mut terminal = Node::new(
                if port.output {
                    Kind::Output
                } else {
                    Kind::Input
                },
                at,
                label.trim(),
            );
            terminal.module_setting = Some(Arc::new(ModuleSetting::Port(i as u64 + 1)));
            terminal.bits = port.bits;
            if port.bidirectional {
                terminal.bidirectional = Some(true);
                terminal.three_state = true;
                terminal.high_z = true;
            }
            let tunnel = unique_name(&mut tunnels, label.trim());
            self.inner.nodes.push(terminal);
            terminals.push((at, tunnel));
        }
        for (port, (at, tunnel)) in self.boundary.iter().zip(&terminals) {
            let mut targets = vec![*at];
            for points in &port.inside {
                attach(&mut self.inner, points, &mut targets, tunnel);
            }
        }
        let labels: Vec<_> = terminals.into_iter().map(|(_, tunnel)| tunnel).collect();
        self.inner.symbol.explicit_ports = true;
        // Wide enough for the longest pin name on each side.
        let longest = |output: bool| {
            self.boundary
                .iter()
                .zip(names)
                .filter(|(port, _)| port.output == output)
                .map(|(_, name)| name.trim().chars().count())
                .max()
                .unwrap_or(0)
        };
        let width = ((longest(false) + longest(true)) * PIN_NAME_ADVANCE + 2 * GRID as usize)
            .div_ceil(GRID as usize);
        self.inner.symbol.width = (width as u16).clamp(Symbol::DEFAULT_WIDTH, BLOCK_WIDTH_LIMIT);
        let mut module = Module::from_circuit(PathBuf::from(&name), self.inner)?;
        module.embedded = true;
        let module = Arc::new(module);
        let occupied = contacts(&self.outer);
        let bodies: Vec<_> = self.outer.nodes.iter().filter_map(lint::body).collect();
        let mut block = component(module.clone(), Point(0, 0));
        // Centre the block on the selection, then take the nearest position
        // where it covers no body and no wire and its pins touch nothing.
        let size = lint::body(&block).map_or(Point(0, 0), |body| body.max - body.min);
        let centre = Point(
            snap((low.0 + high.0 - size.0) / 2),
            snap((low.1 + high.1 - size.1) / 2),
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
                        && !self.outer.wires.iter().any(|wire| wire.contains(at))
                };
                on_circuit_grid(position)
                    && block.positioned_pins().all(|(_, at)| {
                        let front = Point(if at.0 < centre { -GRID } else { GRID }, 0);
                        free(at) && free(at + front)
                    })
                    && !bodies.iter().any(|other| other.intersects(body.grow(GRID / 2)))
                    && !self
                        .outer
                        .wires
                        .iter()
                        .any(|wire| body.grow(GRID / 2).blocks(wire.0, wire.1))
            })
            .ok_or("There is no room near the selection for the block.")?;
        block.pos = position;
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

impl Workbench {
    pub(super) fn embedded_modules(&self) -> Vec<Arc<Module>> {
        names_in(&self.circuit)
    }

    pub(super) fn definition_usage(&self) -> Vec<DefinitionUse> {
        definition_usage(&self.circuit)
    }

    /// Instances of `target` in the expanded hierarchy of the document.
    pub(super) fn definition_instances(&self, target: &Arc<Module>) -> usize {
        instance_count(&self.circuit, target, &mut HashMap::new())
    }

    /// Drop a definition that no component uses from the document.
    pub(super) fn remove_unused_definition(&mut self, target: &Arc<Module>) -> Result<(), String> {
        let removable = self
            .definition_usage()
            .iter()
            .any(|usage| usage.removable && Arc::ptr_eq(&usage.module, target));
        if !removable {
            return Err(if self.definition_instances(target) > 0 {
                format!(
                    "{} is still in use. Remove its instances first.",
                    target.path.display()
                )
            } else {
                format!(
                    "Another definition in this document contains {}.",
                    target.path.display()
                )
            });
        }
        if self
            .placing_module
            .as_ref()
            .is_some_and(|module| Arc::ptr_eq(module, target))
        {
            self.change_tool(Tool::Select);
        }
        self.edit(|circuit| {
            circuit
                .subcircuits
                .retain(|module| !Arc::ptr_eq(module, target));
        });
        Ok(())
    }

    pub(super) fn embedded_module(&self, name: &str) -> Result<Arc<Module>, String> {
        let mut matches = self
            .embedded_modules()
            .into_iter()
            .filter(|module| module.path.to_string_lossy() == name);
        let module = matches
            .next()
            .ok_or_else(|| format!("No embedded subcircuit named {name}."))?;
        if matches.next().is_some() {
            return Err(format!(
                "Several definitions are named {name}. Save and reopen to assign distinct names."
            ));
        }
        Ok(module)
    }

    pub(super) fn open_definition_editor(
        &mut self,
        ctx: &Context,
        target: Arc<Module>,
    ) -> Result<(), String> {
        let instances = instance_count(&self.circuit, &target, &mut HashMap::new());
        if !target.embedded
            || (instances == 0
                && !self
                    .embedded_modules()
                    .iter()
                    .any(|module| Arc::ptr_eq(module, &target)))
        {
            return Err("Edit a definition embedded in this document. Use Make unique to copy a file-backed definition here.".into());
        }
        let mut circuit = target.circuit.clone();
        let mut id = circuit
            .nodes
            .iter()
            .filter_map(|node| node.port_id().or_else(|| node.parameter_id()))
            .max()
            .unwrap_or(0);
        if !circuit.symbol.explicit_ports {
            for port in &target.ports {
                let node = &mut circuit.nodes[port.node];
                if node.port_id().is_none() {
                    let port_id = port.id.unwrap();
                    id = id.max(port_id);
                    node.module_setting = Some(Arc::new(ModuleSetting::Port(port_id)));
                }
            }
            circuit.symbol.explicit_ports = true;
        }
        self.release_control();
        self.release_keyboard();
        // A definition being placed would be the revision this edit replaces.
        self.change_tool(Tool::Select);
        let mut editor = Box::new(Self::headless(ctx, None));
        editor.load(circuit, target.path.to_string_lossy().into_owned(), None);
        editor.panels.thick_bus_wires = self.panels.thick_bus_wires;
        editor.panels.show_bus_widths = self.panels.show_bus_widths;
        editor.editing_definition = true;
        editor.last_definition_id = id;
        self.definition_edit = Some(DefinitionEdit {
            target,
            editor,
            instances,
            confirm_discard: false,
            error: None,
        });
        Ok(())
    }

    /// The editor whose canvas is drawn: the deepest open definition edit,
    /// or the workbench itself.
    pub(super) fn innermost_editor(&mut self) -> &mut Self {
        match self.definition_edit {
            Some(ref mut edit) => edit.editor.innermost_editor(),
            None => self,
        }
    }

    pub(super) fn close_definition_editor(&mut self, apply: bool) -> Result<(), String> {
        let Some(edit) = self.definition_edit.as_mut() else {
            return Err("No subcircuit definition is open for editing.".into());
        };
        if edit.editor.definition_edit.is_some() {
            return edit.editor.close_definition_editor(apply);
        }
        if apply && edit.editor.dirty() {
            let target = edit.target.clone();
            let draft = edit.editor.circuit.clone();
            let nested = edit.editor.definition_revisions.clone();
            self.publish_definition(&target, draft, nested)?;
        }
        self.definition_edit = None;
        Ok(())
    }

    fn publish_definition(
        &mut self,
        target: &Arc<Module>,
        mut draft: Circuit,
        nested: Vec<DefinitionRevision>,
    ) -> Result<(), String> {
        if draft.symbol.layout == crate::circuit::SymbolLayout::Custom {
            for port in &target.ports {
                let Some(id) = port.id else { continue };
                if let Some(node) = draft.nodes.iter().find(|node| node.port_id() == Some(id))
                    && node.label != port.name
                    && !draft.symbol.custom_pins.contains_key(&node.label)
                    && let Some(offset) = draft.symbol.custom_pins.remove(&port.name)
                {
                    draft.symbol.custom_pins.insert(node.label.clone(), offset);
                }
            }
        }
        let mut module = Module::from_circuit(target.path.clone(), draft)?;
        if !module.supported_layout || module.generic {
            return Err("The definition needs a usable symbol and pin layout.".into());
        }
        module.embedded = true;
        let mut changes = DefinitionChanges::from_draft(target, Arc::new(module), nested);
        let mut circuit = self.circuit.clone();
        changes.apply(&mut circuit)?;
        if !changes.applied_edit {
            return Err("The original definition is no longer in this document.".into());
        }
        self.edit(|parent| *parent = circuit);
        self.property = None;
        if self.editing_definition {
            // The enclosing draft may be undone partway before it is applied.
            // Keep the individual transitions, including rebuilt definitions.
            self.definition_revisions.extend(
                changes
                    .replacements
                    .into_values()
                    .map(|(old, new)| (old, Arc::downgrade(&new))),
            );
        }
        Ok(())
    }

    pub(super) fn make_definition_unique(&mut self, index: usize) -> Result<(), String> {
        let mut instance = self.circuit.nodes[index].clone();
        let source = instance
            .module
            .as_ref()
            .filter(|module| !module.built_in)
            .ok_or("Select a user subcircuit to make unique.")?;
        let mut names = self
            .embedded_modules()
            .iter()
            .map(|module| module.path.to_string_lossy().into_owned())
            .collect();
        let stem = source
            .path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("Subcircuit");
        let name = unique_name(&mut names, &format!("{stem} copy"));
        let mut definition = (**source).clone();
        definition.path = PathBuf::from(&name);
        definition.embedded = true;
        instance.original_id = name.clone();
        let definition = Arc::new(definition);
        instance.module = Some(definition.clone());
        self.edit(|circuit| {
            circuit.set_node(index, instance);
            circuit.subcircuits.push(definition);
        });
        self.notice = Some(format!(
            "This instance now has its own definition, {name}."
        ));
        Ok(())
    }

    pub(super) fn author_module_setting(&mut self, ui: &mut Ui, node: &mut Node) {
        let kind = if self.editing_definition
            && matches!(node.kind, Kind::Input | Kind::Output | Kind::Clock)
        {
            ModuleSetting::Port as fn(u64) -> ModuleSetting
        } else if node.kind == Kind::Constant {
            ModuleSetting::Parameter as fn(u64) -> ModuleSetting
        } else {
            return;
        };
        let title = if node.kind == Kind::Constant {
            "Expose value as parameter"
        } else {
            "Public pin"
        };
        let mut checked = node.module_setting.is_some();
        if ui.checkbox(&mut checked, title).changed() {
            if checked {
                let latest = self
                    .circuit
                    .nodes
                    .iter()
                    .filter_map(|node| node.port_id().or_else(|| node.parameter_id()))
                    .max()
                    .unwrap_or(0);
                if let Some(next) = latest.max(self.last_definition_id).checked_add(1) {
                    self.last_definition_id = next;
                    node.module_setting = Some(Arc::new(kind(next)));
                }
            } else {
                node.module_setting = None;
            }
        }
    }

    pub(super) fn draw_definition_editor(&mut self, ui: &mut Ui) {
        let mut trail = vec![self.title.clone()];
        self.draw_definition_level(ui, &mut trail);
    }

    /// Draw the innermost open definition under a bar that names the
    /// documents it is nested in. `trail` holds the titles above this level.
    fn draw_definition_level(&mut self, ui: &mut Ui, trail: &mut Vec<String>) {
        let Some(edit) = self.definition_edit.as_mut() else {
            return;
        };
        if edit.editor.definition_edit.is_some() {
            trail.push(edit.editor.title.clone());
            edit.editor.draw_definition_level(ui, trail);
            return;
        }
        let ctx = ui.ctx().clone();
        if edit.error.is_some() && ctx.input(|input| input.pointer.any_click()) {
            edit.error = None;
        }
        if ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            edit.error =
                Some("Apply or discard this definition edit before closing the window.".into());
        }
        let changed = edit.editor.dirty();
        if !changed {
            edit.confirm_discard = false;
        }
        // Inside another definition edit the count covers that definition.
        let scope = if trail.len() > 1 {
            format!(" in {}", elided(trail.last().unwrap(), 24))
        } else {
            String::new()
        };
        let usage = match edit.instances {
            0 => "not placed in this circuit".to_owned(),
            1 => format!("used by 1 instance{scope}"),
            count => format!("shared by {count} instances{scope}"),
        };
        let apply = if edit.instances > 1 {
            format!("Apply to {} instances", edit.instances)
        } else {
            "Apply".to_owned()
        };
        let mut close = None;
        egui::Panel::top("definition edit")
            .resizable(false)
            .frame(
                Frame::NONE
                    .fill(MINT_BG)
                    .inner_margin(Margin::symmetric(13, 6)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    // The buttons are laid out first, so a long path is cut
                    // short and never pushes them out of the bar.
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if edit.confirm_discard {
                            if ui.button("Keep editing").clicked() {
                                edit.confirm_discard = false;
                            }
                            if ui.button("Discard changes").clicked() {
                                close = Some(false);
                            }
                            text(ui, "Discard the changes?", 12.0, ORANGE);
                        } else if changed {
                            if primary_button(ui, true, &apply)
                                .on_hover_text(
                                    "Update every instance of this definition in one undo step.",
                                )
                                .clicked()
                            {
                                close = Some(true);
                            }
                            if ui.button("Discard…").clicked() {
                                edit.confirm_discard = true;
                            }
                        } else {
                            if ui.button("Close").clicked() {
                                close = Some(false);
                            }
                            text(ui, "No changes", 12.0, MUTED);
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let mut path = egui::text::LayoutJob::default();
                            let mut add = |value: &str, size: f32, color: Color32| {
                                path.append(
                                    value,
                                    0.0,
                                    egui::TextFormat::simple(FontId::proportional(size), color),
                                );
                            };
                            for ancestor in trail.iter() {
                                add(&elided(ancestor, 24), 13.0, MUTED);
                                add("  ›  ", 13.0, DIM);
                            }
                            add(&elided(&edit.editor.title, 40), 13.0, TEXT);
                            add(&format!("    Editing definition · {usage}"), 12.0, MUTED);
                            ui.add(egui::Label::new(path).truncate());
                        });
                    });
                });
                if let Some(error) = &edit.error {
                    warning(ui, error);
                }
            });
        if let Some(apply) = close {
            match self.close_definition_editor(apply) {
                Ok(()) if self.definition_edit.is_none() => {
                    ctx.request_repaint();
                    return;
                }
                Ok(()) => {}
                Err(error) => {
                    let edit = self.definition_edit.as_mut().unwrap();
                    edit.error = Some(error);
                    edit.confirm_discard = false;
                }
            }
        }
        self.definition_edit.as_mut().unwrap().editor.draw(ui);
    }

    pub(super) fn start_extraction(&mut self) {
        let region = self.selection();
        match Extraction::prepare(&self.circuit, &region) {
            Ok(draft) => {
                let taken: BTreeSet<_> = self
                    .embedded_modules()
                    .iter()
                    .map(|module| module.path.to_string_lossy().into_owned())
                    .collect();
                self.extraction = Some(ExtractionDialog {
                    original: self.circuit.clone(),
                    names: draft.names(),
                    draft,
                    name: unique_name(&mut taken.clone(), "Subcircuit"),
                    taken,
                    components: region.nodes.len(),
                    wires: region.wires.len(),
                    name_field: DialogTextField::focused(),
                    error: None,
                })
            }
            Err(message) => self.notice = Some(message),
        }
    }

    pub(super) fn publish_extraction(&mut self, circuit: Circuit, index: usize) {
        self.edit(|parent| *parent = circuit);
        self.change_tool(Tool::Select);
        self.select(Some(Selected::Node(index)));
    }

    pub(super) fn extraction_dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.extraction.take() else {
            return;
        };
        let mut create = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::new("extract subcircuit")).show(ctx, |ui| {
            ui.set_width(388.0);
            ui.heading("Create subcircuit");
            text(
                ui,
                format!(
                    "{} and {} become one reusable block.",
                    counted(dialog.components, "component"),
                    counted(dialog.wires, "wire segment"),
                ),
                12.0,
                MUTED,
            );
            ui.add_space(6.0);
            section(ui, "NAME");
            let confirmed = dialog.name_field.show(
                ui,
                egui::TextEdit::singleline(&mut dialog.name)
                    .hint_text("Name of the block")
                    .desired_width(f32::INFINITY),
            );
            let name = dialog.name.trim();
            if dialog.taken.contains(name) {
                hint(
                    ui,
                    format!(
                        "{name} is already in this document. The block will be named {}.",
                        unique_name(&mut dialog.taken.clone(), name)
                    ),
                );
            }
            ui.add_space(6.0);
            section(ui, "PUBLIC PINS");
            if dialog.names.is_empty() {
                text(
                    ui,
                    "No connection crosses the selection, so the block has no pins.",
                    12.0,
                    MUTED,
                );
            }
            egui::ScrollArea::vertical()
                .max_height(280.0)
                .show(ui, |ui| {
                    for (port, name) in dialog.draft.boundary.iter().zip(&mut dialog.names) {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(name).desired_width(210.0));
                            let direction = if port.bidirectional {
                                "In/out"
                            } else if port.output {
                                "Output"
                            } else {
                                "Input"
                            };
                            let width = counted(usize::from(port.bits), "bit");
                            text(ui, format!("{direction} · {width}"), 12.0, MUTED);
                        });
                    }
                });
            let issue = dialog.issue();
            if let Some(problem) = issue.as_ref().or(dialog.error.as_ref()) {
                ui.add_space(2.0);
                warning(ui, problem);
            }
            ui.add_space(6.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                create = primary_button(ui, issue.is_none(), "Create subcircuit").clicked()
                    || (issue.is_none() && confirmed);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if create && !cancel {
            if dialog.original != self.circuit {
                self.notice = Some("The circuit changed. Select the region again.".into());
                return;
            }
            // Keep the editable preview open if validation fails.
            match dialog.draft.clone().finish(&dialog.name, &dialog.names) {
                Ok((circuit, index)) => {
                    self.publish_extraction(circuit, index);
                    return;
                }
                Err(error) => dialog.error = Some(error),
            }
        }
        if !cancel && !response.should_close() {
            self.extraction = Some(dialog);
        }
    }
}

impl ExtractionDialog {
    /// What keeps the current names from making a definition.
    fn issue(&self) -> Option<String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Some("Name the subcircuit.".into());
        }
        if name.contains(['/', '\\']) {
            return Some("The name cannot contain / or \\.".into());
        }
        let mut seen = BTreeSet::new();
        for pin in &self.names {
            let pin = pin.trim();
            if pin.is_empty() {
                return Some("Name every pin.".into());
            }
            if !seen.insert(pin) {
                return Some(format!("Two pins are named {pin}. Give each pin its own name."));
            }
        }
        None
    }
}

/// Instances of `target` in the expanded hierarchy of `circuit`.
///
/// Time O(N) and O(D) auxiliary space, for N components in `circuit` and in
/// each of its D distinct embedded definitions. `cache` holds the count
/// inside each definition already visited. The Inspector calls it once per
/// frame while a user subcircuit is selected.
fn instance_count(
    circuit: &Circuit,
    target: &Arc<Module>,
    cache: &mut HashMap<*const Module, usize>,
) -> usize {
    circuit
        .nodes
        .iter()
        .filter_map(|node| node.module.as_ref())
        .filter(|module| module.embedded)
        .fold(0usize, |total, module| {
            let key = Arc::as_ptr(module);
            let count = if Arc::ptr_eq(module, target) {
                1
            } else if let Some(&count) = cache.get(&key) {
                count
            } else {
                let count = instance_count(&module.circuit, target, cache);
                cache.insert(key, count);
                count
            };
            total.saturating_add(count)
        })
}

struct DefinitionChanges {
    edited: *const Module,
    applied_edit: bool,
    replacements: HashMap<*const Module, (Weak<Module>, Arc<Module>)>,
    unchanged: HashSet<*const Module>,
}

impl DefinitionChanges {
    // For H recorded transitions and N components and library references in
    // the draft's distinct definitions, this takes expected O(N + H) time
    // and O(D + H) space for D reachable definitions, including traversal.
    fn from_draft(
        target: &Arc<Module>,
        revision: Arc<Module>,
        nested: Vec<DefinitionRevision>,
    ) -> Self {
        let used: HashMap<_, _> = names_in(&revision.circuit)
            .into_iter()
            .map(|module| (Arc::as_ptr(&module), module))
            .collect();
        let mut replacements: HashMap<_, (_, Arc<Module>)> = HashMap::new();
        // Work back from the revisions that still appear in the draft. This
        // also follows a chain of edits back to the module in the parent.
        for (old, new) in nested.into_iter().rev() {
            let old_key = old.as_ptr();
            if used.contains_key(&old_key) || replacements.contains_key(&old_key) {
                continue;
            }
            let new_key = new.as_ptr();
            let destination = used
                .get(&new_key)
                .or_else(|| replacements.get(&new_key).map(|(_, latest)| latest))
                .cloned();
            if let Some(destination) = destination {
                replacements.insert(old_key, (old, destination));
            }
        }
        let edited = Arc::as_ptr(target);
        replacements.insert(edited, (Arc::downgrade(target), revision));
        Self {
            edited,
            applied_edit: false,
            replacements,
            unchanged: HashSet::new(),
        }
    }

    fn revise(&mut self, module: &Arc<Module>) -> Result<Option<Arc<Module>>, String> {
        if !module.embedded {
            return Ok(None);
        }
        let key = Arc::as_ptr(module);
        if let Some((_, replacement)) = self.replacements.get(&key) {
            self.applied_edit |= key == self.edited;
            return Ok(Some(replacement.clone()));
        }
        if self.unchanged.contains(&key) {
            return Ok(None);
        }
        let mut revised = (**module).clone();
        if self.apply(&mut revised.circuit)? {
            let revised = Arc::new(revised);
            self.replacements
                .insert(key, (Arc::downgrade(module), revised.clone()));
            Ok(Some(revised))
        } else {
            self.unchanged.insert(key);
            Ok(None)
        }
    }

    // Visits each distinct embedded definition once. For N component and
    // library references and W wires in them, this takes expected O(N + W)
    // time plus pin validation and updates, and O(D) memo slots for D definitions.
    // Rebuilt definitions also retain copies of their circuit data.
    fn apply(&mut self, circuit: &mut Circuit) -> Result<bool, String> {
        let mut changed = false;
        for module in &mut circuit.subcircuits {
            if let Some(updated) = self.revise(module)? {
                *module = updated;
                changed = true;
            }
        }
        for index in 0..circuit.nodes.len() {
            let Some(module) = circuit.nodes[index].module.as_ref() else {
                continue;
            };
            if let Some(module) = self.revise(module)? {
                let mut node = circuit.nodes[index].clone();
                if let Some(values) = node.parameter_overrides() {
                    module.validate_overrides(values)?;
                }
                node.module = Some(module);
                check_pin_changes(circuit, index, &node)?;
                circuit.set_node(index, node);
                changed = true;
            }
        }
        Ok(changed)
    }
}

fn check_pin_changes(circuit: &Circuit, index: usize, revision: &Node) -> Result<(), String> {
    let old = &circuit.nodes[index];
    let old_module = old.module.as_ref().unwrap();
    let new_module = revision.module.as_ref().unwrap();
    let touches = |at| {
        circuit
            .nodes
            .iter()
            .enumerate()
            .any(|(i, node)| i != index && node.positioned_pins().any(|(_, point)| point == at))
    };
    for (pin, at) in old.positioned_pins() {
        let Some(port) = pin
            .channel
            .and_then(|channel| old_module.ports.get(usize::from(channel)))
        else {
            continue;
        };
        let matched = revision.positioned_pins().find_map(|(other, to)| {
            let other = new_module.ports.get(usize::from(other.channel?))?;
            port.matches(other).then_some((other, to))
        });
        if matched.is_some_and(|(other, to)| {
            (other.bits, other.output, other.bidirectional, to)
                == (port.bits, port.output, port.bidirectional, at)
        }) {
            continue;
        }
        let touching = touches(at);
        let wired = circuit
            .wires
            .iter()
            .any(|wire| wire.0 == at || wire.1 == at);
        let compatible = matched.is_some_and(|(other, _)| {
            (other.bits, other.output, other.bidirectional)
                == (port.bits, port.output, port.bidirectional)
        });
        if touching || (wired && !compatible) {
            return Err(format!(
                "Disconnect {} on {} before changing that pin.",
                port.name,
                old.display_label()
            ));
        }
        if let Some((_, to)) = matched
            && to != at
            && (touches(to)
                || (circuit.wires.iter().any(|wire| wire.contains(to))
                    && !old.positioned_pins().any(|(_, point)| point == to)))
        {
            return Err(format!(
                "Pin {} on {} would touch another connection.",
                port.name,
                old.display_label()
            ));
        }
    }
    for (pin, at) in revision.positioned_pins() {
        if let Some(port) = pin
            .channel
            .and_then(|channel| new_module.ports.get(usize::from(channel)))
            && !old_module
                .ports
                .iter()
                .any(|previous| previous.matches(port))
            && (touches(at) || circuit.wires.iter().any(|wire| wire.contains(at)))
        {
            return Err(format!(
                "New pin {} on {} would touch an existing connection.",
                port.name,
                old.display_label()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        circuit::Signal,
        format::CircuitDocument as _,
        sim::{Kernel, Simulator},
    };

    #[test]
    fn extraction_preserves_tunnel_nets_and_the_external_truth_table() {
        let nodes = vec![
            Node::new(Kind::Input, Point(-140, 0), "A"),
            Node::new(Kind::Output, Point(180, 0), "Y"),
            Node::new(Kind::Tunnel, Point(-100, 0), "link"),
            Node::new(Kind::Tunnel, Point(-40, 0), "link"),
            Node::new(Kind::Not, Point(20, 0), "Invert"),
        ];
        let [input, output] = nodes[4]
            .positioned_pins()
            .map(|(_, at)| at)
            .collect::<Vec<_>>()[..]
        else {
            panic!("expected two inverter pins");
        };
        let original = Circuit {
            nodes,
            wires: vec![
                Wire(Point(-140, 0), Point(-100, 0)),
                Wire(Point(-40, 0), input),
                Wire(output, Point(180, 0)),
            ],
            ..Default::default()
        };
        let selected = Region {
            nodes: vec![3, 4],
            wires: vec![1],
        };
        let draft = Extraction::prepare(&original, &selected).unwrap();
        assert_eq!(draft.boundary.len(), 2);
        let names = draft.names();
        let (extracted, block) = draft.finish("Inverter", &names).unwrap();
        let round_trip = Circuit::from_json(&extracted.to_json()).unwrap();
        assert_eq!(
            round_trip.nodes[block].module.as_ref().unwrap().ports.len(),
            2
        );
        for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
            let mut before = Simulator::with_kernel(&original, kernel);
            let mut after = Simulator::with_kernel(&round_trip, kernel);
            for value in [0, 1, 0] {
                let signal = Signal::Bits(value, 1);
                before.set_source(0, signal);
                after.set_source(0, signal);
                before.settle();
                after.settle();
                assert_eq!(
                    before.read_node(1, &original.nodes[1]),
                    Signal::Bits(1 - value, 1)
                );
                assert_eq!(
                    after.read_node(1, &round_trip.nodes[1]),
                    Signal::Bits(1 - value, 1),
                    "{kernel:?}"
                );
            }
        }
    }

    #[test]
    fn shared_definition_edits_keep_wiring_and_per_instance_values() {
        let mut value = Node::new(Kind::Constant, Point(0, 0), "Level");
        value.bits = 8;
        value.initial = 1;
        value.module_setting = Some(Arc::new(ModuleSetting::Parameter(1)));
        let mut pin = Node::new(Kind::Output, Point(80, 0), "Q");
        pin.bits = 8;
        let output = value.positioned_pins().next().unwrap().1;
        let definition = Circuit {
            wires: vec![Wire(output, pin.pos)],
            nodes: vec![value, pin],
            ..Default::default()
        };
        let mut definition = Module::from_circuit("Source".into(), definition).unwrap();
        definition.embedded = true;
        let definition = Arc::new(definition);
        let mut first = component(definition.clone(), Point(0, 0));
        first.module_setting = Some(Arc::new(ModuleSetting::Overrides([(1, 7)].into())));
        let second = component(definition.clone(), Point(0, 160));
        let mut root = Circuit::default();
        let mut outputs = Vec::new();
        for instance in [&first, &second] {
            let at = instance.positioned_pins().next().unwrap().1;
            let mut probe = Node::new(Kind::Output, at + Point(100, 0), "Probe");
            probe.bits = 8;
            root.wires.push(Wire(at, probe.pos));
            outputs.push(probe);
        }
        root.nodes = vec![first, second];
        root.nodes.extend(outputs);
        let ctx = Context::default();
        let mut workbench = Workbench::headless(&ctx, None);
        workbench.load(root.clone(), "Top".into(), None);
        workbench.open_definition_editor(&ctx, definition).unwrap();
        let editor = &mut workbench.definition_edit.as_mut().unwrap().editor;
        let mut value = editor.circuit.nodes[0].clone();
        value.initial = 4;
        editor.edit_node(0, value);
        let mut pin = editor.circuit.nodes[1].clone();
        pin.label = "Renamed".into();
        editor.edit_node(1, pin);
        workbench.close_definition_editor(true).unwrap();
        assert_eq!(root.wires, workbench.circuit.wires);
        let revised = workbench.circuit.nodes[0].module.as_ref().unwrap();
        assert!(Arc::ptr_eq(
            revised,
            workbench.circuit.nodes[1].module.as_ref().unwrap()
        ));
        assert_eq!(revised.ports[0].name, "Renamed");
        let round_trip = Circuit::from_json(&workbench.circuit.to_json()).unwrap();
        for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
            let mut sim = Simulator::with_kernel(&round_trip, kernel);
            sim.settle();
            assert_eq!(sim.read_node(2, &round_trip.nodes[2]), Signal::Bits(7, 8));
            assert_eq!(sim.read_node(3, &round_trip.nodes[3]), Signal::Bits(4, 8));
        }
        workbench.undo(false);
        assert_eq!(workbench.circuit, root);
        workbench.undo(true);
        workbench.make_definition_unique(1).unwrap();
        let round_trip = Circuit::from_json(&workbench.circuit.to_json()).unwrap();
        assert_ne!(
            round_trip.nodes[0].module.as_ref().unwrap().path,
            round_trip.nodes[1].module.as_ref().unwrap().path
        );
    }

    /// A definition with one eight-bit output and no inputs.
    fn source(name: &str, parts: Vec<Node>) -> Arc<Module> {
        let mut value = Node::new(Kind::Constant, Point(0, 0), "Level");
        value.bits = 8;
        let mut pin = Node::new(Kind::Output, Point(80, 0), "Q");
        pin.bits = 8;
        let output = value.positioned_pins().next().unwrap().1;
        let mut nodes = vec![value, pin];
        nodes.extend(parts);
        let circuit = Circuit {
            wires: vec![Wire(output, Point(80, 0))],
            nodes,
            ..Default::default()
        };
        let mut module = Module::from_circuit(name.into(), circuit).unwrap();
        module.embedded = true;
        Arc::new(module)
    }

    /// Two `Mid` blocks that each hold two `Leaf` blocks, and an unplaced
    /// `Spare` definition.
    fn nested_document() -> (Circuit, [Arc<Module>; 3]) {
        let leaf = source("Leaf", Vec::new());
        let mid = source(
            "Mid",
            vec![
                component(leaf.clone(), Point(0, 200)),
                component(leaf.clone(), Point(0, 400)),
            ],
        );
        let spare = source("Spare", Vec::new());
        let root = Circuit {
            nodes: vec![
                component(mid.clone(), Point(0, 0)),
                component(mid.clone(), Point(0, 200)),
            ],
            subcircuits: vec![spare.clone()],
            ..Default::default()
        };
        (root, [leaf, mid, spare])
    }

    #[test]
    fn nested_definition_bar_keeps_its_actions_visible_with_long_titles() {
        let leaf = source("Leaf definition ".repeat(7).trim_end(), Vec::new());
        let middle = source(
            "Middle definition ".repeat(7).trim_end(),
            vec![
                component(leaf.clone(), Point(0, 200)),
                component(leaf.clone(), Point(0, 400)),
            ],
        );
        let outer = source(
            "Outer definition ".repeat(7).trim_end(),
            vec![component(middle.clone(), Point(0, 200))],
        );
        let ctx = Context::default();
        let mut workbench = Workbench::headless(&ctx, None);
        workbench.load(
            Circuit {
                nodes: vec![component(outer.clone(), Point(0, 0))],
                ..Default::default()
            },
            "Top-level document ".repeat(7).trim_end().into(),
            None,
        );
        for definition in [outer, middle.clone(), leaf.clone()] {
            workbench
                .innermost_editor()
                .open_definition_editor(&ctx, definition)
                .unwrap();
        }

        let frame = |workbench: &mut Workbench, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(480.0, 480.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| workbench.draw(ui),
            );
            output.textures_delta.clear();
            output
        };
        let label = |output: &egui::FullOutput, caption: &str| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == caption => {
                    let bounds = text.visual_bounding_rect();
                    assert!(
                        shape.clip_rect.contains_rect(bounds),
                        "{caption} is clipped"
                    );
                    Some(bounds.center())
                }
                _ => None,
            })
        };
        let click = |workbench: &mut Workbench, output: &egui::FullOutput, caption| {
            let pos = label(output, caption).unwrap_or_else(|| panic!("missing {caption}"));
            for pressed in [true, false] {
                frame(
                    workbench,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            frame(workbench, vec![])
        };

        frame(&mut workbench, vec![]);
        let clean = frame(&mut workbench, vec![]);
        assert!(label(&clean, "No changes").is_some());
        assert!(label(&clean, "Close").is_some());
        workbench.innermost_editor().edit(|circuit| {
            circuit.nodes[0].label = "Changed level".into();
        });

        let changed = frame(&mut workbench, vec![]);
        assert!(label(&changed, "Apply to 2 instances").is_some());
        let confirm = click(&mut workbench, &changed, "Discard…");
        assert!(label(&confirm, "Discard the changes?").is_some());
        assert!(label(&confirm, "Discard changes").is_some());
        let changed = click(&mut workbench, &confirm, "Keep editing");
        assert!(workbench.innermost_editor().dirty());
        click(&mut workbench, &changed, "Apply to 2 instances");
        let parent = workbench.innermost_editor();
        assert_eq!(parent.title, middle.path.to_string_lossy());
        for part in &parent.circuit.nodes[2..] {
            assert_eq!(
                part.module.as_ref().unwrap().circuit.nodes[0].label,
                "Changed level"
            );
        }
    }

    #[test]
    fn definition_usage_counts_nested_instances_and_removes_only_unused_definitions() {
        let (root, [leaf, mid, spare]) = nested_document();
        let ctx = Context::default();
        let mut workbench = Workbench::headless(&ctx, None);
        workbench.load(root.clone(), "Top".into(), None);
        let usage = |workbench: &Workbench, module: &Arc<Module>| {
            workbench
                .definition_usage()
                .into_iter()
                .find(|usage| Arc::ptr_eq(&usage.module, module))
                .map(|usage| (usage.instances, usage.removable))
        };
        assert_eq!(usage(&workbench, &mid), Some((2, false)));
        assert_eq!(usage(&workbench, &leaf), Some((4, false)));
        assert_eq!(usage(&workbench, &spare), Some((0, true)));
        for module in [&leaf, &mid, &spare] {
            assert_eq!(
                usage(&workbench, module).unwrap().0,
                workbench.definition_instances(module)
            );
        }

        assert!(workbench.remove_unused_definition(&mid).is_err());
        assert_eq!(workbench.circuit, root);
        workbench.remove_unused_definition(&spare).unwrap();
        assert_eq!(usage(&workbench, &spare), None);
        workbench.undo(false);
        assert_eq!(workbench.circuit, root);

        // A definition placed only inside an unplaced one has no instances,
        // and stays while that definition holds it.
        let inner = source("Inner", Vec::new());
        let holder = source("Holder", vec![component(inner.clone(), Point(0, 200))]);
        let mut held = root;
        held.subcircuits.extend([inner.clone(), holder.clone()]);
        workbench.load(held, "Top".into(), None);
        assert_eq!(usage(&workbench, &inner), Some((0, false)));
        assert_eq!(usage(&workbench, &holder), Some((0, true)));
        let error = workbench.remove_unused_definition(&inner).unwrap_err();
        assert!(error.contains("Another definition"), "{error}");
    }

    /// Sum and carry of a circuit with inputs A, B and Cin, for each of the
    /// eight input rows.
    fn adder_rows(circuit: &Circuit) -> Vec<[Signal; 2]> {
        let index = |label: &str| {
            circuit
                .nodes
                .iter()
                .position(|node| node.label == label)
                .unwrap_or_else(|| panic!("no {label}"))
        };
        let mut sim = Simulator::with_kernel(circuit, Kernel::Planned);
        (0..8u64)
            .map(|row| {
                for (bit, label) in ["A", "B", "Cin"].into_iter().enumerate() {
                    sim.set_source(index(label), Signal::Bits(row >> bit & 1, 1));
                }
                sim.settle();
                ["Sum", "Cout"].map(|label| sim.read_node(index(label), &circuit.nodes[index(label)]))
            })
            .collect()
    }

    fn tunnels(circuit: &Circuit) -> usize {
        circuit
            .nodes
            .iter()
            .filter(|node| node.kind == Kind::Tunnel)
            .count()
    }

    #[test]
    fn extraction_inside_an_extracted_definition_keeps_the_truth_table() {
        let mut nodes = vec![
            Node::new(Kind::Input, Point(-300, 0), "A"),
            Node::new(Kind::Input, Point(-300, 100), "B"),
            Node::new(Kind::Input, Point(-300, 300), "Cin"),
            Node::new(Kind::Xor, Point(-100, 0), "X1"),
            Node::new(Kind::And, Point(-100, 160), "A1"),
            Node::new(Kind::Xor, Point(100, 20), "X2"),
            Node::new(Kind::And, Point(100, 260), "A2"),
            Node::new(Kind::Or, Point(300, 180), "O1"),
        ];
        nodes.extend([
            Node::new(Kind::Output, Point(500, 40), "Sum"),
            Node::new(Kind::Output, Point(500, 200), "Cout"),
        ]);
        let wires: Vec<_> = [
            [-300, 0, -200, 0],
            [-200, 0, -100, 0],
            [-200, 0, -200, 160],
            [-200, 160, -100, 160],
            [-300, 100, -160, 100],
            [-160, 100, -160, 40],
            [-160, 40, -100, 40],
            [-160, 100, -160, 200],
            [-160, 200, -100, 200],
            [-40, 20, 40, 20],
            [40, 20, 100, 20],
            [40, 20, 40, 260],
            [40, 260, 100, 260],
            [-300, 300, 0, 300],
            [0, 300, 100, 300],
            [0, 300, 0, 60],
            [0, 60, 100, 60],
            [160, 40, 500, 40],
            [-40, 180, 300, 180],
            [160, 280, 240, 280],
            [240, 280, 240, 220],
            [240, 220, 300, 220],
            [360, 200, 500, 200],
        ]
        .into_iter()
        .map(|[x1, y1, x2, y2]| Wire(Point(x1, y1), Point(x2, y2)))
        .collect();
        let inside = |wire: &Wire| (-100..=360).contains(&wire.0.0) && (-100..=360).contains(&wire.1.0);
        let selected = Region {
            nodes: (3..8).collect(),
            wires: (0..wires.len()).filter(|&i| inside(&wires[i])).collect(),
        };
        let original = Circuit {
            nodes,
            wires,
            ..Default::default()
        };
        let expected = adder_rows(&original);
        let bit = |value| Signal::Bits(value, 1);
        assert_eq!(expected[3], [bit(0), bit(1)]);
        assert_eq!(expected[7], [bit(1), bit(1)]);

        // Both extractions run through the editor, as the window and MCP do.
        let ctx = Context::default();
        let mut workbench = Workbench::headless(&ctx, None);
        workbench.load(original, "Top".into(), None);
        let draft = Extraction::prepare(&workbench.circuit, &selected).unwrap();
        let names = draft.names();
        let (parent, block) = draft.finish("Full adder", &names).unwrap();
        workbench.publish_extraction(parent, block);
        assert_eq!(adder_rows(&workbench.circuit), expected);
        // Extraction leaves the terminals of the parent where they were, so
        // they may stand off the axis of the block pins they now join.
        let found: Vec<_> = lint::lint(&workbench.circuit)
            .into_iter()
            .filter(|finding| finding.rule != lint::Rule::TerminalOffAxis)
            .collect();
        assert_eq!(found, []);
        assert_eq!(tunnels(&workbench.circuit), 0);

        // The half adder is extracted without its wires, as a selection of
        // two components gives it. Its two outputs are adjacent block pins.
        let definition = workbench.circuit.nodes[block].module.clone().unwrap();
        workbench.open_definition_editor(&ctx, definition).unwrap();
        let editor = &mut workbench.definition_edit.as_mut().unwrap().editor;
        assert_eq!(adder_rows(&editor.circuit), expected);
        let half = Region {
            nodes: ["X1", "A1"]
                .map(|label| {
                    editor
                        .circuit
                        .nodes
                        .iter()
                        .position(|node| node.label == label)
                        .unwrap()
                })
                .to_vec(),
            wires: Vec::new(),
        };
        let draft = Extraction::prepare(&editor.circuit, &half).unwrap();
        let names = draft.names();
        let (nested, index) = draft.finish("Half adder", &names).unwrap();
        assert_eq!(lint::lint(&editor.circuit), []);
        assert_eq!(tunnels(&editor.circuit), 0);
        editor.publish_extraction(nested, index);
        assert_eq!(adder_rows(&editor.circuit), expected);
        assert_eq!(lint::lint(&editor.circuit), []);
        let half = editor.circuit.nodes[index].module.as_ref().unwrap();
        assert_eq!(lint::lint(&half.circuit), []);
        workbench.close_definition_editor(true).unwrap();
        assert_eq!(adder_rows(&workbench.circuit), expected);
    }

    #[test]
    fn extraction_spaces_terminals_on_one_side_by_the_terminal_pitch() {
        let gate = Node::new(Kind::And, Point(0, 0), "Gate");
        let pins: Vec<_> = gate.positioned_pins().map(|(_, at)| at).collect();
        let original = Circuit {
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
        let selected = Region {
            nodes: vec![3],
            wires: Vec::new(),
        };
        let draft = Extraction::prepare(&original, &selected).unwrap();
        let names = draft.names();
        assert_eq!(names, ["A", "B", "Y"]);
        let (extracted, block) = draft.finish("Gate", &names).unwrap();
        let definition = extracted.nodes[block].module.as_ref().unwrap();
        let at = |name: &str| {
            let port = definition.ports.iter().find(|port| port.name == name);
            definition.circuit.nodes[port.unwrap().node].pos
        };
        assert_eq!(at("A").0, at("B").0);
        assert_eq!((at("A").1 - at("B").1).abs(), TERMINAL_PITCH);
    }

    #[test]
    fn a_nested_definition_edit_reaches_instances_outside_its_parent_definition() {
        let (mut root, [leaf, mid, _]) = nested_document();
        // One more `Leaf`, placed in the circuit and not inside `Mid`.
        root.nodes.push(component(leaf.clone(), Point(400, 0)));
        let ctx = Context::default();
        let mut workbench = Workbench::headless(&ctx, None);
        workbench.load(root.clone(), "Top".into(), None);
        workbench.open_definition_editor(&ctx, mid).unwrap();
        let mid_editor = &mut workbench.definition_edit.as_mut().unwrap().editor;
        mid_editor.open_definition_editor(&ctx, leaf.clone()).unwrap();
        let leaf_editor = &mut mid_editor.definition_edit.as_mut().unwrap().editor;
        let mut value = leaf_editor.circuit.nodes[0].clone();
        value.initial = 9;
        leaf_editor.edit_node(0, value);
        // The first apply closes the innermost edit, the second its parent.
        workbench.close_definition_editor(true).unwrap();
        workbench.close_definition_editor(true).unwrap();
        assert!(workbench.definition_edit.is_none());

        let direct = workbench.circuit.nodes[2].module.as_ref().unwrap();
        assert!(!Arc::ptr_eq(direct, &leaf));
        assert_eq!(direct.circuit.nodes[0].initial, 9);
        let revised_mid = workbench.circuit.nodes[0].module.as_ref().unwrap();
        let inside = revised_mid.circuit.nodes[2].module.as_ref().unwrap();
        assert!(Arc::ptr_eq(direct, inside));
        assert_eq!(workbench.definition_instances(direct), 5);
        workbench.undo(false);
        assert_eq!(workbench.circuit, root);
    }

    #[test]
    fn nested_apply_preserves_the_identity_of_a_shared_intermediate_definition() {
        let leaf = source("Leaf", Vec::new());
        let bridge = source("Bridge", vec![component(leaf.clone(), Point(0, 200))]);
        let mid = source("Mid", vec![component(bridge.clone(), Point(0, 200))]);
        let root = Circuit {
            nodes: vec![
                component(mid.clone(), Point(0, 0)),
                component(bridge.clone(), Point(0, 200)),
            ],
            ..Default::default()
        };
        let ctx = Context::default();
        let mut workbench = Workbench::headless(&ctx, None);
        workbench.load(root.clone(), "Top".into(), None);
        workbench.open_definition_editor(&ctx, mid).unwrap();
        let draft = &mut workbench.definition_edit.as_mut().unwrap().editor;
        draft.open_definition_editor(&ctx, leaf).unwrap();
        let leaf_editor = &mut draft.definition_edit.as_mut().unwrap().editor;
        let mut value = leaf_editor.circuit.nodes[0].clone();
        value.initial = 9;
        leaf_editor.edit_node(0, value);
        workbench.close_definition_editor(true).unwrap();
        workbench.close_definition_editor(true).unwrap();

        let check_sharing = |circuit: &Circuit| {
            let direct = circuit.nodes[1].module.as_ref().unwrap();
            let mid = circuit.nodes[0].module.as_ref().unwrap();
            let inside = mid.circuit.nodes[2].module.as_ref().unwrap();
            assert!(Arc::ptr_eq(direct, inside), "Bridge was rebuilt twice");
            let leaf = direct.circuit.nodes[2].module.as_ref().unwrap();
            assert_eq!(leaf.circuit.nodes[0].initial, 9);
        };
        check_sharing(&workbench.circuit);
        check_sharing(&Circuit::from_json(&workbench.circuit.to_json()).unwrap());
        workbench.undo(false);
        assert_eq!(workbench.circuit, root);
        workbench.undo(true);
        check_sharing(&workbench.circuit);
    }

    #[test]
    fn nested_apply_propagates_the_revision_still_present_in_the_draft() {
        for (undo_latest, expected) in [(false, 14), (true, 9)] {
            let (mut root, [leaf, mid, _]) = nested_document();
            root.nodes.push(component(leaf, Point(400, 0)));
            let ctx = Context::default();
            let mut workbench = Workbench::headless(&ctx, None);
            workbench.load(root, "Top".into(), None);
            workbench.open_definition_editor(&ctx, mid).unwrap();
            let draft = &mut workbench.definition_edit.as_mut().unwrap().editor;
            for initial in [9, 14] {
                let current = draft.circuit.nodes[2].module.as_ref().unwrap().clone();
                draft.open_definition_editor(&ctx, current).unwrap();
                let editor = &mut draft.definition_edit.as_mut().unwrap().editor;
                let mut value = editor.circuit.nodes[0].clone();
                value.initial = initial;
                editor.edit_node(0, value);
                draft.close_definition_editor(true).unwrap();
            }
            if undo_latest {
                draft.undo(false);
            }
            workbench.close_definition_editor(true).unwrap();

            let direct = workbench.circuit.nodes[2].module.as_ref().unwrap();
            let mid = workbench.circuit.nodes[0].module.as_ref().unwrap();
            let inside = mid.circuit.nodes[2].module.as_ref().unwrap();
            assert!(Arc::ptr_eq(direct, inside));
            assert_eq!(direct.circuit.nodes[0].initial, expected);
        }
    }

    #[test]
    fn nested_apply_follows_history_through_a_released_intermediate_revision() {
        let initial = source("Leaf", Vec::new());
        let intermediate = source("Leaf", Vec::new());
        let current = source("Leaf", Vec::new());
        let target = source("Parent", vec![component(initial.clone(), Point(0, 200))]);
        let draft = source("Parent", vec![component(current.clone(), Point(0, 200))]);
        let history = vec![
            (Arc::downgrade(&initial), Arc::downgrade(&intermediate)),
            (Arc::downgrade(&intermediate), Arc::downgrade(&current)),
        ];
        drop(intermediate);
        assert!(history[0].1.upgrade().is_none());
        let mut changes = DefinitionChanges::from_draft(&target, draft, history);
        let mut circuit = Circuit {
            nodes: vec![
                component(target, Point(0, 0)),
                component(initial, Point(0, 200)),
            ],
            ..Default::default()
        };
        changes.apply(&mut circuit).unwrap();
        assert!(Arc::ptr_eq(
            circuit.nodes[1].module.as_ref().unwrap(),
            &current
        ));
    }

    #[test]
    fn a_nested_revision_undone_in_its_parent_edit_stays_out_of_the_document() {
        let (mut root, [leaf, mid, _]) = nested_document();
        root.nodes.push(component(leaf.clone(), Point(400, 0)));
        let ctx = Context::default();
        let mut workbench = Workbench::headless(&ctx, None);
        workbench.load(root, "Top".into(), None);
        workbench.open_definition_editor(&ctx, mid).unwrap();
        let mid_editor = &mut workbench.definition_edit.as_mut().unwrap().editor;
        mid_editor.open_definition_editor(&ctx, leaf.clone()).unwrap();
        let leaf_editor = &mut mid_editor.definition_edit.as_mut().unwrap().editor;
        let mut value = leaf_editor.circuit.nodes[0].clone();
        value.initial = 9;
        leaf_editor.edit_node(0, value);
        workbench.close_definition_editor(true).unwrap();
        let mid_editor = &mut workbench.definition_edit.as_mut().unwrap().editor;
        mid_editor.undo(false);
        // A different change keeps the parent edit dirty.
        let mut pin = mid_editor.circuit.nodes[1].clone();
        pin.label = "Renamed".into();
        mid_editor.edit_node(1, pin);
        workbench.close_definition_editor(true).unwrap();
        assert!(Arc::ptr_eq(
            workbench.circuit.nodes[2].module.as_ref().unwrap(),
            &leaf
        ));
    }

    #[test]
    fn a_nested_live_view_names_its_path_and_returns_to_its_parent() {
        let (root, _) = nested_document();
        let ctx = Context::default();
        let mut workbench = Workbench::headless(&ctx, None);
        workbench.load(root, "Top".into(), None);
        assert!(workbench.module_view_trail().is_empty());
        assert_eq!(workbench.parent_view(), None);

        workbench.inspect_module_tab(1);
        // The two leaf blocks follow the constant and the output of `Mid`.
        workbench.inspect_module_tab(3);
        assert_eq!(workbench.module_view_trail(), ["Mid", "Leaf"]);
        assert_eq!(workbench.parent_view(), Some(1));

        workbench.show_in_parent();
        assert_eq!(workbench.active_tab(), 1);
        assert!(matches!(workbench.selected, Some(Selected::Node(3))));
        assert_eq!(workbench.module_view_trail(), ["Mid"]);
        workbench.show_in_parent();
        assert_eq!(workbench.active_tab(), 0);
        assert!(matches!(workbench.selected, Some(Selected::Node(1))));
    }

    fn extraction_test_dialog(ctx: &Context) -> Workbench {
        let mut workbench = Workbench::headless(ctx, None);
        workbench.load(
            Circuit {
                nodes: vec![Node::new(Kind::Not, Point(0, 0), "Inverter")],
                ..Default::default()
            },
            "Top".into(),
            None,
        );
        workbench.select(Some(Selected::Node(0)));
        workbench.start_extraction();
        workbench
    }

    #[test]
    fn extraction_dialog_ime_commit_can_share_a_frame_with_return() {
        use super::super::tests::{dialog_frame, dialog_key};

        let ctx = Context::default();
        let mut workbench = extraction_test_dialog(&ctx);
        let mut frame = |events| {
            let _ = dialog_frame(&ctx, events, || workbench.extraction_dialog(&ctx));
            workbench
                .extraction
                .as_ref()
                .map(|dialog| dialog.name.clone())
        };
        assert!(frame(vec![]).is_some());
        let _ = frame(vec![egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "へんかん".into(),
            active_range_chars: None,
        })]);
        let enter = || dialog_key(Key::Enter, egui::Modifiers::NONE);
        assert!(
            frame(enter().into()).is_some(),
            "the composition is still active"
        );
        let [press, release] = enter();
        let commit = vec![
            egui::Event::Ime(egui::ImeEvent::Commit("変換".into())),
            press.clone(),
        ];
        let name = frame(commit).expect("committing IME text must leave the dialog open");
        assert!(name.contains("変換"), "{name:?}");
        assert_eq!(
            frame(vec![press, release]).as_deref(),
            Some(name.as_str()),
            "a held Return must not submit after composition"
        );
        assert!(frame(enter().into()).is_none());
        assert_eq!(workbench.circuit.nodes[0].kind, Kind::Subcircuit);
        assert!(
            workbench.circuit.nodes[0]
                .module
                .as_ref()
                .unwrap()
                .path
                .to_string_lossy()
                .contains("変換")
        );
    }

    #[test]
    fn extraction_dialog_return_activates_the_focused_cancel_button() {
        use super::super::tests::{dialog_frame, dialog_key};

        let ctx = Context::default();
        let mut workbench = extraction_test_dialog(&ctx);
        let original = workbench.circuit.clone();
        let mut frame = |events| dialog_frame(&ctx, events, || workbench.extraction_dialog(&ctx));
        let _ = frame(vec![]);
        let output = frame(vec![]);
        let cancel = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Cancel" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("the Cancel button is rendered");
        for _ in 0..5 {
            let focused = ctx.memory(|memory| memory.focused());
            if focused
                .and_then(|id| ctx.read_response(id))
                .is_some_and(|response| response.rect.contains(cancel))
            {
                let _ = frame(dialog_key(Key::Enter, egui::Modifiers::NONE).into());
                assert!(workbench.extraction.is_none());
                assert_eq!(workbench.circuit, original);
                return;
            }
            let _ = frame(dialog_key(Key::Tab, egui::Modifiers::NONE).into());
        }
        panic!("Tab did not focus Cancel");
    }

    #[test]
    fn the_extraction_dialog_proposes_a_free_name_and_reports_unusable_names() {
        let mut taken = Module::from_circuit(
            "Subcircuit".into(),
            Circuit {
                nodes: vec![Node::new(Kind::Output, Point(0, 0), "Q")],
                ..Default::default()
            },
        )
        .unwrap();
        taken.embedded = true;
        let inverter = Node::new(Kind::Not, Point(20, 0), "Invert");
        let [input, output] = inverter
            .positioned_pins()
            .map(|(_, at)| at)
            .collect::<Vec<_>>()[..]
        else {
            panic!("expected two inverter pins");
        };
        let root = Circuit {
            nodes: vec![
                Node::new(Kind::Input, Point(-140, 0), "A"),
                Node::new(Kind::Output, Point(180, 0), "Y"),
                inverter,
            ],
            wires: vec![Wire(Point(-140, 0), input), Wire(output, Point(180, 0))],
            subcircuits: vec![Arc::new(taken)],
            ..Default::default()
        };
        let ctx = Context::default();
        let mut workbench = Workbench::headless(&ctx, None);
        workbench.load(root, "Top".into(), None);
        workbench.select(Some(Selected::Node(2)));
        workbench.start_extraction();
        let dialog = workbench.extraction.as_mut().unwrap();
        assert_eq!(dialog.name, "Subcircuit 2");
        assert_eq!((dialog.components, dialog.wires), (1, 0));
        assert_eq!(dialog.names, ["A", "Y"]);
        assert_eq!(dialog.issue(), None);

        dialog.names[1] = " A ".into();
        assert!(dialog.issue().unwrap().contains("Two pins are named A"));
        dialog.names[1] = " ".into();
        assert_eq!(dialog.issue().as_deref(), Some("Name every pin."));
        dialog.names[1] = "Y".into();
        for name in ["", "a/b", "a\\b"] {
            dialog.name = name.into();
            assert!(dialog.issue().is_some(), "{name:?}");
        }
    }
}
