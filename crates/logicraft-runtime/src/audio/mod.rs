use crate::circuit::{DEFAULT_SPEAKER_BUFFER_MS, Signal};
use crate::sim::{Simulator, SpeakerTap};
use std::sync::atomic::{AtomicI16, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const SAMPLE_RATE: u32 = 48_000;
const SAMPLE_PERIOD: f64 = 1.0 / SAMPLE_RATE as f64;
const OUTPUT_GAIN: f32 = 0.20;
const HISTORY_SECONDS: usize = 30;
const HISTORY_MARGIN: usize = 4_096;
const HISTORY_WRITE_BATCH: usize = 256;
#[cfg(any(test, target_os = "macos", target_os = "linux", target_os = "windows"))]
const FADE_FRAMES: usize = 64;
pub const REFILL_INTERVAL: Duration = Duration::from_millis(4);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum AudioStatus {
    #[default]
    Idle,
    Playing,
    Unavailable,
}

fn ring_spans<T>(ring: &[T], start: usize, count: usize) -> (&[T], &[T]) {
    let start = start % ring.len();
    let first = count.min(ring.len() - start);
    (&ring[start..start + first], &ring[..count - first])
}

struct PcmHistory {
    samples: Box<[AtomicI16]>,
    written: AtomicUsize,
    rate: u32,
}

impl Default for PcmHistory {
    fn default() -> Self {
        Self::new(SAMPLE_RATE)
    }
}

impl PcmHistory {
    fn new(rate: u32) -> Self {
        Self {
            samples: (0..HISTORY_SECONDS * rate as usize + HISTORY_MARGIN)
                .map(|_| AtomicI16::new(0))
                .collect(),
            written: AtomicUsize::new(0),
            rate,
        }
    }

    fn extend(&self, data: &[f32]) {
        let mut start = self.written.load(Ordering::Relaxed);
        for block in data.chunks(HISTORY_WRITE_BATCH) {
            let (first, second) = ring_spans(&self.samples, start, block.len());
            let (prefix, suffix) = block.split_at(first.len());
            for (slots, samples) in [(first, prefix), (second, suffix)] {
                for (slot, &sample) in slots.iter().zip(samples) {
                    slot.store(pcm16(sample), Ordering::Relaxed);
                }
            }
            start += block.len();
            self.written.store(start, Ordering::Release);
        }
    }

    fn snapshot(&self) -> Vec<i16> {
        for _ in 0..3 {
            let end = self.written.load(Ordering::Acquire);
            let start = end.saturating_sub(self.samples.len() - HISTORY_MARGIN);
            let (first, second) = ring_spans(&self.samples, start, end - start);
            let samples = first
                .iter()
                .chain(second)
                .map(|slot| slot.load(Ordering::Relaxed))
                .collect();
            if self.written.load(Ordering::Acquire) - start + HISTORY_WRITE_BATCH
                < self.samples.len()
            {
                return samples;
            }
        }
        Vec::new()
    }
}

#[derive(Default)]
pub struct AudioMonitor {
    generated: OnceLock<PcmHistory>,
    delivered: Mutex<Option<Arc<PcmHistory>>>,
    oscillator_frames: AtomicUsize,
    underflows: AtomicUsize,
    dropped: AtomicUsize,
}

impl AudioMonitor {
    pub fn has_audio(&self) -> bool {
        self.oscillator_frames.load(Ordering::Acquire) > 0
            || self
                .generated
                .get()
                .is_some_and(|history| history.written.load(Ordering::Acquire) > 0)
    }

    pub fn recent_wav(&self) -> Option<Vec<u8>> {
        let delivered = self.delivered.lock().unwrap().clone();
        let history = delivered.as_deref().or_else(|| self.generated.get())?;
        let samples = history.snapshot();
        (!samples.is_empty()).then(|| listening_wav(samples, history.rate))
    }

    #[cfg(test)]
    pub fn capture_diagnostics(&self, folder: &std::path::Path) -> (usize, usize, usize) {
        let delivered = self.delivered.lock().unwrap().clone();
        for (name, history) in [
            ("generated.wav", self.generated.get()),
            ("played.wav", delivered.as_deref()),
        ] {
            let Some(history) = history else { continue };
            let samples = history.snapshot();
            if !samples.is_empty() {
                std::fs::write(folder.join(name), wav(&samples, history.rate)).unwrap();
            }
        }
        let oscillator_frames = self.oscillator_frames.load(Ordering::Relaxed);
        let underflows = self.underflows.load(Ordering::Relaxed);
        let dropped = self.dropped.load(Ordering::Relaxed);
        eprintln!(
            "device={} oscillator_frames={} underruns={} discarded_samples={}",
            delivered.is_some(),
            oscillator_frames,
            underflows,
            dropped,
        );
        (oscillator_frames, underflows, dropped)
    }
}

fn pcm16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16
}

