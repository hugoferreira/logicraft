use crate::circuit::{Circuit, Kind, Node, Pin, Point, Signal};
use crate::render::paint::{self, View};
use eframe::egui::emath::TSTransform;
use eframe::egui::epaint::{TessellationOptions, Tessellator};
use eframe::egui::{self, Mesh, Painter, Pos2, Rect, Shape, Vec2, pos2, vec2};
use std::cell::RefCell;
use std::ops::Range;
use std::sync::Arc;

const MAP_WIRE_BUDGET: usize = 1_500;
const MAP_COMPONENT_BUDGET: usize = 1_000;
const MAP_SMALL_SCENE_LIMIT: usize = 64;
const MAP_DETAIL_GRID_POINTS: f32 = 2.0;

pub struct PartGeometry {
    pub body: Rect,
    pub extent: Rect,
    pin_range: Range<usize>,
    pub primary_pin: Option<Point>,
    pub label_chars: usize,
}

impl PartGeometry {
    pub fn visible(&self, view: &View, clip: Rect, offset: Vec2, detailed: bool) -> bool {
        let margin = if detailed {
            caption_margin(self.label_chars, view.zoom)
        } else {
            vec2(3.0, 3.0)
        };
        clip.intersects(
            view.project_rect(self.extent.translate(offset))
                .expand2(margin),
        )
    }
}

fn caption_margin(label_chars: usize, zoom: f32) -> Vec2 {
    // Symbols and pin leads use world bounds. Captions use screen-space font sizes.
    vec2(
        (label_chars as f32 * (17.0 * zoom).clamp(12.0, 45.0)).max(84.0),
        44.0,
    )
}

pub struct Scene {
    pub bounds: Rect,
    pub parts: Vec<PartGeometry>,
    pub wires: Vec<Rect>,
    pub junctions: Vec<(Point, usize)>,
    pub signals: Vec<usize>,
    pub timing: Vec<usize>,
    pins: Vec<(Pin, Point)>,
    max_label_chars: usize,
    part_index: BoundsIndex,
    wire_index: BoundsIndex,
    junction_index: BoundsIndex,
    map: RefCell<Option<MapMesh>>,
}

struct MapMesh {
    projection: TSTransform,
    pixels_per_point: f32,
    mesh: Arc<Mesh>,
}

impl Scene {
    pub fn new(circuit: &Circuit) -> Self {
        let mut bounds = Rect::NOTHING;
        let mut signals = Vec::new();
        let mut timing = Vec::new();
        let mut pins = Vec::new();
        let parts: Vec<_> = circuit
            .nodes
            .iter()
            .enumerate()
            .map(|(index, node)| {
                if node.kind.shows_live_signal() {
                    signals.push(index);
                }
                if node.kind.has_automatic_trace() {
                    timing.push(index);
                }
                let body = paint::node_rect(&View::WORLD, node);
                bounds = bounds.union(body);
                let mut extent = body;
                let pin_start = pins.len();
                pins.extend(node.positioned_pins().inspect(|&(_, point)| {
                    extent.extend_with(world_pos(point));
                }));
                let pin_range = pin_start..pins.len();
                let part_pins = &pins[pin_range.clone()];
                let primary_pin = part_pins
                    .iter()
                    .find(|(pin, _)| pin.output)
                    .or_else(|| part_pins.first())
                    .map(|(_, point)| *point);
                PartGeometry {
                    body,
                    extent,
                    pin_range,
                    primary_pin,
                    label_chars: node.display_label().chars().count(),
                }
            })
            .collect();
        let mut endpoints = Vec::with_capacity(circuit.wires.len() * 2);
        let wires: Vec<_> = circuit
            .wires
            .iter()
            .map(|wire| {
                endpoints.extend([wire.0, wire.1]);
                let extent = Rect::from_two_pos(world_pos(wire.0), world_pos(wire.1));
                bounds = bounds.union(extent);
                extent
            })
            .collect();
        endpoints.sort_unstable();
        let mut pin_points: Vec<Point> = pins.iter().map(|&(_, point)| point).collect();
        pin_points.sort_unstable();
        // A junction is where wires meet at their ends. Its count is the wire
        // ends and pins that share the point, so a pin that taps a wire run
        // counts as a third branch. A wire that only rests on another wire
        // shares no end with it and gets no junction.
        let junctions: Vec<_> = endpoints
            .chunk_by(|a, b| a == b)
            .filter_map(|group| {
                let point = group[0];
                let pins = pin_points.partition_point(|&pin| pin <= point)
                    - pin_points.partition_point(|&pin| pin < point);
                let count = group.len() + pins;
                (group.len() >= 2 || count >= 3).then_some((point, count))
            })
            .collect();
        let part_index = BoundsIndex::new(parts.len(), |index| parts[index].extent);
        let wire_index = BoundsIndex::new(wires.len(), |index| wires[index]);
        let junction_index = BoundsIndex::new(junctions.len(), |index| {
            Rect::from_pos(world_pos(junctions[index].0))
        });
        let max_label_chars = parts.iter().map(|part| part.label_chars).max().unwrap_or(0);
        Self {
            bounds,
            parts,
            wires,
            junctions,
            signals,
            timing,
            pins,
            max_label_chars,
            part_index,
            wire_index,
            junction_index,
            map: RefCell::default(),
        }
    }

