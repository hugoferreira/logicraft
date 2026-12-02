use super::Capture;
use crate::runtime::TriggerSpec;
use std::{collections::VecDeque, ops::Range, sync::Arc, time::Duration};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Mode {
    #[default]
    Live,
    Auto,
    Normal,
    Single,
}

impl Mode {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Live => "Live",
            Self::Auto => "Auto",
            Self::Normal => "Normal",
            Self::Single => "Single",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Edge {
    #[default]
    Rising,
    Falling,
    Either,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Trigger {
    pub mode: Mode,
    pub channel: usize,
    pub edge: Edge,
    pub level: f64,
    pub hysteresis: f64,
    pub samples: usize,
    pub pretrigger: usize,
    pub holdoff_ms: f64,
}

impl Trigger {
    pub(crate) fn set_channel(&mut self, channel: usize) {
        if self.channel != channel {
            self.channel = channel;
            self.level = 0.0;
            self.hysteresis = 0.0;
        }
    }
}

impl Default for Trigger {
    fn default() -> Self {
        Self {
            mode: Mode::Live,
            channel: 0,
            edge: Edge::Rising,
            level: 0.0,
            hysteresis: 0.0,
            samples: 0,
            pretrigger: 25,
            holdoff_ms: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Persistence {
    #[default]
    Off,
    Fade,
    Hold,
}

pub(crate) struct Sweep<T> {
    pub frame: Arc<T>,
    pub range: Range<usize>,
    pub edge: usize,
    acquired_at: f64,
}

struct Afterglow<T> {
    sweep: Sweep<T>,
    retired_at: f64,
}

pub(super) struct Acquisition<T> {
    pub trigger: Trigger,
    pub persistence: Persistence,
    pub latest: Option<Sweep<T>>,
    past: VecDeque<Afterglow<T>>,
    pub digital_time_span: Option<f64>,
    last_edge: Option<(f64, f64)>,
    arm_after: Option<f64>,
    last_frame: std::sync::Weak<T>,
    last_worker_record: std::sync::Weak<T>,
    /// Counts resets so worker records from an earlier arming are ignored.
    arming: u64,
}

impl<T> Default for Acquisition<T> {
    fn default() -> Self {
        Self {
            trigger: Trigger::default(),
            persistence: Persistence::Off,
            latest: None,
            past: VecDeque::new(),
            digital_time_span: None,
            last_edge: None,
            arm_after: None,
            last_frame: std::sync::Weak::new(),
            last_worker_record: std::sync::Weak::new(),
            arming: 0,
        }
    }
}

const AUTO_TIMEOUT: f64 = 0.35;
const FADE_SECONDS: f64 = 0.75;
const HISTORY: usize = 6;
const FADE_RECORD_INTERVAL: f64 = FADE_SECONDS / HISTORY as f64;

impl<T: Capture> Acquisition<T> {
    pub(super) fn reset(&mut self, arm_after: Option<f64>) {
        *self = Self {
            trigger: self.trigger,
            persistence: self.persistence,
            arm_after,
            arming: self.arming + 1,
            ..Self::default()
        };
    }

    /// Forgets sweeps that still contain the removed column, keeping the
    /// arming so the worker can publish its remapped record.
    pub(super) fn clear_channel_capture(&mut self) {
        *self = Self {
            trigger: self.trigger,
            persistence: self.persistence,
            arm_after: self.arm_after,
            arming: self.arming,
            ..Self::default()
        };
    }

    pub(super) fn clear_persistence(&mut self) {
        self.past.clear();
        if self.trigger.mode == Mode::Live {
            self.latest = None;
        }
    }

    pub(super) fn expire_persistence(&mut self, now: f64) {
        if self.persistence == Persistence::Fade {
            self.past
                .retain(|past| now - past.retired_at < FADE_SECONDS);
        }
    }

    // O(R) time and O(1) scratch for R samples in the live and worker frames.
    // Retains up to seven references to complete frames, without copying samples.
    pub(super) fn advance(&mut self, frame: &Arc<T>, now: f64, live_width: Option<usize>) {
        self.expire_persistence(now);
        let mode = self.trigger.mode;
        if mode == Mode::Live {
            self.advance_live(frame, now, live_width);
            return;
        }
        // The worker retains a record when its trigger fires, so an edge that
        // leaves the live history between two UI frames is still acquired.
        let worker_record = frame
            .triggered()
            .filter(|record| record.arming == self.arming)
            .map(|record| Arc::clone(&record.frame))
            .filter(|record| !self.last_worker_record.ptr_eq(&Arc::downgrade(record)));
        if let Some(record) = worker_record {
            self.last_worker_record = Arc::downgrade(&record);
            self.accept(&record, now);
        }
        if !self.last_frame.ptr_eq(&Arc::downgrade(frame)) {
            self.last_frame = Arc::downgrade(frame);
            self.accept(frame, now);
        }
        if mode == Mode::Auto
            && self
                .latest
                .as_ref()
                .is_some_and(|sweep| now - sweep.acquired_at >= AUTO_TIMEOUT)
        {
            let previous = self.latest.take().unwrap();
            let retired_at = previous.acquired_at + AUTO_TIMEOUT;
            self.remember(previous, retired_at);
        }
    }

    fn accept(&mut self, frame: &Arc<T>, now: f64) {
        if self.trigger.mode == Mode::Single && self.latest.is_some() {
            return;
        }
        let Some(sweep) = self.acquire(frame, now) else {
            return;
        };
        if T::SUPPORTS_VCD && self.digital_time_span.is_none() {
            let start = frame.event_time(sweep.range.start);
            let edge = frame.event_time(sweep.edge);
            let end = frame.event_time(sweep.range.end - 1);
            if end > start {
                let tail = (end - start) / (sweep.range.len() - 1) as f64;
                let before = self.trigger.pretrigger as f64 * 0.01;
                let pre_span = if before > 0.0 {
                    (edge - start) / before
                } else {
                    0.0
                };
                let post_span = (end + tail - edge) / (1.0 - before);
                self.digital_time_span = Some(pre_span.max(post_span));
            }
        }
        self.last_edge = Some((frame.event_key(sweep.edge), frame.event_time(sweep.edge)));
        if let Some(previous) = self.latest.replace(sweep) {
            self.remember(previous, now);
        }
    }

    /// The edge trigger for the simulation worker. Live mode needs none.
    pub(super) fn worker_trigger(&self) -> Option<TriggerSpec> {
        let trigger = self.trigger;
        if trigger.mode == Mode::Live {
            return None;
        }
        let (before, after) = Self::split(trigger);
        let (level, band) = Self::threshold(trigger);
        Some(TriggerSpec {
            channel: trigger.channel,
            rising: match trigger.edge {
                Edge::Rising => Some(true),
                Edge::Falling => Some(false),
                Edge::Either => None,
            },
            level,
            band,
            before,
            after,
            single: trigger.mode == Mode::Single,
            arming: self.arming,
        })
    }

    /// Samples before the edge and from the edge onward.
    fn split(trigger: Trigger) -> (usize, usize) {
        let width = if trigger.samples == 0 {
            T::DEFAULT_SWEEP
        } else {
            trigger.samples
        };
        let before = width * trigger.pretrigger / 100;
        (before, width - before)
    }

    fn threshold(trigger: Trigger) -> (f64, f64) {
        if T::SUPPORTS_VCD {
            (0.5, 0.0)
        } else {
            (trigger.level, trigger.hysteresis * 0.5)
        }
    }

    pub(super) fn triggered_sweep(&self) -> Option<&Sweep<T>> {
        self.latest
            .as_ref()
            .filter(|_| self.trigger.mode != Mode::Live)
    }

    fn advance_live(&mut self, frame: &Arc<T>, now: f64, width: Option<usize>) {
        if self.persistence == Persistence::Off || frame.sample_count() == 0 {
            return;
        }
        let end = frame.sample_count();
        let key = frame.event_key(end - 1);
        let previous_key = self
            .latest
            .as_ref()
            .map(|sweep| sweep.frame.event_key(sweep.edge));
        if previous_key == Some(key) {
            return;
        }
        if previous_key.is_some_and(|previous| key < previous) {
            self.clear_persistence();
        }
        let sweep = Sweep {
            frame: Arc::clone(frame),
            range: end.saturating_sub(width.unwrap_or(end))..end,
            edge: end - 1,
            acquired_at: now,
        };
        if let Some(previous) = self.latest.replace(sweep) {
            self.remember(previous, now);
        }
    }

    fn remember(&mut self, sweep: Sweep<T>, retired_at: f64) {
        if self.persistence == Persistence::Off {
            return;
        }
        // Spread the six fading records over the fade interval. At high
        // capture rates, six consecutive records cover only a few frames.
        if self.persistence == Persistence::Fade
            && self
                .past
                .back()
                .is_some_and(|past| retired_at - past.retired_at < FADE_RECORD_INTERVAL)
        {
            return;
        }
        if self.past.len() == HISTORY {
            self.past.pop_front();
        }
        self.past.push_back(Afterglow { sweep, retired_at });
    }

    fn acquire(&self, frame: &Arc<T>, now: f64) -> Option<Sweep<T>> {
        let trigger = self.trigger;
        let (before, after) = Self::split(trigger);
        if frame.sample_count() < before + after {
            return None;
        }
        let (level, band) = Self::threshold(trigger);
        let mut previous = None;
        let mut found = None;
        for index in 0..=frame.sample_count() - after {
            let Some(value) = frame.trigger_value(index, trigger.channel) else {
                previous = None;
                continue;
            };
            let high = if value >= level + band {
                true
            } else if value < level - band {
                false
            } else {
                continue;
            };
            if previous.replace(high).is_none_or(|old| old == high)
                || index < before
                || !matches!(
                    (trigger.edge, high),
                    (Edge::Either, _) | (Edge::Rising, true) | (Edge::Falling, false)
                )
            {
                continue;
            }
            let key = frame.event_key(index);
            let time = frame.event_time(index);
            if self.arm_after.is_some_and(|arm| key <= arm)
                || self.last_edge.is_some_and(|(last_key, last_time)| {
                    key <= last_key || time - last_time < trigger.holdoff_ms * 0.001
                })
            {
                continue;
            }
            found = Some(Sweep {
                frame: Arc::clone(frame),
                range: index - before..index + after,
                edge: index,
                acquired_at: now,
            });
            if trigger.mode == Mode::Single {
                break;
            }
        }
        found
    }

    pub(super) fn past_sweeps(&self, now: f64) -> impl Iterator<Item = (&Sweep<T>, f32)> + Clone {
        self.past.iter().filter_map(move |past| {
            let strength = match self.persistence {
                Persistence::Off => return None,
                Persistence::Fade => {
                    (1.0 - (now - past.retired_at) / FADE_SECONDS).clamp(0.0, 1.0) as f32
                }
                Persistence::Hold => 1.0,
            };
            (strength > 0.0).then_some((&past.sweep, 0.62 * strength))
        })
    }

    pub(super) fn repaint_after(&self, now: f64, frozen: bool) -> Option<Duration> {
        let fade = (self.persistence == Persistence::Fade && !self.past.is_empty())
            .then_some(Duration::from_millis(40));
        let timeout = self
            .latest
            .as_ref()
            .filter(|_| !frozen && self.trigger.mode == Mode::Auto)
            .map(|sweep| {
                Duration::from_secs_f64((sweep.acquired_at + AUTO_TIMEOUT - now).max(0.001))
            });
        fade.into_iter().chain(timeout).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        analog::{Sample, TraceRow},
        circuit::Signal,
        runtime::SimulationFrame,
    };

    fn digital(first: u64, levels: &[u8]) -> Arc<SimulationFrame> {
        let mut frame = SimulationFrame::default();
        frame.updates = first + levels.len() as u64 - 1;
        for &level in levels {
            frame.trace.push(&[Signal::Bits(level.into(), 1)]);
        }
        frame.trace_times = (first..=frame.updates)
            .map(|row| row as f64 * 0.001)
            .collect();
        Arc::new(frame)
    }

    #[test]
    fn triggered_records_align_and_holdoff_rejects_nearby_sweeps() {
        let mut capture = Acquisition::<SimulationFrame>::default();
        capture.trigger.mode = Mode::Normal;
        capture.trigger.samples = 8;
        capture.trigger.pretrigger = 25;
        capture.trigger.holdoff_ms = 8.0;
        capture.persistence = Persistence::Hold;
        let frame = digital(0, &[0, 0, 0, 1, 1, 1, 1, 0, 0]);
        capture.advance(&frame, 0.0, None);
        let first = capture.latest.as_ref().unwrap();
        assert_eq!(first.range, 1..9);
        assert_eq!(first.edge - first.range.start, 2);
        let early = digital(4, &[0, 0, 0, 0, 1, 1, 0, 0, 0, 0]);
        capture.advance(&early, 0.1, None);
        assert!(Arc::ptr_eq(&capture.latest.as_ref().unwrap().frame, &frame));
        let later = digital(9, &[0, 0, 0, 1, 1, 1, 0, 0, 0]);
        capture.advance(&later, 0.2, None);
        assert!(Arc::ptr_eq(&capture.latest.as_ref().unwrap().frame, &later));
        assert_eq!(capture.past_sweeps(5.0).count(), 1);
        capture.advance(&later, 0.3, None);
        assert_eq!(capture.past.len(), 1);
        capture.persistence = Persistence::Fade;
        capture.advance(&later, 1.0, None);
        assert!(capture.past.is_empty());
    }

    #[test]
    fn worker_record_keeps_a_pulse_that_left_the_live_history() {
        use crate::circuit::{Circuit, Kind, Node, Point};
        use crate::runtime::{Command, HISTORY_LENGTH, Runtime};

        let mut circuit = Circuit::default();
        circuit.nodes.push(Node::new(Kind::Input, Point(0, 0), "Pulse"));
        circuit.nodes.push(Node::new(Kind::Input, Point(0, 100), "Busy"));
        let mut runtime = Runtime::manual(circuit);
        runtime.send(Command::ShowTrace(true));
        let mut capture = Acquisition::<SimulationFrame>::default();
        capture.trigger.mode = Mode::Normal;
        capture.trigger.samples = 8;
        runtime.send(Command::SetTrigger(capture.worker_trigger()));
        for _ in 0..4 {
            runtime.send(Command::ToggleInput(1));
        }
        runtime.send(Command::ToggleInput(0));
        runtime.send(Command::ToggleInput(0));
        for _ in 0..HISTORY_LENGTH * 2 {
            runtime.send(Command::ToggleInput(1));
        }
        let live = runtime.sample().unwrap();
        assert_eq!(live.sample_count(), HISTORY_LENGTH);
        assert!((0..live.sample_count()).all(|index| live.trigger_value(index, 0) == Some(0.0)));

        capture.advance(&live, 0.0, None);
        let sweep = capture.triggered_sweep().expect("the worker kept the pulse");
        assert_eq!(sweep.range.len(), 8);
        assert_eq!(sweep.edge - sweep.range.start, 2);
        assert_eq!(sweep.frame.trigger_value(sweep.edge - 1, 0), Some(0.0));
        assert_eq!(sweep.frame.trigger_value(sweep.edge, 0), Some(1.0));

        // A record requested by an earlier arming is not acquired again.
        capture.reset(None);
        capture.advance(&live, 0.1, None);
        assert!(capture.triggered_sweep().is_none());
        runtime.send(Command::SetTrigger(capture.worker_trigger()));
        assert!(runtime.sample().unwrap().triggered.is_none());
    }

    #[test]
    fn auto_returns_to_live_and_single_waits_for_an_edge_after_arming() {
        let mut capture = Acquisition::<SimulationFrame>::default();
        capture.trigger.samples = 4;
        capture.trigger.mode = Mode::Auto;
        let first = digital(20, &[0, 0, 1, 1, 1]);
        capture.advance(&first, 0.0, None);
        assert!(capture.triggered_sweep().is_some());
        capture.advance(&first, 0.4, None);
        assert!(capture.triggered_sweep().is_none());
        capture.trigger.mode = Mode::Single;
        capture.reset(Some(24.0));
        capture.advance(&first, 0.5, None);
        assert!(capture.latest.is_none());
        let second = digital(23, &[1, 0, 0, 1, 1, 1]);
        capture.advance(&second, 0.6, None);
        assert_eq!(capture.latest.as_ref().unwrap().edge, 3);
        let third = digital(33, &[0, 0, 1, 1, 1]);
        capture.advance(&third, 1.0, None);
        assert!(Arc::ptr_eq(
            &capture.latest.as_ref().unwrap().frame,
            &second
        ));
        capture.reset(Some(28.0));
        capture.advance(&third, 1.1, None);
        assert!(Arc::ptr_eq(&capture.latest.as_ref().unwrap().frame, &third));
    }

    #[test]
    fn fast_live_records_keep_history_long_enough_to_fade() {
        let mut capture = Acquisition::<SimulationFrame> {
            persistence: Persistence::Fade,
            ..Acquisition::default()
        };
        for update in 0..=120 {
            let frame = digital(update, &[0, 1, 0, 1, 0, 1, 0, 1]);
            capture.advance(&frame, update as f64 / 120.0, Some(4));
        }
        let history: Vec<_> = capture.past_sweeps(1.0).collect();
        assert!((5..=HISTORY).contains(&history.len()));
        assert!(
            history
                .iter()
                .all(|(sweep, _)| sweep.range == (4..8) && sweep.edge == 7)
        );
        assert!(history.first().unwrap().1 < history.last().unwrap().1 * 0.5);
        let newest = capture.past.back().unwrap().retired_at;
        let latest = Arc::clone(&capture.latest.as_ref().unwrap().frame);
        capture.advance(&latest, 1.05, Some(4));
        assert_eq!(capture.past.back().unwrap().retired_at, newest);
        assert!(capture.repaint_after(1.05, true).is_some());
        capture.expire_persistence(1.8);
        assert!(capture.past.is_empty());
        assert!(capture.repaint_after(1.8, true).is_none());
    }

    #[test]
    fn auto_analog_sweep_glows_after_rolling_view_returns() {
        let mut analog = Sample::default();
        analog.trace.extend([-1.0, -1.0, 1.0, 2.0, 1.0]
                .into_iter()
                .enumerate()
                .map(|(i, value)| TraceRow {
                    time: i as f64 * 1e-3,
                    values: [Some(value), None, None, None],
                }));
        let frame = Arc::new(crate::runtime::AnalogFrame::from(analog));
        let mut capture = Acquisition::<crate::runtime::AnalogFrame>::default();
        capture.trigger.mode = Mode::Auto;
        capture.trigger.samples = 4;
        capture.persistence = Persistence::Fade;
        capture.advance(&frame, 0.0, None);
        assert!(capture.triggered_sweep().is_some());
        capture.advance(&frame, 0.4, None);
        assert!(capture.triggered_sweep().is_none());
        let (sweep, opacity) = capture.past_sweeps(0.4).next().unwrap();
        assert_eq!(sweep.edge, 2);
        assert!(opacity > 0.5);
        assert!(capture.past_sweeps(0.8).next().unwrap().1 < opacity);
        assert!(capture.past_sweeps(1.1).next().is_none());
    }

    #[test]
    fn analog_hysteresis_requires_both_thresholds_and_unavailable_values_break_edges() {
        let mut capture = Acquisition::<crate::runtime::AnalogFrame>::default();
        capture.trigger.mode = Mode::Normal;
        capture.trigger.samples = 4;
        capture.trigger.hysteresis = 0.2;
        let input = [
            Some(-1.0),
            None,
            Some(0.12),
            Some(0.05),
            Some(-0.02),
            Some(0.12),
            Some(-0.11),
            Some(0.02),
            Some(0.13),
            Some(0.1),
            Some(0.0),
        ];
        let mut analog = Sample::default();
        analog.trace.extend(input
                .into_iter()
                .enumerate()
                .map(|(index, value)| TraceRow {
                    time: index as f64 * 1e-6,
                    values: [value, None, None, None],
                }));
        let sample = Arc::new(crate::runtime::AnalogFrame::from(analog));
        capture.advance(&sample, 0.0, None);
        let sweep = capture.latest.as_ref().unwrap();
        assert_eq!(sweep.edge, 8);
        assert_eq!(sweep.range, 7..11);
    }
}
