//! Author a digital schematic from a named terminal graph.
use super::{Args, Reply, index_or, point, text};
use crate::circuit::topology::{Connectivity, ExpandedCircuit, ROOT_SCOPE};
use crate::circuit::{Circuit, GRID, Kind, Node, Point, Wire};
use crate::workbench::{Workbench, lint, routing};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

struct LayoutPart {
    exact: Option<Point>,
    column: Option<usize>,
    row: Option<usize>,
}

struct Net {
    id: String,
    terminals: Vec<(usize, usize)>,
}

impl Workbench {
    pub(super) fn tool_author(&mut self, args: &Args) -> Reply {
        self.root_editable()?;
        if self.circuit.analog.is_some() {
            return Err("Author is available for digital schematics.".into());
        }
        let revision = self.document_revision();
        let expected = text(args, "expected_revision")?;
        if expected.is_some_and(|value| value != revision) {
            return Err("The circuit revision has changed. Preview the design again.".into());
        }
        let entries = args
            .get("components")
            .and_then(Value::as_array)
            .filter(|entries| (1..=1024).contains(&entries.len()))
            .ok_or("Provide 1 to 1024 named components.")?;
        let mut ids = HashMap::new();
        let mut parts = Vec::with_capacity(entries.len());
        let mut layout = Vec::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            let mut object = entry
                .as_object()
                .ok_or("Each component must be an object.")?
                .clone();
            let id = object
                .remove("id")
                .and_then(|value| value.as_str().map(str::to_owned))
                .filter(|id| !id.trim().is_empty())
                .ok_or("Each component needs a nonempty string id.")?;
            if ids.insert(id.clone(), index).is_some() {
                return Err(format!("Duplicate component id `{id}`."));
            }
            let column = layout_index(object.remove("column"))?;
            let row = layout_index(object.remove("row"))?;
            let exact = object.get("at").map(point).transpose()?;
            if exact.is_some() && (column.is_some() || row.is_some()) {
                return Err(format!("Give a position or a row and column for `{id}`."));
            }
            object.entry("label").or_insert(json!(id));
            object.entry("at").or_insert(json!([0, 0]));
            parts.push(self.new_component(&Value::Object(object), &parts)?);
            layout.push(LayoutPart { exact, column, row });
        }
        let mut draft = self.circuit.clone();
        draft.nodes = parts;
        draft.wires.clear();
        let declared = args
            .get("nets")
            .and_then(Value::as_array)
            .ok_or("Provide an array of named nets.")?;
        let mut names = BTreeSet::new();
        let mut assignments = HashMap::new();
        let mut nets = Vec::with_capacity(declared.len());
        for (index, entry) in declared.iter().enumerate() {
            let id = entry
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.trim().is_empty())
                .ok_or("Each net needs a nonempty id.")?;
            if !names.insert(id) {
                return Err(format!("Duplicate net id `{id}`."));
            }
            let pins = entry
                .get("pins")
                .and_then(Value::as_array)
                .filter(|pins| pins.len() >= 2)
                .ok_or_else(|| format!("Net `{id}` needs at least two terminals."))?;
            let terminals = pins
                .iter()
                .map(|pin| {
                    let name = pin
                        .get("component")
                        .and_then(Value::as_str)
                        .ok_or("A terminal needs a component id.")?;
                    let &component = ids
                        .get(name)
                        .ok_or_else(|| format!("No declared component `{name}`."))?;
                    let pin = super::netlist::pin_number(&draft, component, pin.get("pin"))?;
                    if assignments.insert((component, pin), index).is_some() {
                        return Err(format!(
                            "Terminal {pin} of `{name}` appears more than once."
                        ));
                    }
                    Ok((component, pin))
                })
                .collect::<Result<Vec<_>, String>>()?;
            nets.push(Net {
                id: id.to_owned(),
                terminals,
            });
        }
        let column_gap = spacing(args, "column_gap", 5)?;
        let row_gap = spacing(args, "row_gap", 5)?;
        let mut blocked = place_and_route(&mut draft, &layout, &nets, column_gap, row_gap, true)?;
        if blocked.is_some() && layout.iter().any(|part| part.exact.is_none()) {
            // Use the roomier uniform layout when compact placement leaves a
            // congested channel. Explicit positions stay fixed in both passes.
            let fallback_gap = if args.get("column_gap").is_some() {
                column_gap
            } else {
                10 * GRID
            };
            blocked = place_and_route(&mut draft, &layout, &nets, fallback_gap, row_gap, false)?;
        }
        let positions: Vec<_> = entries.iter().zip(&draft.nodes).enumerate().map(|(index, (entry,node))| {
            json!({"id":entry["id"],"index":index,"at":[node.pos.0,node.pos.1]})
        }).collect();
        if let Some(diagnostic) = blocked {
            return Ok(
                json!({"applied":false,"safe_to_apply":false,"revision":revision,
                "positions":positions,"diagnostics":[diagnostic]}),
            );
        }
        let mut diagnostics = Vec::new();
        if let Err(message) = verify_nets(&draft, &assignments) {
            diagnostics.push(json!({"code":"netMismatch","severity":"error","message":message}));
        }
        for finding in lint::lint(&draft) {
            diagnostics.push(json!({"code":finding.rule.id(),"message":finding.message,
                "severity":if finding.rule.is_error() {"error"} else {"warning"},
                "components":finding.components,"at":[finding.at.0,finding.at.1]}));
        }
        let metrics = lint::metrics(&draft);
        let safe = diagnostics.iter().all(|entry| entry["severity"] != "error");
        let applied = safe && expected.is_some();
        if applied {
            self.confirm_discard(args)?;
            self.select(None);
            self.edit(|circuit| *circuit = draft);
            self.settle();
        }
        Ok(
            json!({"applied":applied,"safe_to_apply":safe,"revision":revision,"positions":positions,
            "metrics":{"bends":metrics.bends,"crossings":metrics.crossings,"wire_length":metrics.wire_length},
            "diagnostics":diagnostics}),
        )
    }
}

