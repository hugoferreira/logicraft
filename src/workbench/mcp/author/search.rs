//! Build and rank complete placements while preserving the declared net graph.

use super::placement::{Gaps, LayoutPart, Placement, place};
use super::wiring::{Net, NetGraph, route_nets, terminal, verify_nets};
use crate::circuit::{Circuit, GRID};
use crate::workbench::{lint, routing};
use routing::RoutePriority;

pub(super) struct Draft {
    pub(super) circuit: Circuit,
    pub(super) review: Result<Review, Blocked>,
}

pub(super) enum Blocked {
    Placement(lint::Finding),
    Net(String),
}

pub(super) struct Review {
    pub(super) net_mismatch: Option<String>,
    pub(super) findings: Vec<lint::Finding>,
    pub(super) metrics: lint::Metrics,
}

pub(super) fn build(
    mut circuit: Circuit,
    layout: &[LayoutPart],
    graph: &NetGraph,
    gaps: Gaps,
    fallback_gap: i32,
) -> Result<Draft, String> {
    let mut blocked = place_and_route(&mut circuit, layout, &graph.nets, gaps, Placement::Compact)?;
    let compact_span = horizontal_span(&circuit);
    if blocked.is_some() && layout.iter().any(|part| part.exact.is_none()) {
        // Allow a roomier uniform pass when the compact pass cannot route.
        blocked = place_and_route(
            &mut circuit,
            layout,
            &graph.nets,
            Gaps {
                column: fallback_gap,
                ..gaps
            },
            Placement::Uniform,
        )?;
    }

    let review = match blocked {
        Some(blocked) => Err(blocked),
        None => Ok(Review {
            net_mismatch: verify_nets(&circuit, &graph.assignments).err(),
            findings: lint::lint(&circuit),
            metrics: lint::metrics(&circuit),
        }),
    };
    let draft = Draft { circuit, review };
    let terminal_count: usize = graph.nets.iter().map(|net| net.terminals.len()).sum();
    let can_reorder_pins = graph.automatic.iter().any(|group| group.len() >= 2);
    if draft.circuit.nodes.len() <= 64
        && terminal_count <= 128
        && (draft.circuit.nodes.len() <= 16 || can_reorder_pins)
        && let Some(better) = optimize(&draft, layout, graph, gaps, compact_span)
    {
        return Ok(better);
    }
    Ok(draft)
}

fn place_and_route(
    circuit: &mut Circuit,
    layout: &[LayoutPart],
    nets: &[Net],
    gaps: Gaps,
    placement: Placement,
) -> Result<Option<Blocked>, String> {
    circuit.wires.clear();
    place(circuit, layout, nets, gaps, placement)?;
    if let Some(finding) = lint::lint(circuit)
        .into_iter()
        .find(|finding| finding.rule.is_error())
    {
        return Ok(Some(Blocked::Placement(finding)));
    }
    Ok(route_nets(circuit, nets.iter(), RoutePriority::Balanced)
        .err()
        .map(|net| Blocked::Net(net.id.clone())))
}

fn horizontal_span(circuit: &Circuit) -> i32 {
    let mut columns = circuit.nodes.iter().map(|node| node.pos.0);
    let first = columns.next().unwrap_or(0);
    let (left, right) = columns.fold((first, first), |(left, right), x| {
        (left.min(x), right.max(x))
    });
    right - left
}

/// Field order implements the routing quality priority.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct LayoutScore {
    crossings: usize,
    warnings: usize,
    span: i32,
    bends: usize,
    wire_length: i64,
}

impl LayoutScore {
    fn new(metrics: lint::Metrics, findings: &[lint::Finding], span: i32) -> Option<Self> {
        (!findings.iter().any(|finding| finding.rule.is_error())).then_some(Self {
            crossings: metrics.crossings,
            warnings: findings.len(),
            span,
            bends: metrics.bends,
            wire_length: metrics.wire_length,
        })
    }

    fn clean(self) -> bool {
        self.crossings == 0 && self.warnings == 0
    }
}

fn pin_variants(groups: usize, suggested: u64) -> Vec<u64> {
    if groups <= 5 {
        std::iter::once(suggested)
            .chain((0..1 << groups).filter(|&variant| variant != suggested))
            .collect()
    } else {
        let all = u64::MAX >> (64 - groups);
        // Try both directions in neighbouring groups without enumerating every combination.
        let alternating = all & 0x5555_5555_5555_5555;
        let mut variants = vec![0, suggested, all, alternating, all ^ alternating];
        variants.sort_unstable();
        variants.dedup();
        variants
    }
}

