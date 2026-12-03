//! Width annotations for visible, physically connected bus runs.

use crate::circuit::{Point, Wire};
use crate::render::paint::{TEXT, mono};
use eframe::egui::{Align2, Color32, Painter, Pos2, Rect, Stroke, Vec2, vec2};
use std::collections::HashMap;

const MIN_RUN: f32 = 44.0;
const SLASH_HALF_WIDTH: f32 = 5.0;
const SLASH_HALF_HEIGHT: f32 = 6.0;
const CAPTION_OFFSET: f32 = 8.0;
const CAPTION_SIZE: f32 = 11.0;
// A two-digit monospace caption and its offset fit inside this inset.
const CAPTION_INSET: f32 = 24.0;

pub(super) struct Segment {
    pub(super) wire: Wire,
    pub(super) points: [Pos2; 2],
    pub(super) net: usize,
}

struct Candidate {
    center: Pos2,
    at_midpoint: bool,
    horizontal: bool,
    length_sq: f64,
    endpoints: (Point, Point),
}

impl Candidate {
    // Prefer centers that stay put on scroll, horizontal runs, then length.
    // World-space geometry keeps midpoint candidates stable as the view pans.
    // Endpoints make ties independent of draw order or direction.
    fn preferred_to(&self, other: &Self) -> bool {
        self.at_midpoint
            .cmp(&other.at_midpoint)
            .then(self.horizontal.cmp(&other.horizontal))
            .then(self.length_sq.total_cmp(&other.length_sq))
            .then(other.endpoints.cmp(&self.endpoints))
            .is_gt()
    }
}

/// Selects one marker per bus run in expected O(W α(W)) time and O(W) space
/// for W queued bus segments, using hashed endpoints and union by size.
/// Tunnels and connections outside the viewport leave separate runs. A
/// crossing joins a run only when it shares an endpoint on the same net.
pub(super) fn positions(segments: &[Segment], clip: Rect) -> Vec<Option<Pos2>> {
    let mut roots: Vec<_> = (0..segments.len()).map(|index| (index, 1)).collect();
    let mut endpoints = HashMap::new();
    for (index, segment) in segments.iter().enumerate() {
        let Wire(start, end) = segment.wire;
        for (endpoint, point) in [start, end].into_iter().zip(segment.points) {
            if clip.contains(point)
                && let Some(other) = endpoints.insert((segment.net, endpoint), index)
            {
                let (mut a, mut b) = (root(&mut roots, index), root(&mut roots, other));
                if a == b {
                    continue;
                }
                if roots[a].1 < roots[b].1 {
                    std::mem::swap(&mut a, &mut b);
                }
                roots[b].0 = a;
                roots[a].1 += roots[b].1;
            }
        }
    }

    let mut best: Vec<Option<(usize, Candidate)>> = (0..segments.len()).map(|_| None).collect();
    for (index, segment) in segments.iter().enumerate() {
        let Some(candidate) = candidate(segment, clip) else {
            continue;
        };
        let best = &mut best[root(&mut roots, index)];
        if best
            .as_ref()
            .is_none_or(|(_, current)| candidate.preferred_to(current))
        {
            *best = Some((index, candidate));
        }
    }

    let mut positions = vec![None; segments.len()];
    for (index, winner) in best.into_iter().flatten() {
        positions[index] = Some(winner.center);
    }
    positions
}

// Path halving takes amortized O(α(W)) time with union by size and O(1) space.
fn root(roots: &mut [(usize, usize)], mut index: usize) -> usize {
    while roots[index].0 != index {
        roots[index].0 = roots[roots[index].0].0;
        index = roots[index].0;
    }
    index
}