fn place_and_route(
    circuit: &mut Circuit,
    layout: &[LayoutPart],
    nets: &[Net],
    column_gap: i32,
    row_gap: i32,
    compact: bool,
) -> Result<Option<Value>, String> {
    circuit.wires.clear();
    place(circuit, layout, nets, column_gap, row_gap, compact)?;
    if let Some(finding) = lint::lint(circuit)
        .into_iter()
        .find(|finding| finding.rule.is_error())
    {
        return Ok(Some(
            json!({"code":finding.rule.id(),"message":finding.message,
            "components":finding.components,"at":[finding.at.0,finding.at.1]}),
        ));
    }
    Ok(route_nets(circuit, nets).err().map(|net| {
        json!({"code":"blockedRoute","net":net.id,
            "message":"Increase spacing or give the terminals more room through row and column constraints."})
    }))
}

fn layout_index(value: Option<Value>) -> Result<Option<usize>, String> {
    value
        .map(|value| {
            value
                .as_u64()
                .filter(|&n| n <= 4096)
                .map(|n| n as usize)
                .ok_or_else(|| "Row and column must be integers from 0 to 4096.".to_owned())
        })
        .transpose()
}

fn spacing(args: &Args, name: &str, default: usize) -> Result<i32, String> {
    let steps = index_or(args, name, default)?;
    if !(1..=256).contains(&steps) {
        return Err(format!("`{name}` must be 1 to 256 grid steps."));
    }
    Ok(steps as i32 * GRID)
}

fn output(node: &Node, pin: usize) -> bool {
    node.kind != Kind::Tunnel
        && node
            .positioned_pins()
            .nth(pin)
            .is_some_and(|(pin, _)| pin.output)
}

