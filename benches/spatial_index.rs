//! BoundsIndex vs rstar on representative small and large schematics.
//!
//! Issue #15: compare the canvas spatial index with the rstar R-tree on the
//! same rectangles, measuring construction, rebuild, query latency and
//! retained memory, and verify the candidate sets and hit order match the
//! baseline exactly. The rstar query path filters through the same
//! `Rect::intersects` predicate and sorts by index, which is what a real
//! switch would have to do to preserve which item a click selects; both
//! predicates are inclusive (`<=`), so the filter guards against
//! envelope-conversion drift rather than correcting a mismatch.
//!
//! Run with:
//!
//! ```sh
//! cargo bench --locked --bench spatial_index
//! ```

use eframe::egui::{Rect, pos2, vec2};
use logic_workbench::circuit::{Circuit, Kind, Node, Point, Wire};
use logic_workbench::scene::{BoundsIndex, Scene};
use rstar::{AABB, RTree, RTreeObject};
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

const SAMPLES: usize = 9;

static ALLOCATED: AtomicUsize = AtomicUsize::new(0);
static DEALLOCATED: AtomicUsize = AtomicUsize::new(0);

struct CountingAllocator;

// SAFETY: every allocation and deallocation is forwarded to the system
// allocator with the caller's layout; the counters only record sizes.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the allocation is forwarded to the system allocator, and
        // the counter only records its size when the pointer is non-null.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            ALLOCATED.fetch_add(layout.size(), Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: the pointer and layout come from a matching `alloc` call
        // on this allocator, so forwarding the deallocation is sound.
        unsafe { System.dealloc(pointer, layout) };
        DEALLOCATED.fetch_add(layout.size(), Ordering::Relaxed);
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// Heap bytes still retained after `build` returns. The built index stays
/// alive until the counters are read, so its own allocations are included.
fn retained_bytes<T>(build: impl FnOnce() -> T) -> usize {
    ALLOCATED.store(0, Ordering::Relaxed);
    DEALLOCATED.store(0, Ordering::Relaxed);
    let built = build();
    let retained = ALLOCATED.load(Ordering::Relaxed) - DEALLOCATED.load(Ordering::Relaxed);
    drop(built);
    retained
}

fn measure(name: &str, nodes: usize, updates: usize, mut action: impl FnMut()) {
    action();
    let mut timings = [0.0; SAMPLES];
    for time in &mut timings {
        let started = Instant::now();
        for _ in 0..updates {
            action();
        }
        *time = started.elapsed().as_secs_f64() * 1e9 / updates as f64;
    }
    timings.sort_by(f64::total_cmp);
    println!(
        "{name:<22} {nodes:>6} {updates:>8} {:>11.1} {:>13.1}  [{:.1}, {:.1}]",
        0.0,
        timings[SAMPLES / 2],
        timings[0],
        timings[SAMPLES - 1],
    );
}

/// One indexed rectangle, for the rstar side of the comparison.
#[derive(Clone, Copy, PartialEq)]
struct IndexedRect {
    index: usize,
    envelope: AABB<[f32; 2]>,
}

impl IndexedRect {
    fn new(index: usize, rect: Rect) -> Self {
        Self {
            index,
            envelope: AABB::from_corners([rect.min.x, rect.min.y], [rect.max.x, rect.max.y]),
        }
    }
}

impl RTreeObject for IndexedRect {
    type Envelope = AABB<[f32; 2]>;

    fn envelope(&self) -> Self::Envelope {
        self.envelope
    }
}

fn rstar_tree(rects: &[Rect]) -> RTree<IndexedRect> {
    let items: Vec<_> = rects
        .iter()
        .enumerate()
        .map(|(index, &rect)| IndexedRect::new(index, rect))
        .collect();
    RTree::bulk_load(items)
}

/// rstar candidates for `area`, in the same ascending index order
/// `BoundsIndex::candidates` returns, so hit order is preserved.
///
/// Note: `locate_in_envelope` selects only envelopes *contained* in the
/// query, which drops items that merely cross its edge; the intersecting
/// variant is the one that matches `Rect::intersects`.
fn rstar_candidates(tree: &RTree<IndexedRect>, rects: &[Rect], area: Rect) -> Vec<usize> {
    let envelope = AABB::from_corners([area.min.x, area.min.y], [area.max.x, area.max.y]);
    let mut found: Vec<usize> = tree
        .locate_in_envelope_intersecting(&envelope)
        .map(|item| item.index)
        .filter(|&index| rects[index].intersects(area))
        .collect();
    found.sort_unstable();
    found
}

/// The candidate sets and their order must agree exactly on every query.
///
/// `BoundsIndex::candidates` returns a superset: below the index threshold
/// it returns every item, and above it whole leaves whose branch bounds
/// intersect the area, so callers filter by the exact predicate themselves
/// (the existing `spatial_candidates_preserve_order_and_include_crossing_geometry`
/// test does the same). The comparison is therefore against the filtered
/// baseline set, and the totals show how much of the baseline's candidate
/// list the exact predicate discards.
fn verify(rects: &[Rect], queries: &[Rect]) -> (usize, usize) {
    let bounds = BoundsIndex::new(rects.len(), |index| rects[index]);
    let tree = rstar_tree(rects);
    let mut raw_total = 0;
    let mut exact_total = 0;
    for &area in queries {
        let raw: Vec<_> = bounds.candidates(area).collect();
        let expected: Vec<_> = raw
            .iter()
            .copied()
            .filter(|&index| rects[index].intersects(area))
            .collect();
        let actual = rstar_candidates(&tree, rects, area);
        assert_eq!(actual, expected, "candidate mismatch for {area:?}");
        raw_total += raw.len();
        exact_total += expected.len();
    }
    (raw_total, exact_total)
}

