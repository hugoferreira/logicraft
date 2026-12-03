//! Selection geometry and connection routing shared by drag previews and edits.
use super::{
    Arc, Circuit, Context, GRID, HashMap, Module, Point, Rect, Scene, Selected, TEXT, Tool, Ui,
    View, Workbench, paint, section, text,
};
use crate::circuit::Wire;
use crate::format::{CircuitDocument as _, MAX_COORDINATE, MAX_FILE_BYTES};
use eframe::egui::Pos2;
use std::collections::BTreeSet;

pub(in crate::workbench) const CLIPBOARD_PREFIX: &str = "Logicraft selection\n";

/// Validate the native clipboard header and payload size in O(1) time and space.
pub(in crate::workbench) fn clipboard_payload(text: &str) -> Result<&str, &'static str> {
    let body = text
        .strip_prefix(CLIPBOARD_PREFIX.trim_end_matches('\n'))
        .and_then(|body| body.strip_prefix('\n').or_else(|| body.strip_prefix("\r\n")))
        .ok_or("Expected a Logicraft clipboard fragment.")?;
    if body.len() as u64 > MAX_FILE_BYTES {
        return Err("The clipboard fragment exceeds the document size limit.");
    }
    Ok(body)
}

#[derive(Clone, Default)]
pub(in crate::workbench) struct Region {
    pub nodes: Vec<usize>,
    pub wires: Vec<usize>,
}

impl Region {
    pub(crate) fn all(circuit: &Circuit) -> Self {
        Self {
            nodes: (0..circuit.nodes.len()).collect(),
            wires: (0..circuit.wires.len()).collect(),
        }
    }

    pub(crate) fn single(item: Selected) -> Self {
        let mut region = Self::default();
        region.toggle(item);
        region
    }