fn listening_wav(mut samples: Vec<i16>, rate: u32) -> Vec<u8> {
    // A saved excerpt may begin or end at any phase of the running signal.
    let fade_frames = (rate as usize / 200).min(samples.len().div_ceil(2));
    for offset in 0..fade_frames {
        let fraction = offset as f32 / fade_frames as f32;
        let gain = fraction * fraction * (3.0 - 2.0 * fraction);
        for index in [offset, samples.len() - 1 - offset] {
            samples[index] = (f32::from(samples[index]) * gain).round() as i16;
        }
    }
    wav(&samples, rate)
}

fn wav(samples: &[i16], rate: u32) -> Vec<u8> {
    let size = (samples.len() * 2) as u32;
    let mut file = Vec::with_capacity(size as usize + 44);
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(size + 36).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16u32.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes()); // PCM
    file.extend_from_slice(&1u16.to_le_bytes()); // Mono
    file.extend_from_slice(&rate.to_le_bytes());
    file.extend_from_slice(&(rate * 2).to_le_bytes());
    file.extend_from_slice(&2u16.to_le_bytes());
    file.extend_from_slice(&16u16.to_le_bytes());
    file.extend_from_slice(b"data");
    file.extend_from_slice(&size.to_le_bytes());
    for &sample in samples {
        file.extend_from_slice(&sample.to_le_bytes());
    }
    file
}

#[derive(Default)]
struct PcmFilter {
    low_a: f32,
    low_b: f32,
    dc: f32,
}

impl PcmFilter {
    fn at_level(level: f32) -> Self {
        Self {
            low_a: level,
            low_b: level,
            dc: level,
        }
    }

    fn sample(&mut self, amplitude: f32) -> f32 {
        self.low_a += 0.48 * (amplitude - self.low_a);
        self.low_b += 0.48 * (self.low_a - self.low_b);
        self.dc += 0.0026 * (self.low_b - self.dc);
        ((self.low_b - self.dc) * OUTPUT_GAIN).clamp(-OUTPUT_GAIN, OUTPUT_GAIN)
    }
}

#[derive(Default)]
struct PwmDac {
    time: f64,
    next_sample: f64,
    level: f32,
    integral: f64,
    filter: PcmFilter,
}

impl PwmDac {
    fn reset(&mut self, time: f64, level: f32) {
        *self = Self {
            time,
            next_sample: time + SAMPLE_PERIOD,
            level,
            filter: PcmFilter::at_level(level),
            ..Self::default()
        };
    }

    fn render_to(&mut self, end: f64, output: &mut Vec<f32>) {
        if end <= self.time {
            return;
        }
        if end - self.time > 0.1 {
            // After a stall, resume at the current level instead of queuing stale sound.
            output.clear();
            self.reset(end, self.level);
            return;
        }
        while self.next_sample <= end {
            self.integral += (self.next_sample - self.time) * f64::from(self.level);
            // Integrate the fraction of the sample occupied by each logic level.
            // The two low-pass stages suppress the PWM carrier. AC coupling
            // prevents a constant high or low from producing a steady output.
            output.push(self.filter.sample((self.integral / SAMPLE_PERIOD) as f32));
            self.integral = 0.0;
            self.time = self.next_sample;
            self.next_sample += SAMPLE_PERIOD;
        }
        self.integral += (end - self.time) * f64::from(self.level);
        self.time = end;
    }
}