    pub fn pins(&self, index: usize) -> &[(Pin, Point)] {
        &self.pins[self.parts[index].pin_range.clone()]
    }

    pub fn parts_in(&self, area: Rect) -> Candidates {
        self.part_index.candidates(area)
    }

    pub fn drawn_parts(&self, area: Rect, zoom: f32) -> Candidates {
        let margin = caption_margin(self.max_label_chars, zoom);
        self.parts_in(area.expand2(margin / zoom))
    }

    pub fn wires_in(&self, area: Rect) -> Candidates {
        self.wire_index.candidates(area)
    }

    pub fn junctions_in(&self, area: Rect) -> Candidates {
        self.junction_index.candidates(area)
    }

    pub fn map_mesh(&self, painter: &Painter, circuit: &Circuit, view: &View) -> Arc<Mesh> {
        let pixels_per_point = painter.pixels_per_point();
        let projection = TSTransform::new(view.origin.to_vec2(), view.zoom);
        let mut cached = self.map.borrow_mut();
        if let Some(entry) = &*cached
            && entry.projection == projection
            && entry.pixels_per_point == pixels_per_point
        {
            return Arc::clone(&entry.mesh);
        }
        let mut mesh = Mesh::default();
        let wire_stride = circuit.wires.len().div_ceil(MAP_WIRE_BUDGET).max(1);
        let node_stride = self.parts.len().div_ceil(MAP_COMPONENT_BUDGET).max(1);
        // Once a grid interval is only a couple of points wide, internal
        // symbol details run together. Keep the same scale in the dense view.
        let detailed = view.zoom * crate::circuit::GRID as f32 >= MAP_DETAIL_GRID_POINTS
            || self.parts.len() <= MAP_SMALL_SCENE_LIMIT;
        let nodes = circuit.nodes.iter().step_by(node_stride);
        if detailed {
            map_symbols(
                painter,
                nodes.clone().filter(|node| node.kind == Kind::Rectangle),
                projection,
                &mut mesh,
            );
        }
        for wire in circuit.wires.iter().step_by(wire_stride) {
            let from = view.at(wire.0);
            let to = view.at(wire.1);
            let normal = (to - from).normalized().rot90() * 0.35;
            let base = mesh.vertices.len() as u32;
            for point in [from + normal, to + normal, to - normal, from - normal] {
                mesh.colored_vertex(point, paint::DIM);
            }
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base, base + 2, base + 3);
        }
        if detailed {
            map_symbols(
                painter,
                nodes.filter(|node| !matches!(node.kind, Kind::Rectangle | Kind::Note)),
                projection,
                &mut mesh,
            );
        } else {
            for (node, part) in circuit.nodes.iter().zip(&self.parts).step_by(node_stride) {
                if !matches!(node.kind, Kind::Rectangle | Kind::Note) {
                    mesh.add_colored_rect(view.project_rect(part.body), paint::BLUE);
                }
            }
        }
        let mesh = Arc::new(mesh);
        *cached = Some(MapMesh {
            projection,
            pixels_per_point,
            mesh: Arc::clone(&mesh),
        });
        mesh
    }
}

fn map_symbols<'a>(
    painter: &Painter,
    nodes: impl Iterator<Item = &'a Node>,
    projection: TSTransform,
    mesh: &mut Mesh,
) {
    let mut nodes = nodes.peekable();
    if nodes.peek().is_none() {
        return;
    }
    let ctx = painter.ctx();
    let layer = egui::LayerId::new(
        egui::Order::Background,
        egui::Id::unique("map symbol capture"),
    );
    let capture = Painter::new(ctx.clone(), layer, Rect::EVERYTHING);
    // Render at unit scale, then project the finished shapes. Drawing directly
    // at map zoom would apply the canvas's minimum sizes for strokes and pins.
    for node in nodes {
        if matches!(node.kind, Kind::Analog(_)) {
            paint::analog_node(
                &capture,
                &View::WORLD,
                node,
                false,
                node.initial,
                None,
                |_, _| (paint::MUTED, None),
            );
        } else {
            paint::node(
                &capture,
                &View::WORLD,
                node,
                Signal::Z,
                paint::NodeStyle::default(),
                |_| Signal::Z,
            );
        }
    }
    let list = ctx.graphics_mut(|layers| std::mem::take(layers.entry(layer)));
    let options = TessellationOptions {
        round_line_segments_to_pixels: false,
        round_rects_to_pixels: false,
        prerasterized_discs: false,
        ..Default::default()
    };
    let mut tessellator = Tessellator::new(painter.pixels_per_point(), options, [1, 1], vec![]);
    for entry in list.all_entries() {
        if matches!(entry.shape, Shape::Text(_)) {
            continue;
        }
        let mut shape = entry.shape.clone();
        shape.transform(projection);
        tessellator.tessellate_shape(shape, mesh);
    }
}