// Two-axis parametric clipping and marker placement use O(1) time and space.
fn candidate(segment: &Segment, clip: Rect) -> Option<Candidate> {
    let [start, end] = segment.points;
    let delta = end - start;
    let length_sq = delta.length_sq();
    if length_sq < MIN_RUN * MIN_RUN {
        return None;
    }
    let (visible_start, visible_end) = if clip.contains(start) && clip.contains(end) {
        (0.0, 1.0)
    } else {
        clipped_range(clip, start, delta)?
    };
    let visible_length_sq = length_sq * (visible_end - visible_start).powi(2);
    if visible_length_sq < MIN_RUN * MIN_RUN {
        return None;
    }

    let slash_inset = SLASH_HALF_WIDTH + 1.0;
    let (left, right) = if caption_on_left(delta) {
        (CAPTION_INSET, slash_inset)
    } else {
        (slash_inset, CAPTION_INSET)
    };
    let marker_clip = Rect::from_min_max(
        clip.min + vec2(left, CAPTION_OFFSET + CAPTION_SIZE + 1.0),
        clip.max - vec2(right, SLASH_HALF_HEIGHT + 1.0),
    );
    let midpoint = start.lerp(end, 0.5);
    let at_midpoint = marker_clip.contains(midpoint);
    let center = if at_midpoint {
        midpoint
    } else {
        let (first, last) = clipped_range(marker_clip, start, delta)?;
        // Keep the slash clear of the physical contacts even when it moves.
        let clearance = (MIN_RUN / 2.0) / length_sq.sqrt();
        let first = first.max(clearance);
        let last = last.min(1.0 - clearance);
        if first > last {
            return None;
        }
        start + ((visible_start + visible_end) / 2.0).clamp(first, last) * delta
    };

    let Wire(a, b) = segment.wire;
    let length_sq = if at_midpoint {
        let dx = f64::from(b.0) - f64::from(a.0);
        let dy = f64::from(b.1) - f64::from(a.1);
        dx * dx + dy * dy
    } else {
        f64::from(visible_length_sq)
    };
    Some(Candidate {
        center,
        at_midpoint,
        horizontal: a.1 == b.1,
        length_sq,
        endpoints: (a.min(b), a.max(b)),
    })
}

// Intersects the segment parameter with the two axis slabs in O(1) time and
// space. Parallel segments can be inside a slab or miss it entirely.
fn clipped_range(clip: Rect, start: Pos2, delta: Vec2) -> Option<(f32, f32)> {
    let mut first = 0.0_f32;
    let mut last = 1.0_f32;
    for (origin, along, min, max) in [
        (start.x, delta.x, clip.min.x, clip.max.x),
        (start.y, delta.y, clip.min.y, clip.max.y),
    ] {
        if along == 0.0 {
            if origin < min || origin > max {
                return None;
            }
        } else {
            let enter = (min - origin) / along;
            let exit = (max - origin) / along;
            first = first.max(enter.min(exit));
            last = last.min(enter.max(exit));
        }
    }
    (first <= last && clip.is_positive()).then_some((first, last))
}

fn caption_on_left(delta: Vec2) -> bool {
    delta.x * delta.y < 0.0
}

/// Draws one slash and bit count in O(1) time and space for buses up to 64 bits.
pub(super) fn paint(
    painter: &Painter,
    [start, end]: [Pos2; 2],
    center: Pos2,
    bits: u8,
    color: Color32,
) {
    // Reverse the slash for diagonal wires rising to the right regardless
    // of endpoint order.
    let (slash, caption, align) = if caption_on_left(end - start) {
        (
            vec2(SLASH_HALF_WIDTH, SLASH_HALF_HEIGHT),
            vec2(-CAPTION_OFFSET, -CAPTION_OFFSET),
            Align2::RIGHT_BOTTOM,
        )
    } else {
        (
            vec2(SLASH_HALF_WIDTH, -SLASH_HALF_HEIGHT),
            vec2(CAPTION_OFFSET, -CAPTION_OFFSET),
            Align2::LEFT_BOTTOM,
        )
    };
    painter.line_segment([center - slash, center + slash], Stroke::new(1.4, color));
    mono(
        painter,
        center + caption,
        align,
        &bits.to_string(),
        CAPTION_SIZE,
        TEXT,
    );
}