#[derive(Clone, Copy)]
struct Oscillator {
    phase: f64,
    cycles_per_sample: f64,
    duty: f64,
    gain: f32,
}

impl Oscillator {
    fn new(durations: [f64; 2], remaining: f64, high: bool, gain: f32) -> Self {
        let period = durations.iter().sum::<f64>();
        let remaining = remaining.clamp(0.0, durations[usize::from(high)]);
        let phase = (if high {
            durations[1] - remaining
        } else {
            period - remaining
        }) / period;
        Self {
            phase: phase.fract(),
            cycles_per_sample: SAMPLE_PERIOD / period,
            duty: durations[1] / period,
            gain,
        }
    }

    #[cfg(any(test, target_os = "macos", target_os = "linux", target_os = "windows"))]
    fn sample(&mut self) -> f32 {
        // Integrate the high interval, including any complete cycles within the sample.
        let end = self.phase + self.cycles_per_sample;
        let next = end.fract();
        let high = end.floor() * self.duty + next.min(self.duty) - self.phase.min(self.duty);
        self.phase = next;
        (2.0 * high / self.cycles_per_sample - 1.0).clamp(-1.0, 1.0) as f32 * self.gain
    }
}

#[derive(Clone, Copy, Default)]
enum PlaybackMode {
    #[default]
    Buffered,
    Oscillator(Oscillator),
    Silent,
}

#[derive(Clone, Copy, Default)]
struct PlaybackControl {
    mode: PlaybackMode,
    reset_to: usize,
    generation: usize,
    target: usize,
}

// The simulator writes the fallback ring. The callback owns the read cursor and oscillator.
const PLAYBACK_CAPACITY: usize = 16_384;

struct PlaybackBuffer {
    queue: Box<[AtomicU32]>,
    head: AtomicUsize,
    tail: AtomicUsize,
    control: Mutex<PlaybackControl>,
}

impl Default for PlaybackBuffer {
    fn default() -> Self {
        Self {
            queue: (0..PLAYBACK_CAPACITY).map(|_| AtomicU32::new(0)).collect(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            control: Mutex::default(),
        }
    }
}

#[cfg(any(test, target_os = "macos", target_os = "linux", target_os = "windows"))]
#[derive(Default)]
struct PlaybackCursor {
    ready: bool,
    last: f32,
    generation: usize,
    target: usize,
    mode: PlaybackMode,
    filter: PcmFilter,
    fade_from: f32,
    fade_remaining: usize,
}

impl PlaybackBuffer {
    fn reset(&self, target: usize, mode: PlaybackMode) {
        let mut control = self.control.lock().unwrap();
        *control = PlaybackControl {
            mode,
            reset_to: self.tail.load(Ordering::Relaxed),
            generation: control.generation.wrapping_add(1),
            target,
        };
    }

    fn push(&self, pending: &[f32]) -> usize {
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        let keep = pending.len().min(PLAYBACK_CAPACITY - (tail - head));
        for (index, sample) in pending[..keep].iter().enumerate() {
            self.queue[(tail + index) % PLAYBACK_CAPACITY]
                .store(sample.to_bits(), Ordering::Relaxed);
        }
        self.tail.store(tail + keep, Ordering::Release);
        pending.len() - keep
    }