/// Layer the acyclic part of the graph by signal flow. Cycles retain their
/// last assigned layer and can be separated by explicit constraints. Runtime
/// is O((N + E) log N + T × P), for N components, T terminals, at most
/// P pins per component and E driver-to-load edges, in addition to terminal
/// alignment. Space holds the graph and one occupied-row entry per component.
fn place(
    circuit: &mut Circuit,
    layout: &[LayoutPart],
    nets: &[Net],
    column_gap: i32,
    row_gap: i32,
    compact: bool,
) -> Result<(), String> {
    let count = circuit.nodes.len();
    let mut outgoing = vec![BTreeSet::new(); count];
    let mut incoming = vec![0; count];
    for net in nets {
        // A representative driver sets placement order. Topology verification
        // checks all terminals, including additional drivers and passive pins.
        let Some(&(source, _)) = net
            .terminals
            .iter()
            .find(|&&(id, pin)| output(&circuit.nodes[id], pin))
        else {
            continue;
        };
        for &(target, pin) in &net.terminals {
            if source != target
                && !output(&circuit.nodes[target], pin)
                && outgoing[source].insert(target)
            {
                incoming[target] += 1;
            }
        }
    }
    let mut ready: VecDeque<_> = (0..count).filter(|&id| incoming[id] == 0).collect();
    let mut columns = vec![0usize; count];
    while let Some(id) = ready.pop_front() {
        for &target in &outgoing[id] {
            columns[target] = columns[target].max(layout[id].column.unwrap_or(columns[id]) + 1);
            incoming[target] -= 1;
            if incoming[target] == 0 {
                ready.push_back(target);
            }
        }
    }
    // A source used only by a later stage can be placed beside that
    // stage. This shortens paths and leaves early wiring channels open.
    for (id, node) in circuit.nodes.iter().enumerate() {
        if matches!(node.kind, Kind::Input | Kind::Clock)
            && layout[id].column.is_none()
            && layout[id].exact.is_none()
            && let Some(next) = outgoing[id]
                .iter()
                .map(|&target| layout[target].column.unwrap_or(columns[target]))
                .min()
        {
            columns[id] = next.saturating_sub(1);
        }
    }
    if compact {
        // Put free output connectors in the same right-hand column. A
        // shorter logical path then has room to stay level with its driver.
        let last = circuit
            .nodes
            .iter()
            .enumerate()
            .filter(|(id, node)| node.kind == Kind::Output && layout[*id].exact.is_none())
            .map(|(id, _)| layout[id].column.unwrap_or(columns[id]))
            .max()
            .unwrap_or(0);
        for (id, node) in circuit.nodes.iter().enumerate() {
            if node.kind == Kind::Output
                && layout[id].column.is_none()
                && layout[id].exact.is_none()
            {
                columns[id] = last;
            }
        }
    }
    let column = |i: usize| layout[i].column.unwrap_or(columns[i]);
    let padded = |extent: i32| (extent + GRID - 1).div_euclid(GRID) * GRID;
    let mut extents = BTreeMap::<usize, (i32, i32)>::new();
    let mut body_width = 0;
    let mut body_height = 0;
    for (id, node) in circuit.nodes.iter().enumerate() {
        let Some(bounds) = lint::body(node) else {
            continue;
        };
        let extent = (node.pos.0 - bounds.min.0, bounds.max.0 - node.pos.0);
        body_width = body_width.max(2 * extent.0.max(extent.1));
        body_height = body_height.max(
            2 * (bounds.max.1 - node.pos.1)
                .abs()
                .max((bounds.min.1 - node.pos.1).abs()),
        );
        if layout[id].exact.is_none() {
            let (left, right) = extents.entry(column(id)).or_default();
            *left = (*left).max(extent.0);
            *right = (*right).max(extent.1);
            for (_, at) in node.positioned_pins() {
                *left = (*left).max(node.pos.0 - at.0);
                *right = (*right).max(at.0 - node.pos.0);
            }
        }
    }
    let mut x = 0_i64;
    let mut cursor = 0;
    let mut previous_right = 0;
    let mut column_x = BTreeMap::new();
    for (&id, &(left, right)) in &extents {
        if id != cursor {
            x += (id - cursor) as i64 * i64::from(column_gap)
                + i64::from(previous_right + padded(left));
        } else if column_x.is_empty() {
            x = 0;
        }
        let at = if compact {
            x
        } else {
            id as i64 * i64::from(padded(body_width) + column_gap)
        };
        column_x.insert(id, at);
        cursor = id;
        previous_right = padded(right);
    }
    let row_pitch = padded(body_height) + row_gap;
    let mut occupied = BTreeSet::new();
    for (id, item) in layout.iter().enumerate() {
        if let Some(row) = item.row {
            let column = column(id);
            if !occupied.insert((column, row)) {
                return Err(format!(
                    "Components share explicit row {row} and column {column}."
                ));
            }
        }
    }
    let mut cursors = HashMap::new();
    for (id, item) in layout.iter().enumerate() {
        let at =
            if let Some(at) = item.exact {
                at
            } else {
                let column = column(id);
                let row = item.row.unwrap_or_else(|| {
                    let cursor = cursors.entry(column).or_insert(0);
                    while !occupied.insert((column, *cursor)) {
                        *cursor += 1;
                    }
                    *cursor
                });
                let x =
                    i32::try_from(column_x.get(&column).copied().unwrap_or_else(|| {
                        column as i64 * i64::from(padded(body_width) + column_gap)
                    }))
                    .map_err(|_| "Column is outside the canvas.")?;
                let y = i32::try_from(row as i64 * i64::from(row_pitch))
                    .map_err(|_| "Row is outside the canvas.")?;
                Point(x, y)
            };
        if !routing::on_circuit_grid(at) {
            return Err(format!(
                "Component {id} would be outside the circuit limits."
            ));
        }
        circuit.nodes[id].pos = at;
    }
    level_terminals(circuit, layout, nets, compact);
    Ok(())
}