#[cfg(test)]
mod tests {
    use super::{Segment, positions};
    use crate::circuit::{Point, Wire};
    use crate::render::paint::View;
    use eframe::egui::{Pos2, Rect, pos2};

    fn segment(net: usize, (ax, ay): (i32, i32), (bx, by): (i32, i32)) -> Segment {
        Segment {
            wire: Wire(Point(ax, ay), Point(bx, by)),
            points: [pos2(ax as f32, ay as f32), pos2(bx as f32, by as f32)],
            net,
        }
    }

    #[test]
    fn a_branch_uses_one_trunk_marker_and_crossings_keep_separate_runs() {
        let clip = Rect::from_min_max(pos2(-100.0, -80.0), pos2(300.0, 240.0));
        let segments = [
            segment(0, (-40, 30), (100, 30)),
            segment(0, (100, 30), (100, 40)),
            segment(0, (100, 40), (250, 40)),
            segment(0, (100, 40), (100, 200)),
            // Same net (for example through a tunnel), crossing mid-segment.
            segment(0, (20, 10), (20, 110)),
            // Different net touching during a drag preview.
            segment(1, (250, 40), (250, 140)),
        ];
        assert_eq!(
            positions(&segments, clip),
            [
                None,
                None,
                Some(pos2(175.0, 40.0)),
                None,
                Some(pos2(20.0, 60.0)),
                Some(pos2(250.0, 90.0)),
            ]
        );
    }

    #[test]
    fn clipping_labels_visible_runs_and_an_offscreen_elbow_stops_joining_them() {
        let segments = [
            segment(0, (40, 90), (40, -300)),
            segment(0, (40, -300), (150, -300)),
            segment(0, (150, -300), (150, 90)),
            // The diagonal's bounds overlap the small viewport, not its line.
            segment(1, (-80, -400), (500, 140)),
            segment(2, (-100, 120), (30, 120)),
        ];
        let small = Rect::from_min_max(Pos2::ZERO, pos2(200.0, 150.0));
        let visible = positions(&segments, small);
        assert_eq!([visible[1], visible[3], visible[4]], [None; 3]);
        for (center, expected) in [
            (visible[0], pos2(40.0, 45.0)),
            (visible[2], pos2(150.0, 45.0)),
        ] {
            assert!(center.unwrap().distance(expected) < 0.001);
        }

        let large = Rect::from_min_max(pos2(0.0, -400.0), pos2(200.0, 150.0));
        let visible = positions(&segments, large);
        assert_eq!(&visible[..3], &[None, Some(pos2(95.0, -300.0)), None]);
    }

    #[test]
    fn equally_long_runs_keep_the_same_anchor_when_panned_or_reordered() {
        let clip = Rect::from_min_max(Pos2::ZERO, pos2(250.0, 200.0));
        let segments = [
            segment(0, (20, 50), (120, 50)),
            segment(0, (120, 50), (120, 80)),
            segment(0, (120, 80), (220, 80)),
        ];
        let reversed = [
            segment(0, (220, 80), (120, 80)),
            segment(0, (120, 80), (120, 50)),
            segment(0, (120, 50), (20, 50)),
        ];
        let anchor = Some(pos2(70.0, 50.0));
        assert_eq!(positions(&segments, clip), [anchor, None, None]);
        assert_eq!(positions(&reversed, clip), [None, None, anchor]);

        let view = View {
            origin: pos2(29.0, 51.0),
            zoom: 0.7537433,
        };
        let projected = segments.each_ref().map(|segment| {
            let Wire(a, b) = segment.wire;
            Segment {
                points: [view.at(a), view.at(b)],
                ..*segment
            }
        });
        let anchor = Some(projected[0].points[0].lerp(projected[0].points[1], 0.5));
        assert_eq!(positions(&projected, clip), [anchor, None, None]);
    }
}
