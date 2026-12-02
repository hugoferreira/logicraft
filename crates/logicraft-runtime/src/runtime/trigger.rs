use std::sync::Arc;

/// Edge trigger that the worker evaluates on every recorded scope sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TriggerSpec {
    pub channel: usize,
    /// `Some(true)` for rising, `Some(false)` for falling, `None` for either.
    pub rising: Option<bool>,
    pub level: f64,
    /// Half of the hysteresis band around `level`.
    pub band: f64,
    /// Samples the record keeps before the edge.
    pub before: usize,
    /// Samples the record keeps from the edge onward. At least one.
    pub after: usize,
    pub single: bool,
    /// Identifies the arming that requested the capture.
    pub arming: u64,
}

/// A record the worker retained when its post-trigger samples completed.
pub struct Triggered<T> {
    pub frame: Arc<T>,
    pub arming: u64,
}

impl<T> Clone for Triggered<T> {
    fn clone(&self) -> Self {
        Self {
            frame: Arc::clone(&self.frame),
            arming: self.arming,
        }
    }
}

#[derive(Default)]
pub(super) struct Detector {
    spec: Option<TriggerSpec>,
    previous: Option<bool>,
    seen: usize,
    remaining: Option<usize>,
    /// A retained record waits for publication before the next capture.
    held: bool,
    done: bool,
}

impl Detector {
    pub(super) fn arm(&mut self, spec: Option<TriggerSpec>) {
        *self = Self {
            spec: spec.filter(|spec| spec.after > 0),
            ..Self::default()
        };
    }

    /// Forgets the samples seen so far. Call when the scope history restarts.
    pub(super) fn restart(&mut self) {
        self.arm(self.spec);
    }

    pub(super) fn release(&mut self) {
        self.held = false;
    }

    pub(super) fn spec(&self) -> Option<TriggerSpec> {
        self.spec
    }

    /// Moves a surviving trigger to its new index after an earlier channel is removed.
    pub(super) fn shift_channel_left(&mut self) {
        if let Some(spec) = &mut self.spec {
            spec.channel -= 1;
        }
    }

    /// Records one scope sample. Returns `true` when the sample completes the
    /// post-trigger part of a record.
    pub(super) fn sample(&mut self, value: Option<f64>) -> bool {
        let Some(spec) = self.spec else {
            return false;
        };
        self.seen = self.seen.saturating_add(1);
        let mut edge = false;
        match value {
            None => self.previous = None,
            Some(value) => {
                let high = if value >= spec.level + spec.band {
                    Some(true)
                } else if value < spec.level - spec.band {
                    Some(false)
                } else {
                    None
                };
                if let Some(high) = high {
                    edge = self.previous.replace(high).is_some_and(|old| old != high)
                        && spec.rising.is_none_or(|rising| rising == high);
                }
            }
        }
        if let Some(remaining) = &mut self.remaining {
            *remaining -= 1;
        } else if edge && !self.held && !self.done && self.seen > spec.before {
            self.remaining = Some(spec.after - 1);
        }
        if self.remaining != Some(0) {
            return false;
        }
        self.remaining = None;
        self.held = true;
        self.done = spec.single;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use rstest::{fixture, rstest};

    #[fixture]
    fn spec() -> TriggerSpec {
        TriggerSpec {
            channel: 0,
            rising: Some(true),
            level: 0.5,
            band: 0.0,
            before: 2,
            after: 3,
            single: false,
            arming: 0,
        }
    }

    fn completed(detector: &mut Detector, levels: &[u8]) -> Vec<usize> {
        levels
            .iter()
            .enumerate()
            .filter_map(|(index, &level)| detector.sample(Some(level as f64)).then_some(index))
            .collect()
    }

    #[rstest]
    fn record_completes_after_the_post_trigger_samples_and_waits_for_publication(
        spec: TriggerSpec,
    ) {
        let mut detector = Detector::default();
        detector.arm(Some(spec));
        // The edge at index 1 has too little history. The edge at index 4
        // completes two samples later. The edge at index 8 arrives while the
        // first record is unpublished.
        let levels = [0, 1, 0, 0, 1, 1, 1, 0, 1, 1, 1];
        assert_eq!(completed(&mut detector, &levels), [6]);
        detector.release();
        assert_eq!(completed(&mut detector, &[0, 1, 1, 1]), [3]);
    }

    #[rstest]
    fn single_stops_after_one_record_until_rearmed(spec: TriggerSpec) {
        let mut detector = Detector::default();
        detector.arm(Some(TriggerSpec {
            single: true,
            after: 1,
            ..spec
        }));
        assert_eq!(completed(&mut detector, &[0, 0, 0, 1, 0, 1]), [3]);
        detector.release();
        assert!(completed(&mut detector, &[0, 1, 0, 1]).is_empty());
        detector.arm(detector.spec());
        assert_eq!(completed(&mut detector, &[0, 0, 0, 1]), [3]);
    }

    #[rstest]
    fn shifting_a_trigger_preserves_pending_and_completed_single_records(spec: TriggerSpec) {
        let mut detector = Detector::default();
        detector.arm(Some(TriggerSpec {
            channel: 2,
            before: 0,
            single: true,
            ..spec
        }));
        assert!(completed(&mut detector, &[0, 1]).is_empty());
        detector.shift_channel_left();
        assert_eq!(detector.spec().unwrap().channel, 1);
        assert_eq!(completed(&mut detector, &[1, 1]), [1]);
        detector.release();

        detector.shift_channel_left();
        assert_eq!(detector.spec().unwrap().channel, 0);
        assert!(completed(&mut detector, &[0, 1, 1, 1]).is_empty());
    }

    #[rstest]
    fn hysteresis_and_unavailable_values_match_the_scope_scanner(spec: TriggerSpec) {
        let mut detector = Detector::default();
        detector.arm(Some(TriggerSpec {
            level: 1.0,
            band: 0.5,
            before: 0,
            after: 1,
            ..spec
        }));
        let mut feed = |value| detector.sample(value);
        assert!(!feed(Some(0.0)));
        assert!(!feed(Some(1.2)), "inside the band");
        assert!(feed(Some(1.5)));
        detector.release();
        assert!(!detector.sample(Some(0.0)));
        assert!(!detector.sample(None));
        assert!(
            !detector.sample(Some(2.0)),
            "an unavailable value breaks the edge"
        );
    }

    proptest! {
        #[test]
        fn first_record_ends_at_the_first_eligible_edge_plus_the_post_window(
            levels in prop::collection::vec(prop::option::of(any::<bool>()), 0..48),
            rising in prop::option::of(any::<bool>()),
            before in 0usize..=12,
            after in 0usize..=12,
        ) {
            let mut detector = Detector::default();
            detector.arm(Some(TriggerSpec { rising, before, after, ..spec() }));
            let eligible_edge = levels.windows(2).enumerate().find_map(|(left, pair)| {
                let [Some(from), Some(to)] = pair else { return None };
                let edge = left + 1;
                (edge >= before && from != to && rising.is_none_or(|r| r == *to))
                    .then_some(edge)
            });
            let expected = eligible_edge
                .zip(after.checked_sub(1))
                .map(|(edge, tail)| edge + tail)
                .filter(|&end| end < levels.len());
            let actual = levels.into_iter().enumerate().filter_map(|(index, level)| {
                detector.sample(level.map(|high| f64::from(u8::from(high)))).then_some(index)
            }).collect::<Vec<_>>();
            // Keep the record held so subsequent eligible edges cannot change it.
            prop_assert!(actual.iter().copied().eq(expected));
        }
    }
}
