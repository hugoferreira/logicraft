//! Column placement and connector alignment for authored schematics.

use super::wiring::{Net, output, terminal};
use crate::circuit::{Circuit, GRID, Kind, Node, Point};
use crate::workbench::{lint, routing};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

pub(super) struct LayoutPart {
    pub(super) exact: Option<Point>,
    pub(super) column: Option<usize>,
    pub(super) row: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Placement {
    Compact,
    Staggered,
    Uniform,
}

#[derive(Clone, Copy)]
pub(super) struct Gaps {
    pub(super) column: i32,
    pub(super) row: i32,
}

/// Layer the acyclic part of the graph by signal flow. Cycles retain their
/// last assigned layer and can be separated by explicit constraints. Runtime
/// is O((N + E) log N + T × P), for N components, T terminals, at most
/// P pins per component and E driver-to-load edges, in addition to terminal
/// alignment. Staggered placement also checks terminal-sized routing channels
/// and levels single gates in their columns. Space is O(N + E + T).
pub(super) fn place(
    circuit: &mut Circuit,
    layout: &[LayoutPart],
    nets: &[Net],
    gaps: Gaps,
    placement: Placement,
) -> Result<(), String> {
    let compact = placement != Placement::Uniform;
    let staggered = placement == Placement::Staggered;
    let count = circuit.nodes.len();
    let mut outgoing = vec![BTreeSet::new(); count];
    let mut incoming = vec![0; count];
    for net in nets {
        // A representative driver sets placement order. Topology verification
        // checks all terminals, including additional drivers and passive pins.
        let Some((source, _)) = net.drivers(circuit).next() else {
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
    let mut gate_columns = HashMap::<usize, usize>::new();
    let mut source_widths = HashMap::<usize, i32>::new();
    let mut body_width = 0;
    let mut body_height = 0;
    for (id, node) in circuit.nodes.iter().enumerate() {
        let Some(bounds) = lint::body(node) else {
            continue;
        };
        let extent = (node.pos.0 - bounds.min.0, bounds.max.0 - node.pos.0);
        let source = matches!(node.kind, Kind::Input | Kind::Clock);
        if source
            && layout[id].exact.is_none()
            && layout[id].column.is_none()
            && layout[id].row.is_none()
        {
            let width = source_widths.entry(column(id)).or_default();
            *width = (*width).max(padded(extent.0 + extent.1));
        }
        if !source && node.kind != Kind::Output {
            *gate_columns.entry(column(id)).or_default() += 1;
        }
        body_width = body_width.max(2 * extent.0.max(extent.1));
        let height = if staggered {
            bounds.max.1 - bounds.min.1
        } else {
            2 * (bounds.max.1 - node.pos.1)
                .abs()
                .max((bounds.min.1 - node.pos.1).abs())
        };
        body_height = body_height.max(height);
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
            x += (id - cursor) as i64 * i64::from(gaps.column)
                + i64::from(previous_right + padded(left));
            if staggered {
                if gate_columns.contains_key(&cursor)
                    && let Some(&width) = source_widths.get(&cursor)
                {
                    x += i64::from(width + 4 * GRID);
                } else if column_x.len() == 1 {
                    x += i64::from(2 * GRID);
                }
            }
        } else if column_x.is_empty() {
            x = 0;
        }
        let at = if compact {
            x
        } else {
            id as i64 * i64::from(padded(body_width) + gaps.column)
        };
        column_x.insert(id, at);
        cursor = id;
        previous_right = padded(right);
    }
    let row_pitch = padded(body_height) + gaps.row;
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
    let mut order: Vec<_> = (0..count).collect();
    if staggered {
        order.sort_by_key(|&id| {
            matches!(
                circuit.nodes[id].kind,
                Kind::Input | Kind::Clock | Kind::Output
            )
        });
    }
    for id in order {
        let item = &layout[id];
        let at = if let Some(at) = item.exact {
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
                    column as i64 * i64::from(padded(body_width) + gaps.column)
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
    let mut bodies: Vec<_> = circuit.nodes.iter().map(lint::body).collect();
    let mut shift_inputs = vec![false; count];
    if staggered {
        level_single_gates(circuit, layout, nets, &mut bodies, |id| {
            gate_columns.get(&column(id)) == Some(&1)
        });
        let mut first_sources = BTreeSet::new();
        for (id, node) in circuit.nodes.iter().enumerate() {
            if matches!(node.kind, Kind::Input | Kind::Clock)
                && layout[id].exact.is_none()
                && layout[id].column.is_none()
                && layout[id].row.is_none()
            {
                shift_inputs[id] =
                    gate_columns.contains_key(&column(id)) || !first_sources.insert(column(id));
            }
        }
    }
    level_terminals(circuit, layout, nets, compact, &shift_inputs, &mut bodies);
    Ok(())
}

/// Level a free gate when it is alone in its column and has a nearby driver.
/// O(T + N²) time and O(N) scratch for T terminals and N bodies,
/// excluding pin lookups.
fn level_single_gates(
    circuit: &mut Circuit,
    layout: &[LayoutPart],
    nets: &[Net],
    bodies: &mut [Option<lint::Bounds>],
    alone: impl Fn(usize) -> bool,
) {
    let mut best = vec![None; circuit.nodes.len()];
    for net in nets {
        let Some(driver) = net.drivers(circuit).next() else {
            continue;
        };
        if matches!(circuit.nodes[driver.0].kind, Kind::Input | Kind::Clock) {
            continue;
        }
        let from = terminal(circuit, driver);
        for &load in &net.terminals {
            if load == driver
                || !alone(load.0)
                || !circuit.nodes[load.0].kind.has_interchangeable_inputs()
                || layout[load.0].exact.is_some()
                || layout[load.0].row.is_some()
            {
                continue;
            }
            let to = terminal(circuit, load);
            if to.0 > from.0 {
                let candidate = (to.0 - from.0, load, driver);
                if best[load.0].is_none_or(|current| candidate < current) {
                    best[load.0] = Some(candidate);
                }
            }
        }
    }
    let mut gates: Vec<_> = best.into_iter().flatten().collect();
    gates.sort_by_key(|&(_, (id, _), _)| (circuit.nodes[id].pos.0, id));
    for (_, load, driver) in gates {
        let Point(_, delta) = terminal(circuit, driver) - terminal(circuit, load);
        let id = load.0;
        let node = &mut circuit.nodes[id];
        move_if_clear(node, id, node.pos + Point(0, delta), bodies);
    }
}

/// Try to keep free terminal pin approaches straight. For T net terminals,
/// N bodies and C alignment candidates, this takes O(T log T + C × N)
/// time plus pin lookups and O(T + N) scratch.
fn level_terminals(
    circuit: &mut Circuit,
    layout: &[LayoutPart],
    nets: &[Net],
    compact: bool,
    shift_inputs: &[bool],
    bodies: &mut [Option<lint::Bounds>],
) {
    let exits = compact.then(|| lint::pin_exits(circuit));
    let mut targets = vec![Vec::new(); circuit.nodes.len()];
    for net in nets {
        let mut drivers = net.drivers(circuit);
        let (Some(driver), None) = (drivers.next(), drivers.next()) else {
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
    for (id, choices) in targets.iter_mut().enumerate() {
        choices.sort_by_key(|&(run, delta)| {
            let approach = if shift_inputs[id] { delta } else { delta.abs() };
            (run, approach, delta)
        });
    }
    // A neighbour may vacate a row when it moves to its own connected pin.
    // Give a blocked connector a second chance after that neighbour moves.
    let mut moved = vec![false; circuit.nodes.len()];
    for _ in 0..if compact { 2 } else { 1 } {
        for (id, choices) in targets.iter().enumerate() {
            if moved[id] || layout[id].exact.is_some() || layout[id].row.is_some() {
                continue;
            }
            for &(run, delta) in choices {
                let node = &mut circuit.nodes[id];
                let original = node.pos;
                let shift = if shift_inputs[id] {
                    (run - 4 * GRID).max(0)
                } else {
                    0
                };
                for dx in [shift, 0].into_iter().take(if shift == 0 { 1 } else { 2 }) {
                    if move_if_clear(node, id, original + Point(dx, delta), bodies) {
                        moved[id] = true;
                        break;
                    }
                }
                if moved[id] {
                    break;
                }
            }
        }
    }
}

/// Move one component and update its cached bounds if the position is clear.
/// O(N) time for N surrounding bodies and O(1) scratch.
fn move_if_clear(
    node: &mut Node,
    id: usize,
    at: Point,
    bodies: &mut [Option<lint::Bounds>],
) -> bool {
    if !routing::on_circuit_grid(at) {
        return false;
    }
    let original = node.pos;
    node.pos = at;
    let body = lint::body(node);
    if body.is_some_and(|bounds| {
        bodies
            .iter()
            .enumerate()
            .any(|(other, body)| other != id && body.is_some_and(|b| b.intersects(bounds)))
    }) {
        node.pos = original;
        return false;
    }
    bodies[id] = body;
    true
}