    #[cfg(any(test, target_os = "macos", target_os = "linux", target_os = "windows"))]
    fn read(&self, output: &mut [f32], reader: &mut PlaybackCursor) -> bool {
        let mut head = self.head.load(Ordering::Relaxed);
        // Keep rendering with the last complete control message if the worker is publishing one.
        if let Ok(control) = self.control.try_lock()
            && control.generation != reader.generation
        {
            head = head.max(control.reset_to);
            reader.reconfigure(*control);
        }
        let available = self.tail.load(Ordering::Acquire) - head;
        let mut underflow = false;
        match &mut reader.mode {
            PlaybackMode::Oscillator(oscillator) => {
                for slot in output.iter_mut() {
                    *slot = reader.filter.sample(oscillator.sample());
                }
                reader.apply_fade(output);
                reader.ready = true;
            }
            PlaybackMode::Silent => {
                output.fill(0.0);
                reader.apply_fade(output);
            }
            PlaybackMode::Buffered => {
                underflow = reader.ready && available < output.len();
                if underflow {
                    reader.ready = false;
                }
                let starting = !reader.ready;
                if available >= reader.target.max(output.len()) {
                    reader.ready = true;
                }
                if reader.ready {
                    if starting {
                        reader.begin_fade();
                    }
                    for (index, slot) in output.iter_mut().enumerate() {
                        *slot = f32::from_bits(
                            self.queue[(head + index) % PLAYBACK_CAPACITY].load(Ordering::Relaxed),
                        );
                    }
                    reader.apply_fade(output);
                    head += output.len();
                } else {
                    fade_to_silence(output, reader.last);
                }
            }
        }
        self.head.store(head, Ordering::Release);
        reader.last = output.last().copied().unwrap_or_default();
        underflow
    }
}

#[cfg(any(test, target_os = "macos", target_os = "linux", target_os = "windows"))]
impl PlaybackCursor {
    fn reconfigure(&mut self, control: PlaybackControl) {
        self.generation = control.generation;
        self.target = control.target;
        self.mode = control.mode;
        self.ready = false;
        self.begin_fade();
        if let PlaybackMode::Oscillator(oscillator) = self.mode {
            let high = oscillator.phase < oscillator.duty;
            self.filter = PcmFilter::at_level(if high {
                oscillator.gain
            } else {
                -oscillator.gain
            });
        }
    }

    fn begin_fade(&mut self) {
        self.fade_from = self.last;
        self.fade_remaining = FADE_FRAMES;
    }

    fn apply_fade(&mut self, output: &mut [f32]) {
        let count = output.len().min(self.fade_remaining);
        for slot in &mut output[..count] {
            let weight = self.fade_remaining as f32 / FADE_FRAMES as f32;
            *slot = self.fade_from * weight + *slot * (1.0 - weight);
            self.fade_remaining -= 1;
        }
    }
}

#[cfg(any(test, target_os = "macos", target_os = "linux", target_os = "windows"))]
fn fade_to_silence(output: &mut [f32], last: f32) {
    for (index, slot) in output.iter_mut().enumerate() {
        *slot = last * (1.0 - (index as f32 / FADE_FRAMES as f32).min(1.0));
    }
}

type Samples = Arc<PlaybackBuffer>;

#[derive(Default)]
pub struct SpeakerOutput {
    taps: Vec<SpeakerTap>,
    /// Buffer length when analog speakers supply the level directly.
    analog: Option<u16>,
    clock: Option<(usize, [f64; 2])>,
    mode: PlaybackMode,
    dac: PwmDac,
    pending: Vec<f32>,
    samples: Samples,
    device: Option<Result<host::Output, ()>>,
    capture_only: bool,
    monitor: Arc<AudioMonitor>,
}

impl SpeakerOutput {
    pub fn with_monitor(monitor: Arc<AudioMonitor>) -> Self {
        Self {
            monitor,
            ..Self::default()
        }
    }

    pub(crate) fn capture_only(monitor: Arc<AudioMonitor>) -> Self {
        Self {
            capture_only: true,
            ..Self::with_monitor(monitor)
        }
    }

    pub(crate) fn is_capture_only(&self) -> bool {
        self.capture_only
    }

    pub fn configure(
        &mut self,
        sim: &Simulator,
        now: f64,
        running: bool,
        deadline: impl FnOnce(usize) -> Option<f64>,
    ) {
        self.analog = None;
        self.taps = sim.speaker_taps();
        self.clock = match self.taps.as_slice() {
            [tap] => sim.isolated_speaker_clock(tap.net),
            _ => None,
        };
        self.restart(sim, now, running, deadline);
        self.open_device(!self.taps.is_empty());
    }