    pub(crate) fn boxed(scene: &Scene, bounds: Rect) -> Self {
        Self {
            nodes: scene
                .parts_in(bounds)
                .filter(|&index| bounds.contains_rect(scene.parts[index].body))
                .collect(),
            wires: scene
                .wires_in(bounds)
                .filter(|&index| bounds.contains_rect(scene.wires[index]))
                .collect(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.wires.is_empty()
    }

    pub(crate) fn contains(&self, item: Selected) -> bool {
        match item {
            Selected::Node(index) => self.nodes.binary_search(&index).is_ok(),
            Selected::Wire(index) => self.wires.binary_search(&index).is_ok(),
        }
    }

    pub(crate) fn toggle(&mut self, item: Selected) {
        let (items, index) = match item {
            Selected::Node(index) => (&mut self.nodes, index),
            Selected::Wire(index) => (&mut self.wires, index),
        };
        match items.binary_search(&index) {
            Ok(at) => {
                items.remove(at);
            }
            Err(at) => items.insert(at, index),
        }
    }

    pub(crate) fn extend(&mut self, other: Self) {
        self.nodes.extend(other.nodes);
        self.nodes.sort_unstable();
        self.nodes.dedup();
        self.wires.extend(other.wires);
        self.wires.sort_unstable();
        self.wires.dedup();
    }

    pub(crate) fn bounds(&self, scene: &Scene) -> Rect {
        self.nodes
            .iter()
            .map(|&index| scene.parts[index].body)
            .chain(self.wires.iter().map(|&index| scene.wires[index]))
            .fold(Rect::NOTHING, Rect::union)
    }

    pub(crate) fn fragment(&self, circuit: &Circuit) -> Circuit {
        Circuit {
            analog: circuit.analog,
            nodes: self
                .nodes
                .iter()
                .map(|&i| circuit.nodes[i].clone())
                .collect(),
            wires: self.wires.iter().map(|&i| circuit.wires[i]).collect(),
            ..Circuit::default()
        }
    }

    pub(crate) fn remove(&self, circuit: &mut Circuit) {
        let mut i = 0;
        circuit.nodes.retain(|_| {
            let keep = !self.contains(Selected::Node(i));
            i += 1;
            keep
        });
        i = 0;
        circuit.wires.retain(|_| {
            let keep = !self.contains(Selected::Wire(i));
            i += 1;
            keep
        });
    }

    // Amortized O(N + W) time and O(1) scratch for N added nodes and W added
    // wires, excluding growth of the destination vectors.
    fn insert(circuit: &mut Circuit, mut fragment: Circuit, delta: Point) {
        for node in &mut fragment.nodes {
            node.pos = node.pos + delta;
        }
        for Wire(a, b) in &mut fragment.wires {
            *a = *a + delta;
            *b = *b + delta;
        }
        circuit.nodes.extend(fragment.nodes);
        circuit.wires.extend(fragment.wires);
    }
}

impl Workbench {
    pub(in crate::workbench) fn selection(&self) -> Region {
        self.selected
            .map_or_else(|| self.region.clone(), Region::single)
    }

    pub(in crate::workbench) fn select_region(&mut self, region: Region) {
        match (region.nodes.as_slice(), region.wires.as_slice()) {
            ([index], []) => self.select(Some(Selected::Node(*index))),
            ([], [index]) => self.select(Some(Selected::Wire(*index))),
            _ => {
                self.select(None);
                self.region = region;
            }
        }
    }

    pub(in crate::workbench) fn has_selection(&self) -> bool {
        self.selected.is_some() || !self.region.is_empty()
    }

    pub(in crate::workbench) fn region_inspector(&self, ui: &mut Ui) {
        section(ui, "SELECTION");
        let nodes = self.region.nodes.len();
        let wires = self.region.wires.len();
        text(
            ui,
            format!(
                "{nodes} component{} · {wires} wire segment{}",
                if nodes == 1 { "" } else { "s" },
                if wires == 1 { "" } else { "s" },
            ),
            13.0,
            TEXT,
        );
    }

    pub(in crate::workbench) fn transform_region(&mut self, transform: Transform) {
        let region = self.selection();
        let motion = Motion::new(self.circuit(), &self.scene, &region);
        self.apply_region_motion(region, &motion, transform);
    }

    pub(in crate::workbench) fn apply_region_motion(
        &mut self,
        region: Region,
        motion: &Motion,
        transform: Transform,
    ) {
        let mut moved = Region::default();
        self.edit(|circuit| moved = motion.apply(circuit, region, transform));
        self.select_region(moved);
    }

    pub(in crate::workbench) fn insert_region(&mut self, fragment: Circuit, delta: Point) {
        self.change_tool(Tool::Select);
        let first_node = self.circuit().nodes.len();
        let mut first_wire = self.circuit().wires.len();
        self.edit_joining_wires(
            None,
            |circuit| Region::insert(circuit, fragment, delta),
            Some(&mut first_wire),
            Vec::new(),
        );
        self.select_region(Region {
            nodes: (first_node..self.circuit().nodes.len()).collect(),
            wires: (first_wire..self.circuit().wires.len()).collect(),
        });
    }

    pub(in crate::workbench) fn duplicate_selection(&mut self) {
        if self.has_selection() {
            let fragment = self.selection().fragment(self.circuit());
            self.insert_region(fragment, Point(GRID, GRID));
        }
    }

    pub(in crate::workbench) fn copy_selection(&self, ctx: &Context) -> bool {
        let Ok(text) = self.copy_fragment(&self.selection()) else {
            return false;
        };
        ctx.copy_text(text);
        true
    }

    pub(in crate::workbench) fn cut_selection(&mut self, ctx: &Context) {
        if self.copy_selection(ctx) {
            self.delete();
        }
    }

    pub(in crate::workbench) fn copy_fragment(&self, region: &Region) -> Result<String, String> {
        if region.is_empty() {
            return Err("Select at least one component or wire to copy.".into());
        }
        let mut fragment = region.fragment(self.visible_circuit());
        embed_modules(&mut fragment);
        let text = fragment.to_json();
        if text.len() as u64 > MAX_FILE_BYTES {
            return Err("The clipboard fragment exceeds the document size limit.".into());
        }
        Ok(format!("{CLIPBOARD_PREFIX}{text}"))
    }

    pub(in crate::workbench) fn paste_selection(&mut self, ctx: &Context, text: &str) {
        let at = self.canvas_bounds.and_then(|rect| {
            let pointer = ctx.input(|i| i.pointer.hover_pos()).filter(|&p| rect.contains(p))?;
            let view = View {
                origin: rect.center() + self.pan,
                zoom: self.zoom,
            };
            Some(view.world(pointer))
        });
        if let Err(error) = self.paste_fragment(text, at) {
            self.notice = Some(error);
        }
    }

    pub(in crate::workbench) fn paste_fragment(
        &mut self,
        text: &str,
        at: Option<Pos2>,
    ) -> Result<(), String> {
        let (fragment, delta) = self.prepare_paste(text, at)?;
        self.insert_region(fragment, delta);
        Ok(())
    }

    pub(super) fn prepare_paste(
        &self,
        text: &str,
        at: Option<Pos2>,
    ) -> Result<(Circuit, Point), String> {
        let text = clipboard_payload(text)?;
        let fragment =
            Circuit::from_json(text).map_err(|error| format!("Could not paste selection. {error}"))?;
        if fragment.analog.is_some() != self.circuit().analog.is_some() {
            return Err("Paste into a circuit of the same type.".into());
        }
        if fragment.nodes.is_empty() && fragment.wires.is_empty() {
            return Err("The clipboard fragment contains no components or wires.".into());
        }
        let delta = if let Some(at) = at {
            let offset = at - Scene::new(&fragment).bounds.center();
            if !offset.is_finite()
                || offset.x.abs().max(offset.y.abs()) > (2 * MAX_COORDINATE + i64::from(GRID)) as f32
            {
                return Err("The paste position is outside the circuit coordinate range.".into());
            }
            paint::snap_offset(offset)
        } else {
            Point(GRID, GRID)
        };
        let in_range = |Point(x, y)| {
            (i64::from(x) + i64::from(delta.0)).abs() <= MAX_COORDINATE
                && (i64::from(y) + i64::from(delta.1)).abs() <= MAX_COORDINATE
        };
        if !(fragment.nodes.iter().all(|node| in_range(node.pos))
            && fragment.wires.iter().all(|&Wire(a, b)| in_range(a) && in_range(b)))
        {
            return Err(
                "The paste would move components or wires outside the circuit coordinate range."
                    .into(),
            );
        }
        Ok((fragment, delta))
    }
}

/// A clipboard fragment has no source directory, so include its resolved definitions.
fn embed_modules(circuit: &mut Circuit) {
    fn visit(circuit: &mut Circuit, seen: &mut HashMap<*const Module, Arc<Module>>) {
        for node in &mut circuit.nodes {
            let Some(module) = &mut node.module else {
                continue;
            };
            if module.built_in {
                continue;
            }
            let key = Arc::as_ptr(module);
            *module = if let Some(copy) = seen.get(&key) {
                Arc::clone(copy)
            } else {
                let mut copy = (**module).clone();
                copy.embedded = true;
                visit(&mut copy.circuit, seen);
                let copy = Arc::new(copy);
                seen.insert(key, Arc::clone(&copy));
                copy
            };
        }
    }
    visit(circuit, &mut HashMap::new());
}

#[derive(Clone, Copy)]
pub(in crate::workbench) enum Transform {
    Translate(Point),
    Rotate {
        pivot: Point,
        turns: u8,
        delta: Point,
    },
}

impl Transform {
    // A rigid transform of one point uses O(1) time and space.
    fn point(self, point: Point) -> Point {
        match self {
            Self::Translate(delta) => point + delta,
            Self::Rotate {
                pivot,
                turns,
                delta,
            } => {
                let Point(x, y) = point - pivot;
                let rotated = if turns == 1 {
                    Point(y, -x)
                } else {
                    Point(-y, x)
                };
                pivot + rotated + delta
            }
        }
    }
}

pub(in crate::workbench) struct Motion {
    // The ends of each wire that is attached to the selection, with whether
    // each end moves. Unaffected wires keep their original representation.
    attached: HashMap<usize, Vec<(Point, bool)>>,
    bridges: BTreeSet<Point>,
}

impl Motion {
    pub(crate) fn new(circuit: &Circuit, scene: &Scene, region: &Region) -> Self {
        let mut moving = BTreeSet::new();
        let mut fixed_pins = BTreeSet::new();
        for index in 0..scene.parts.len() {
            let pins = scene.pins(index).iter().map(|&(_, point)| point);
            if region.contains(Selected::Node(index)) {
                moving.extend(pins);
            } else {
                fixed_pins.extend(pins);
            }
        }
        for (index, wire) in circuit.wires.iter().enumerate() {
            if region.contains(Selected::Wire(index)) {
                moving.extend([wire.0, wire.1]);
            }
        }
        let bridges: BTreeSet<_> = moving.intersection(&fixed_pins).copied().collect();
        let mut attached = HashMap::new();
        let moves = |point: Point| moving.contains(&point) && !fixed_pins.contains(&point);
        // Wires connect at their ends, so a wire follows the selection only
        // by an end.
        for (index, &wire) in circuit.wires.iter().enumerate() {
            if !region.contains(Selected::Wire(index)) {
                let (move_a, move_b) = (moves(wire.0), moves(wire.1));
                if move_a || move_b {
                    attached.insert(index, vec![(wire.0, move_a), (wire.1, move_b)]);
                }
            }
        }
        Self { attached, bridges }
    }

    pub(crate) fn segments(
        &self,
        region: &Region,
        index: usize,
        wire: Wire,
        transform: Transform,
        mut emit: impl FnMut(Wire),
    ) {
        if region.contains(Selected::Wire(index)) {
            emit(Wire(transform.point(wire.0), transform.point(wire.1)));
        } else if let Some(path) = self.attached.get(&index) {
            for pair in path.windows(2) {
                let [(a, move_a), (b, move_b)] = [pair[0], pair[1]];
                let a_next = if move_a { transform.point(a) } else { a };
                let b_next = if move_b { transform.point(b) } else { b };
                if move_a == move_b || (a.0 != b.0 && a.1 != b.1) {
                    if a_next != b_next {
                        emit(Wire(a_next, b_next));
                    }
                } else {
                    // Keep the original direction at the fixed end of an orthogonal wire.
                    let (fixed, moved) = if move_a {
                        (b_next, a_next)
                    } else {
                        (a_next, b_next)
                    };
                    dogleg(fixed, moved, a.1 == b.1, &mut emit);
                }
            }
        } else {
            emit(wire);
        }
    }

    pub(crate) fn bridge_segments(&self, transform: Transform, mut emit: impl FnMut(Point, Wire)) {
        for &point in &self.bridges {
            dogleg(point, transform.point(point), true, |wire| {
                emit(point, wire)
            });
        }
    }

    pub(crate) fn apply(
        &self,
        circuit: &mut Circuit,
        mut region: Region,
        transform: Transform,
    ) -> Region {
        for &index in &region.nodes {
            let node = &mut circuit.nodes[index];
            node.pos = transform.point(node.pos);
            if let Transform::Rotate { turns, .. } = transform {
                node.rotation = (node.rotation + turns) % 4;
            }
        }
        let mut selected_wires = Vec::with_capacity(region.wires.len());
        let original_wires = std::mem::take(&mut circuit.wires);
        circuit.wires.reserve(original_wires.len());
        for (index, wire) in original_wires.into_iter().enumerate() {
            if region.contains(Selected::Wire(index)) {
                selected_wires.push(circuit.wires.len());
            }
            self.segments(&region, index, wire, transform, |wire| {
                circuit.wires.push(wire)
            });
        }
        self.bridge_segments(transform, |_, wire| circuit.wires.push(wire));
        region.wires = selected_wires;
        region
    }
}

fn dogleg(a: Point, b: Point, horizontal_first: bool, mut emit: impl FnMut(Wire)) {
    let bend = if horizontal_first {
        Point(b.0, a.1)
    } else {
        Point(a.0, b.1)
    };
    if a != bend {
        emit(Wire(a, bend));
    }
    if bend != b {
        emit(Wire(bend, b));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wire_follows_a_moved_wire_only_from_a_shared_end() {
        for analog in [false, true] {
            let empty = if analog {
                Circuit::analog_circuit()
            } else {
                Circuit::default()
            };
            // A wire end that rests on the middle of another wire is not connected.
            let resting = [
                Wire(Point(0, 0), Point(120, 0)),
                Wire(Point(60, 0), Point(60, 40)),
            ];
            let mut circuit = empty.clone();
            circuit.wires.extend(resting);
            let region = Region::single(Selected::Wire(0));
            let motion = Motion::new(&circuit, &Scene::new(&circuit), &region);
            let moved = motion.apply(&mut circuit, region, Transform::Translate(Point(0, -80)));
            assert_eq!(moved.wires, [0]);
            assert_eq!(
                circuit.wires,
                [Wire(Point(0, -80), Point(120, -80)), resting[1]]
            );

            // Split at the junction, the stub stretches to stay connected.
            let mut circuit = empty;
            circuit.wires.extend(resting);
            assert!(circuit.join_contacts());
            let region = Region {
                nodes: Vec::new(),
                wires: vec![0, 1],
            };
            let motion = Motion::new(&circuit, &Scene::new(&circuit), &region);
            motion.apply(&mut circuit, region, Transform::Translate(Point(0, -80)));
            assert_eq!(
                circuit.wires,
                [
                    Wire(Point(0, -80), Point(60, -80)),
                    Wire(Point(60, -80), Point(120, -80)),
                    Wire(Point(60, 40), Point(60, -80)),
                ]
            );
        }
    }
}