struct Fixture {
    name: &'static str,
    nodes: usize,
    parts: Vec<Rect>,
    wires: Vec<Rect>,
}

fn schematic(rows: i32, columns: i32) -> Circuit {
    let mut circuit = Circuit::default();
    for row in 0..rows {
        for column in 0..columns {
            let start = Point(column * 480, row * 200);
            circuit.nodes.extend([
                Node::new(Kind::Input, start, "Input"),
                Node::new(Kind::Not, start + Point(120, 0), "Inverter"),
                Node::new(Kind::Output, start + Point(280, 0), "Output"),
            ]);
            circuit.wires.extend([
                Wire(start, start + Point(120, 0)),
                Wire(start + Point(200, 0), start + Point(280, 0)),
            ]);
        }
    }
    circuit
}

fn fixture(name: &'static str, rows: i32, columns: i32) -> Fixture {
    let circuit = schematic(rows, columns);
    let scene = Scene::new(&circuit);
    let parts = scene.parts.iter().map(|part| part.extent).collect();
    Fixture {
        name,
        nodes: circuit.nodes.len(),
        parts,
        wires: scene.wires.clone(),
    }
}

/// Deterministic query rects: viewport windows plus hit-test point queries
/// at part centres and at empty canvas points.
fn query_rects(rects: &[Rect]) -> Vec<Rect> {
    let extent = rects
        .iter()
        .fold(Rect::NOTHING, |extent, &rect| extent.union(rect));
    let mut queries = Vec::new();
    for row in 0..2 {
        for column in 0..2 {
            let min = pos2(
                extent.min.x + column as f32 * extent.width() / 2.0,
                extent.min.y + row as f32 * extent.height() / 2.0,
            );
            queries.push(Rect::from_min_size(min, vec2(420.0, 200.0)));
        }
    }
    for rect in rects.iter().step_by(7) {
        queries.push(Rect::from_pos(rect.center()).expand(5.0));
    }
    for rect in rects.iter().step_by(11) {
        queries.push(Rect::from_pos(rect.center() + vec2(90.0, 60.0)).expand(5.0));
    }
    queries
}

fn compare_index(name: &str, nodes: usize, rects: &[Rect], updates: usize) {
    let queries = query_rects(rects);
    let (raw_total, exact_total) = verify(rects, &queries);
    println!(
        "{name}-candidates {} queries bounds-raw {raw_total} exact {exact_total}",
        queries.len()
    );
    let count = rects.len();

    measure(&format!("{name}-build-bounds"), nodes, updates, || {
        black_box(BoundsIndex::new(count, |index| black_box(rects[index])));
    });
    measure(&format!("{name}-build-rstar"), nodes, updates, || {
        black_box(rstar_tree(black_box(rects)));
    });

    let mut edited = rects.to_vec();
    edited[count / 2] = edited[count / 2].translate(vec2(20.0, 0.0));
    measure(&format!("{name}-rebuild-bounds"), nodes, updates, || {
        black_box(BoundsIndex::new(count, |index| black_box(edited[index])));
    });
    measure(&format!("{name}-rebuild-rstar"), nodes, updates, || {
        black_box(rstar_tree(black_box(&edited)));
    });

    // One rectangle changes: BoundsIndex has no incremental update, so its
    // rebuild is a full build; rstar removes the old entry and inserts the
    // new one, toggling back on the next call.
    let old = IndexedRect::new(count / 2, rects[count / 2]);
    let new = IndexedRect::new(count / 2, edited[count / 2]);
    let mut current = old;
    let mut tree = rstar_tree(rects);
    measure(&format!("{name}-update-bounds"), nodes, updates, || {
        black_box(BoundsIndex::new(count, |index| black_box(edited[index])));
    });
    measure(&format!("{name}-update-rstar"), nodes, 8192, || {
        let next = if current == old { new } else { old };
        let _ = tree.remove(&current);
        tree.insert(next);
        current = next;
        black_box(&tree);
    });

    // The query delivers the exact ordered set on both sides: BoundsIndex
    // callers filter the candidate superset by the same predicate, so the
    // baseline side pays that filter here too.
    let bounds = BoundsIndex::new(count, |index| rects[index]);
    let tree = rstar_tree(rects);
    let mut round = 0;
    measure(&format!("{name}-query-bounds"), nodes, 8192, || {
        let area = queries[round % queries.len()];
        round += 1;
        black_box(
            bounds
                .candidates(black_box(area))
                .filter(|&index| rects[index].intersects(area))
                .count(),
        );
    });
    let mut round = 0;
    measure(&format!("{name}-query-rstar"), nodes, 8192, || {
        let area = queries[round % queries.len()];
        round += 1;
        black_box(rstar_candidates(&tree, rects, black_box(area)).len());
    });

    let bounds_bytes = retained_bytes(|| BoundsIndex::new(count, |index| rects[index]));
    let rstar_bytes = retained_bytes(|| rstar_tree(rects));
    println!("{name}-memory {count} items bounds {bounds_bytes} bytes rstar {rstar_bytes} bytes");
}

fn main() {
    println!("{} · {SAMPLES} samples per fixture", std::env::consts::ARCH);
    for (name, rows, columns, updates) in [
        ("spatial-tiny", 4, 4, 512),
        ("spatial-small", 16, 16, 192),
        ("spatial-large", 64, 64, 32),
    ] {
        let fixture = fixture(name, rows, columns);
        println!(
            "{}: {} nodes, {} parts, {} wires",
            fixture.name,
            fixture.nodes,
            fixture.parts.len(),
            fixture.wires.len()
        );
        compare_index("spatial-parts", fixture.nodes, &fixture.parts, updates);
        compare_index("spatial-wires", fixture.nodes, &fixture.wires, updates);
    }
}