    /// Plays the levels that an analog circuit supplies through
    /// [`Self::render_level`]. `buffer_ms` is `None` without a speaker.
    pub fn configure_analog(&mut self, buffer_ms: Option<u16>, now: f64, running: bool) {
        self.taps.clear();
        self.clock = None;
        self.analog = buffer_ms;
        self.pending.clear();
        self.mode = if running && buffer_ms.is_some() {
            PlaybackMode::Buffered
        } else {
            PlaybackMode::Silent
        };
        let buffer_ms = buffer_ms.unwrap_or(DEFAULT_SPEAKER_BUFFER_MS);
        let buffer_frames = usize::from(buffer_ms) * SAMPLE_RATE as usize / 1000;
        self.samples.reset(buffer_frames, self.mode);
        self.dac.reset(now, 0.0);
        self.open_device(self.analog.is_some());
    }

    pub fn is_analog(&self) -> bool {
        self.analog.is_some()
    }

    /// Holds `level`, from −1 to 1, from the last rendered time until `until`.
    pub fn render_level(&mut self, level: f32, until: f64) {
        if self.producing() {
            self.dac.level = level;
            self.dac.render_to(until, &mut self.pending);
        }
    }

    fn open_device(&mut self, active: bool) {
        if !active {
            self.device = None;
        } else if self.device.is_none() {
            self.monitor.generated.get_or_init(PcmHistory::default);
            if !self.capture_only {
                self.device = Some(host::Output::open(
                    Arc::clone(&self.samples),
                    Arc::clone(&self.monitor),
                ));
            }
        }
    }

    pub fn status(&self, running: bool) -> AudioStatus {
        match self.device {
            Some(_) if !self.available() => AudioStatus::Unavailable,
            Some(Ok(_)) if running => AudioStatus::Playing,
            _ => AudioStatus::Idle,
        }
    }

    pub fn available(&self) -> bool {
        self.device
            .as_ref()
            .is_some_and(|device| device.as_ref().is_ok_and(host::Output::available))
    }

    pub fn producing(&self) -> bool {
        (!self.taps.is_empty() || self.analog.is_some())
            && (!self.available() || matches!(self.mode, PlaybackMode::Buffered))
    }

    pub fn clock_index(&self) -> Option<usize> {
        self.clock.map(|(index, _)| index)
    }

    pub fn can_resume_oscillator(&self, sim: &Simulator) -> bool {
        matches!(self.mode, PlaybackMode::Buffered) && self.clock_level(sim).is_some()
    }

    fn clock_level(&self, sim: &Simulator) -> Option<(usize, [f64; 2], bool)> {
        let (index, durations) = self.clock?;
        match sim.source_value(index) {
            Signal::Bits(level @ (0 | 1), 1) => Some((index, durations, level == 1)),
            _ => None,
        }
    }

    pub fn restart(
        &mut self,
        sim: &Simulator,
        now: f64,
        running: bool,
        deadline: impl FnOnce(usize) -> Option<f64>,
    ) {
        self.pending.clear();
        let buffer_ms = self
            .taps
            .iter()
            .map(|tap| tap.buffer_ms)
            .max()
            .unwrap_or(DEFAULT_SPEAKER_BUFFER_MS);
        self.mode = if !running || self.taps.is_empty() {
            PlaybackMode::Silent
        } else if let Some((index, durations, high)) = self.clock_level(sim) {
            let remaining = deadline(index).map_or(durations[usize::from(high)], |end| end - now);
            PlaybackMode::Oscillator(Oscillator::new(
                durations,
                remaining,
                high,
                self.taps[0].gain,
            ))
        } else {
            PlaybackMode::Buffered
        };
        let buffer_frames = usize::from(buffer_ms) * SAMPLE_RATE as usize / 1000;
        self.samples.reset(buffer_frames, self.mode);
        self.dac.reset(now, self.level(sim));
    }

    pub fn render_to(&mut self, now: f64) {
        if self.dac.time < now && self.producing() {
            self.dac.render_to(now, &mut self.pending);
        }
    }