/// Try to keep free terminal pin approaches straight. For T net terminals,
/// N bodies and C alignment candidates, this takes O(T log T + C × N)
/// time plus pin lookups and O(T + N) scratch.
fn level_terminals(circuit: &mut Circuit, layout: &[LayoutPart], nets: &[Net], compact: bool) {
    let exits = compact.then(|| lint::pin_exits(circuit));
    let mut targets = vec![Vec::new(); circuit.nodes.len()];
    for net in nets {
        let mut drivers = net
            .terminals
            .iter()
            .filter(|&&(id, pin)| output(&circuit.nodes[id], pin));
        let (Some(&driver), None) = (drivers.next(), drivers.next()) else {
            continue;
        };
        let from = terminal(circuit, driver);
        for &load in net.terminals.iter().filter(|&&pin| pin != driver) {
            let to = terminal(circuit, load);
            let is_output = circuit.nodes[load.0].kind == Kind::Output;
            if !compact {
                if is_output && net.terminals.len() == 2 {
                    targets[load.0].push((0, from.1 - to.1));
                }
                continue;
            }
            let exits = exits.as_ref().unwrap();
            if from.0 >= to.0
                || exits.get(&from) != Some(&Point(1, 0))
                || exits.get(&to) != Some(&Point(-1, 0))
            {
                continue;
            }
            if is_output {
                targets[load.0].push((to.0 - from.0, from.1 - to.1));
            } else if matches!(circuit.nodes[driver.0].kind, Kind::Input | Kind::Clock) {
                targets[driver.0].push((to.0 - from.0, to.1 - from.1));
            }
        }
    }
    let mut bodies: Vec<_> = circuit.nodes.iter().map(lint::body).collect();
    for choices in &mut targets {
        choices.sort_by_key(|&(run, delta)| (run, delta.abs(), delta));
    }
    // A neighbour may vacate a row when it moves to its own connected pin.
    // Give a blocked connector a second chance after that neighbour moves.
    let mut moved = vec![false; circuit.nodes.len()];
    for _ in 0..if compact { 2 } else { 1 } {
        for (id, choices) in targets.iter().enumerate() {
            if moved[id] || layout[id].exact.is_some() || layout[id].row.is_some() {
                continue;
            }
            for &(_, delta) in choices {
                let node = &mut circuit.nodes[id];
                let original = node.pos;
                node.pos.1 += delta;
                let body = lint::body(node);
                if !routing::on_circuit_grid(node.pos)
                    || body.is_some_and(|bounds| {
                        bodies.iter().enumerate().any(|(other, body)| {
                            other != id && body.is_some_and(|b| b.intersects(bounds))
                        })
                    })
                {
                    node.pos = original;
                } else {
                    bodies[id] = body;
                    moved[id] = true;
                    break;
                }
            }
        }
    }
}

fn terminal(circuit: &Circuit, (id, pin): (usize, usize)) -> Point {
    circuit.nodes[id].positioned_pins().nth(pin).unwrap().1
}

/// Attach each terminal to a nearby point of the growing tree. At most 16
/// candidates are passed to the router each time. For T terminals in a net
/// the tree candidate scan costs O(T² log T) time and O(T) scratch space.
fn route_nets<'a>(circuit: &mut Circuit, nets: &'a [Net]) -> Result<(), &'a Net> {
    let mut router = routing::Router::new(circuit);
    for net in nets {
        let first = net
            .terminals
            .iter()
            .position(|&(id, pin)| output(&circuit.nodes[id], pin))
            .unwrap_or(0);
        let from = terminal(circuit, net.terminals[first]);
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
            let path = router.best_path(circuit, &pairs).ok_or(net)?;
            router.add_path(circuit, &path);
            contacts.extend(path.iter().copied());
            tree.extend(path.windows(2).map(|leg| Wire(leg[0], leg[1])));
        }
    }
    // Normalize contacts using the same endpoint rules as the editor commit.
    circuit.join_contacts();
    Ok(())
}

/// Compare the entire physical terminal partition to the declared partition.
/// Unlisted pins must remain distinct. Expected O(P) time and space after
/// expanding and indexing the circuit, for P positioned pins.
fn verify_nets(
    circuit: &Circuit,
    assignments: &HashMap<(usize, usize), usize>,
) -> Result<(), String> {
    let expanded = ExpandedCircuit::new(circuit);
    if expanded.truncated {
        return Err("Circuit expansion is incomplete.".into());
    }
    let actual = Connectivity::new(&expanded);
    let mut declared_by_actual = HashMap::new();
    let mut actual_by_declared = HashMap::new();
    for (id, node) in circuit.nodes.iter().enumerate() {
        for (pin, (_, at)) in node.positioned_pins().enumerate() {
            let declared = assignments
                .get(&(id, pin))
                .map_or((id, pin, false), |&id| (id, 0, true));
            let Some(&net) = actual.points.get(&(ROOT_SCOPE, at)) else {
                if declared.2 {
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