/// Try a bounded number of placements and pin variants. For T terminals the
/// pin permutations and ordering cost O(T log T) time per trial and O(T)
/// space, in addition to placement, routing, and layout verification.
fn optimize(
    baseline: &Draft,
    layout: &[LayoutPart],
    graph: &NetGraph,
    gaps: Gaps,
    compact_span: i32,
) -> Option<Draft> {
    // Leave room for another connector while limiting growth from retries.
    let max_span = compact_span + (compact_span / 3).max(4 * GRID);
    let verified = baseline
        .review
        .as_ref()
        .ok()
        .filter(|review| review.net_mismatch.is_none());
    let mut score = verified
        .and_then(|review| {
            LayoutScore::new(
                review.metrics,
                &review.findings,
                horizontal_span(&baseline.circuit),
            )
        })
        .filter(|score| score.span <= max_span);
    let warning_limit = score.map(|score| score.warnings);
    if score.is_some_and(LayoutScore::clean) {
        return None;
    }

    let swaps: Vec<_> = graph
        .automatic
        .iter()
        .enumerate()
        .filter(|(_, group)| group.len() >= 2)
        .collect();
    let suggested = if let Some(review) = verified {
        swaps
            .iter()
            .enumerate()
            .filter(|(_, (id, _))| {
                review.findings.iter().any(|finding| {
                    finding.rule == lint::Rule::CrossedSymmetricInputs
                        && finding.components.contains(id)
                })
            })
            .fold(0_u64, |mask, (bit, _)| mask | (1 << bit))
    } else {
        0
    };
    let variants = pin_variants(swaps.len(), suggested);
    let attempts = if baseline.circuit.nodes.len() <= 16 {
        1
    } else {
        3
    };
    let mut best = None;
    let mut staged = baseline.circuit.clone();
    let mut nets = graph.nets.clone();
    let mut previous = 0;

    for placement in [Placement::Staggered, Placement::Compact] {
        for &variant in &variants {
            // Reversing a group twice restores it. Update only groups whose
            // direction changed since the previous trial.
            let changed = variant ^ previous;
            for (bit, (_, group)) in swaps.iter().enumerate() {
                if changed & (1 << bit) != 0 {
                    for (&(a, left), &(b, right)) in
                        group.iter().zip(group.iter().rev()).take(group.len() / 2)
                    {
                        let first = nets[a].terminals[left].1;
                        nets[a].terminals[left].1 = nets[b].terminals[right].1;
                        nets[b].terminals[right].1 = first;
                    }
                }
            }
            previous = variant;
            staged.wires.clear();
            if place(&mut staged, layout, &nets, gaps, placement).is_err() {
                continue;
            }
            let span = horizontal_span(&staged);
            if span > max_span {
                continue;
            }

            let declared_order: Vec<_> = nets.iter().collect();
            let mut order = declared_order.clone();
            order.sort_by_cached_key(|net| route_order_key(&staged, net));
            for (order, priority) in [
                (order.as_slice(), RoutePriority::FewestCrossings),
                (order.as_slice(), RoutePriority::Balanced),
                (declared_order.as_slice(), RoutePriority::Balanced),
            ]
            .into_iter()
            .take(attempts)
            {
                staged.wires.clear();
                if route_nets(&mut staged, order.iter().copied(), priority).is_err() {
                    continue;
                }
                let metrics = lint::metrics(&staged);
                if score.is_some_and(|best| metrics.crossings > best.crossings) {
                    continue;
                }
                let findings = lint::lint(&staged);
                let Some(candidate) = LayoutScore::new(metrics, &findings, span)
                    .filter(|candidate| {
                        warning_limit.is_none_or(|limit| candidate.warnings <= limit)
                    })
                    .filter(|candidate| score.is_none_or(|best| *candidate < best))
                else {
                    continue;
                };
                let assignments = nets
                    .iter()
                    .enumerate()
                    .flat_map(|(net, item)| {
                        item.terminals.iter().copied().map(move |pin| (pin, net))
                    })
                    .collect();
                if verify_nets(&staged, &assignments).is_ok() {
                    score = Some(candidate);
                    let review = Ok(Review {
                        net_mismatch: None,
                        findings,
                        metrics,
                    });
                    if candidate.clean() {
                        return Some(Draft {
                            circuit: staged,
                            review,
                        });
                    }
                    best = Some(Draft {
                        circuit: staged.clone(),
                        review,
                    });
                }
            }
        }
    }
    best
}

/// O(T × P) time for T terminals and at most P pins on each component,
/// with O(P) scratch for one component's pin enumeration.
fn route_order_key(circuit: &Circuit, net: &Net) -> (i32, i32) {
    let driver = net.drivers(circuit).next().unwrap_or(net.terminals[0]);
    let from = terminal(circuit, driver);
    net.terminals
        .iter()
        .copied()
        .filter(|&pin| pin != driver)
        .map(|pin| terminal(circuit, pin))
        .map(|to| (to.0, routing::manhattan(from, to)))
        .min()
        .unwrap_or((from.0, 0))
}