    pub fn update_level(&mut self, sim: &Simulator) {
        self.dac.level = self.level(sim);
    }

    pub fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        if let Some(history) = self.monitor.generated.get() {
            history.extend(&self.pending);
        }
        if self.available() {
            let dropped = self.samples.push(&self.pending);
            self.monitor.dropped.fetch_add(dropped, Ordering::Relaxed);
        }
        self.pending.clear();
    }

    fn level(&self, sim: &Simulator) -> f32 {
        let level: f32 = self
            .taps
            .iter()
            .map(|tap| match sim.net_signal(tap.net) {
                Signal::Bits(1, 1) => tap.gain,
                Signal::Bits(0, 1) => -tap.gain,
                _ => 0.0,
            })
            .sum();
        level / self.taps.len().max(1) as f32
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
mod host;

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
mod host {
    pub(super) struct Output;

    impl Output {
        pub(super) fn open(
            _: super::Samples,
            _: std::sync::Arc<super::AudioMonitor>,
        ) -> Result<Self, ()> {
            Err(())
        }

        pub(super) fn available(&self) -> bool {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analog_levels_render_at_the_host_rate_without_their_offset() {
        // A 440 Hz sine on a constant offset, supplied in 5 µs steps as an
        // analog circuit does.
        let mut speaker = SpeakerOutput {
            analog: Some(DEFAULT_SPEAKER_BUFFER_MS),
            mode: PlaybackMode::Buffered,
            ..SpeakerOutput::default()
        };
        speaker.dac.reset(0.0, 0.0);
        let step = 5e-6;
        for index in 1..=100_000 {
            let time = f64::from(index) * step;
            let level = 0.5 + 0.4 * (std::f64::consts::TAU * 440.0 * time).sin();
            speaker.render_level(level as f32, time);
        }
        assert!(speaker.is_analog() && speaker.producing());
        let samples = &speaker.pending;
        assert!(samples.len().abs_diff(SAMPLE_RATE as usize / 2) <= 1);
        // Skip the settling of the offset filter.
        let settled = &samples[samples.len() / 2..];
        let rises = settled
            .windows(2)
            .filter(|pair| pair[0] <= 0.0 && pair[1] > 0.0)
            .count();
        assert!(
            (109..=111).contains(&rises),
            "{rises} cycles in a quarter second"
        );
        let peak = settled
            .iter()
            .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
        assert!(
            (0.4 * OUTPUT_GAIN * 0.9..=0.4 * OUTPUT_GAIN * 1.1).contains(&peak),
            "{peak}"
        );
        let mean = settled.iter().sum::<f32>() / settled.len() as f32;
        assert!(mean.abs() < 0.01, "{mean}");
    }

    #[test]
    fn pcm_history_reads_and_writes_across_the_ring_boundary() {
        let history = PcmHistory::default();
        history
            .written
            .store(history.samples.len() - 2, Ordering::Relaxed);
        let samples = [0.125, -0.25, 0.5, -0.75];
        history.extend(&samples);

        let snapshot = history.snapshot();
        assert_eq!(snapshot.len(), HISTORY_SECONDS * SAMPLE_RATE as usize);
        assert_eq!(
            &snapshot[snapshot.len() - samples.len()..],
            &samples.map(pcm16)
        );
    }

    fn waveform(hz: f64, duty: f64) -> Vec<f32> {
        let mut dac = PwmDac::default();
        dac.reset(0.0, -1.0);
        let mut result = Vec::new();
        for cycle in 0..(hz / 4.0) as usize {
            dac.render_to((cycle as f64 + 1.0 - duty) / hz, &mut result);
            dac.level = 1.0;
            dac.render_to((cycle as f64 + 1.0) / hz, &mut result);
            dac.level = -1.0;
        }
        result
    }

    #[test]
    fn playback_reset_discards_old_audio_and_reprimes_with_new_samples() {
        let buffer = PlaybackBuffer::default();
        let mut cursor = PlaybackCursor::default();
        let mut output = [0.0; 256];
        assert_eq!(buffer.push(&[0.1; 4_096]), 0);
        assert!(!buffer.read(&mut output, &mut cursor));
        assert_eq!(output[100], 0.1);

        buffer.reset(512, PlaybackMode::Buffered);
        assert_eq!(buffer.push(&[0.2; 256]), 0);
        assert!(!buffer.read(&mut output, &mut cursor));
        assert!(!cursor.ready);
        assert_eq!(output[100], 0.0);
        assert_eq!(buffer.push(&[0.2; 256]), 0);
        assert!(!buffer.read(&mut output, &mut cursor));
        assert_eq!(output[100], 0.2);
    }

    #[test]
    fn playback_pulls_556_hz_without_any_simulator_samples() {
        let reference = waveform(556.0, 0.5);
        let half = 0.5 / 556.0;
        let oscillator = Oscillator::new([half, half], half, false, 1.0);
        let buffer = PlaybackBuffer::default();
        buffer.reset(2_880, PlaybackMode::Oscillator(oscillator));
        let mut reader = PlaybackCursor::default();
        let mut actual = vec![0.0; 4 * SAMPLE_RATE as usize];
        for block in actual.chunks_mut(257) {
            assert!(!buffer.read(block, &mut reader));
            assert!(reader.ready);
        }
        assert!(
            actual[FADE_FRAMES..]
                .iter()
                .zip(&reference[FADE_FRAMES..])
                .all(|(a, b)| (a - b).abs() < 1e-5)
        );
        assert_eq!(buffer.tail.load(Ordering::Relaxed), 0);
        let crossings: Vec<_> = actual[4_800..]
            .windows(2)
            .enumerate()
            .filter_map(|(index, pair)| (pair[0] < 0.0 && pair[1] >= 0.0).then_some(index))
            .collect();
        assert!((2167..=2169).contains(&crossings.len()));
        assert!(
            crossings
                .windows(2)
                .all(|pair| matches!(pair[1] - pair[0], 86 | 87))
        );
        if let Some(path) = std::env::var_os("LOGICRAFT_556_RENDER_CAPTURE") {
            let pcm: Vec<_> = actual.iter().map(|sample| pcm16(*sample)).collect();
            std::fs::write(path, listening_wav(pcm, SAMPLE_RATE)).unwrap();
        }

        let last = reader.last;
        buffer.reset(0, PlaybackMode::Silent);
        let mut first = [0.0; 17];
        let mut rest = [0.0; FADE_FRAMES];
        assert!(!buffer.read(&mut first, &mut reader));
        assert!(!buffer.read(&mut rest, &mut reader));
        assert_eq!(first[0], last);
        assert_eq!(
            rest[0],
            last * ((FADE_FRAMES - first.len()) as f32 / FADE_FRAMES as f32)
        );
        assert_eq!(rest[rest.len() - 1], 0.0);
    }

    #[test]
    fn only_an_isolated_automatic_clock_supplies_an_oscillator() {
        use crate::circuit::{Kind, Node, Point, Wire};
        use crate::examples::Example;
        let mut circuit = Example::PwmTone.circuit();
        let route = |sim: Simulator| sim.isolated_speaker_clock(sim.speaker_taps()[0].net);
        assert_eq!(
            route(Simulator::new(&circuit)),
            Some((0, circuit.nodes[0].clock_durations()))
        );

        circuit.nodes[0].realtime = false;
        assert_eq!(route(Simulator::new(&circuit)), None);
        circuit.nodes[0].realtime = true;

        let load = Point(220, 80);
        circuit.nodes.push(Node::new(Kind::Not, load, ""));
        circuit.wires.push(Wire(circuit.nodes[0].pos, load));
        assert_eq!(route(Simulator::new(&circuit)), None);
    }

    #[test]
    fn listening_wav_fades_clip_edges_and_preserves_interior_samples() {
        let source: Vec<_> = (1..=600).collect();
        let wav = listening_wav(source.clone(), SAMPLE_RATE);
        let samples: Vec<_> = wav[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|bytes| i16::from_le_bytes(*bytes))
            .collect();
        assert_eq!(samples.len(), source.len());
        assert_eq!(samples[0], 0);
        assert_eq!(samples.last(), Some(&0));
        assert_eq!(samples[240..360], source[240..360]);
        assert!(samples[100] < source[100]);
        assert!(samples[500] < source[500]);
    }

    #[test]
    fn telephone_pwm_reconstructs_both_dtmf_frequencies_through_the_speaker_dac() {
        let mut tone = crate::keypad::Tone::default();
        tone.select(Some(11), 0.0);
        let mut dac = PwmDac::default();
        dac.reset(0.0, -1.0);
        let mut samples = Vec::new();
        while let Some(edge) = tone.deadline().filter(|&edge| edge < 0.16) {
            dac.render_to(edge, &mut samples);
            dac.level = if tone.tick(edge) { 1.0 } else { -1.0 };
        }
        let signal = &samples[2_400..];
        let power_at = |frequency: f64| {
            let (sine, cosine) =
                signal
                    .iter()
                    .enumerate()
                    .fold((0.0, 0.0), |(sine, cosine), (i, &sample)| {
                        let phase =
                            std::f64::consts::TAU * i as f64 * frequency / f64::from(SAMPLE_RATE);
                        let (sin, cos) = phase.sin_cos();
                        (
                            sine + f64::from(sample) * sin,
                            cosine + f64::from(sample) * cos,
                        )
                    });
            sine * sine + cosine * cosine
        };
        let interference = power_at(770.0).max(power_at(1336.0));
        for frequency in [941.0, 1477.0] {
            let power = power_at(frequency);
            assert!(power > 100.0 && power > interference * 20.0);
        }
    }

    #[test]
    fn buffered_556_hz_audio_tolerates_bursty_production_and_reprimes_after_underflow() {
        let tone = waveform(556.0, 0.5);
        let buffer = PlaybackBuffer::default();
        buffer.reset(2_880, PlaybackMode::Buffered);
        let mut reader = PlaybackCursor::default();
        let mut output = [0.0; 256];
        let mut produced = 0;
        let mut started = false;
        for cursor in (0..tone.len()).step_by(256) {
            if cursor % 1_024 == 0 {
                assert_eq!(buffer.push(&tone[produced..cursor]), 0);
                produced = cursor;
            }
            buffer.read(&mut output, &mut reader);
            if started {
                assert!(reader.ready);
                assert!(output.iter().any(|sample| sample.abs() > 0.01));
            }
            started |= reader.ready;
        }
        assert!(started);
        while reader.ready {
            reader.last = 0.1;
            buffer.read(&mut output, &mut reader);
        }
        assert_eq!(output[0], 0.1);
        assert_eq!(output[64], 0.0);
        assert_eq!(buffer.push(&[0.1; 2_880]), 0);
        buffer.read(&mut output, &mut reader);
        assert!(reader.ready);
        assert!(output[0] < output[64]);
    }

    #[test]
    fn dac_keeps_audible_pitch_and_filters_dc_and_high_carriers() {
        let audio = waveform(440.0, 0.25);
        assert!((audio.len() as isize - 12_000).abs() <= 1);
        let audible = &audio[2400..];
        let crossings = audible
            .windows(2)
            .filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
            .count();
        assert!((86..=89).contains(&crossings));
        assert!(audio.iter().any(|&sample| sample.abs() > 0.05));
        assert!(audio.iter().all(|&sample| sample.abs() <= OUTPUT_GAIN));

        let mut dc = PwmDac::default();
        dc.reset(0.0, 1.0);
        let mut constant = Vec::new();
        dc.render_to(0.05, &mut constant);
        assert!(constant.iter().all(|sample| sample.abs() < 1e-6));
        let carrier = waveform(24_000.0, 0.25);
        let power = |samples: &[f32]| {
            samples.iter().map(|value| value * value).sum::<f32>() / samples.len() as f32
        };
        assert!(power(&carrier[2400..]) < power(audible) * 0.1);
    }
}