pub fn world_pos(point: Point) -> Pos2 {
    pos2(point.0 as f32, point.1 as f32)
}

const INDEX_THRESHOLD: usize = 128;
const LEAF_SIZE: usize = 12;

/// A static spatial index over item bounds, built once per scene.
///
/// Items below [`INDEX_THRESHOLD`] are not indexed: [`Self::candidates`]
/// returns them all in order and callers scan linearly.
#[derive(Default)]
pub struct BoundsIndex {
    length: usize,
    order: Vec<usize>,
    branches: Vec<BoundsBranch>,
}

struct BoundsBranch {
    bounds: Rect,
    escape: usize,
    leaf: std::ops::Range<usize>,
}

impl BoundsIndex {
    /// Builds the index over `length` items.
    ///
    /// Complexity: `O(n log n)` expected time and `O(n)` auxiliary space
    /// for `n = length` at or above [`INDEX_THRESHOLD`], from the median
    /// partition at each of `O(log n)` tree levels; `O(1)` time and no
    /// allocation below the threshold. Retained memory is `O(n)`.
    pub fn new(length: usize, bounds: impl Fn(usize) -> Rect) -> Self {
        if length < INDEX_THRESHOLD {
            return Self {
                length,
                ..Self::default()
            };
        }
        let mut order: Vec<_> = (0..length).collect();
        let centers: Vec<_> = (0..length).map(|index| bounds(index).center()).collect();
        let mut branches = Vec::new();
        Self::build(&mut branches, &mut order, 0, &bounds, &centers);
        Self {
            length,
            order,
            branches,
        }
    }

    fn build(
        branches: &mut Vec<BoundsBranch>,
        order: &mut [usize],
        start: usize,
        bounds: &impl Fn(usize) -> Rect,
        centers: &[Pos2],
    ) {
        let extent = order
            .iter()
            .fold(Rect::NOTHING, |extent, &entry| extent.union(bounds(entry)));
        let index = branches.len();
        branches.push(BoundsBranch {
            bounds: extent,
            escape: index + 1,
            leaf: start..start,
        });
        if order.len() <= LEAF_SIZE {
            branches[index].leaf = start..start + order.len();
            return;
        }
        let horizontal = extent.width() >= extent.height();
        let middle = order.len() / 2;
        order.select_nth_unstable_by(middle, |&a, &b| {
            let axis = |entry| {
                let center: Pos2 = centers[entry];
                if horizontal { center.x } else { center.y }
            };
            axis(a).total_cmp(&axis(b)).then_with(|| a.cmp(&b))
        });
        let (left, right) = order.split_at_mut(middle);
        Self::build(branches, left, start, bounds, centers);
        Self::build(branches, right, start + middle, bounds, centers);
        branches[index].escape = branches.len();
    }

    /// Candidate indices for `area`, in ascending index order.
    ///
    /// Candidates are a superset of the items whose bounds intersect `area`:
    /// whole leaves are returned when their branch bounds intersect, and
    /// below [`INDEX_THRESHOLD`] every index is returned. Callers filter by
    /// the exact predicate they need.
    ///
    /// Complexity: `O(n)` worst-case time for `n` indexed items (every
    /// branch visited when `area` covers the scene), `O(k log k)` to sort
    /// the `k` candidates found, and `O(k)` space for the candidate list
    /// handed back to the caller.
    pub fn candidates(&self, area: Rect) -> Candidates {
        if self
            .branches
            .first()
            .is_none_or(|root| area.contains_rect(root.bounds))
        {
            return Candidates::All(0..self.length);
        }
        let mut found = Vec::new();
        let mut index = 0;
        while let Some(branch) = self.branches.get(index) {
            if branch.bounds.intersects(area) {
                found.extend_from_slice(&self.order[branch.leaf.clone()]);
                index += 1;
            } else {
                index = branch.escape;
            }
        }
        found.sort_unstable();
        Candidates::Indexed(found.into_iter())
    }
}

pub enum Candidates {
    All(std::ops::Range<usize>),
    Indexed(std::vec::IntoIter<usize>),
}

impl Iterator for Candidates {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        match self {
            Self::All(range) => range.next(),
            Self::Indexed(indices) => indices.next(),
        }
    }
}

impl DoubleEndedIterator for Candidates {
    fn next_back(&mut self) -> Option<usize> {
        match self {
            Self::All(range) => range.next_back(),
            Self::Indexed(indices) => indices.next_back(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junctions_count_shared_endpoints_and_skip_interior_crossings() {
        use crate::circuit::Wire;

        let center = Point(-20, 0);
        let lower = Point(-20, 20);
        let circuit = Circuit {
            wires: vec![
                Wire(Point(-40, 0), center),
                Wire(center, Point(40, 0)),
                Wire(center, lower),
                Wire(Point(20, -20), Point(20, 20)),
                Wire(lower, Point(20, 20)),
            ],
            ..Default::default()
        };
        let scene = Scene::new(&circuit);
        assert_eq!(
            scene.junctions,
            [(center, 3), (lower, 2), (Point(20, 20), 2)]
        );
    }

    #[test]
    fn a_pin_that_taps_a_wire_run_is_a_junction_only_once_the_wire_is_split() {
        use crate::circuit::{Kind, Wire};

        let tap = Point(60, 0);
        let mut circuit = Circuit {
            nodes: vec![Node::new(Kind::Output, tap, "Y")],
            wires: vec![Wire(Point(0, 0), Point(120, 0))],
            ..Default::default()
        };
        assert!(Scene::new(&circuit).junctions.is_empty());
        assert!(circuit.join_contacts());
        assert_eq!(Scene::new(&circuit).junctions, [(tap, 3)]);
    }

    #[test]
    fn navigation_map_reuses_symbol_geometry_and_invalidates_on_rescale() {
        let mut circuit = Circuit::analog_circuit();
        circuit.nodes.push(Node::new(
            Kind::Analog(crate::analog::Part::OpAmp),
            Point(40, 40),
            "Amplifier",
        ));
        let scene = Scene::new(&circuit);
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut view = View {
                origin: pos2(20.0, 20.0),
                zoom: 0.25,
            };
            let mesh = scene.map_mesh(ui.painter(), &circuit, &view);
            assert!(mesh.vertices.len() > 4);
            assert!(mesh.is_valid());
            assert!(Arc::ptr_eq(
                &mesh,
                &scene.map_mesh(ui.painter(), &circuit, &view)
            ));
            view.zoom *= 2.0;
            let larger = scene.map_mesh(ui.painter(), &circuit, &view);
            assert!(!Arc::ptr_eq(&mesh, &larger));
            assert!(larger.calc_bounds().width() > mesh.calc_bounds().width());
        });
        output.textures_delta.clear();
        // Captured world-size text and shapes must never leak onto the canvas.
        assert!(output.shapes.is_empty());
    }

    #[test]
    fn dense_navigation_map_does_not_pad_component_sizes() {
        let mut circuit = Circuit::default();
        for index in 0..65 {
            let kind = if index % 2 == 0 {
                Kind::Input
            } else {
                Kind::And
            };
            circuit
                .nodes
                .push(Node::new(kind, Point(index * 80, 0), ""));
        }
        let scene = Scene::new(&circuit);
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let view = View {
                origin: pos2(20.0, 20.0),
                zoom: 0.05,
            };
            let mesh = scene.map_mesh(ui.painter(), &circuit, &view);
            assert_eq!(mesh.vertices.len(), scene.parts.len() * 4);
            for (vertices, part) in mesh.vertices.as_chunks::<4>().0.iter().zip(&scene.parts) {
                let positions = [
                    vertices[0].pos,
                    vertices[1].pos,
                    vertices[2].pos,
                    vertices[3].pos,
                ];
                let actual = Rect::from_points(&positions);
                assert_eq!(actual, view.project_rect(part.body));
            }
        });
        output.textures_delta.clear();
    }

    #[test]
    fn spatial_candidates_preserve_order_and_include_crossing_geometry() {
        let mut rectangles: Vec<_> = (0..512)
            .map(|index| Rect::from_min_size(pos2(index as f32 * 40.0, 10.0), vec2(16.0, 8.0)))
            .collect();
        rectangles.push(Rect::from_min_max(pos2(0.0, 0.0), pos2(20000.0, 0.0)));
        let query = Rect::from_min_max(pos2(120.0, -5.0), pos2(200.0, 12.0));
        let expected: Vec<_> = (0..rectangles.len())
            .filter(|&index| rectangles[index].intersects(query))
            .collect();
        let index = BoundsIndex::new(rectangles.len(), |index| rectangles[index]);
        let candidates: Vec<_> = index.candidates(query).collect();
        assert!(candidates.len() < rectangles.len() / 4);
        assert_eq!(
            candidates
                .into_iter()
                .filter(|&index| rectangles[index].intersects(query))
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(index.candidates(Rect::EVERYTHING).count(), rectangles.len());
    }
}
