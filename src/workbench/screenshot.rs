//! Screenshot view selection and native or offscreen capture.
use std::sync::Mutex;

use super::{
    AnalogTraceTarget, Analysis, Arc, Context, Duration, Instant, PathBuf, Pos2, Rect, Selected,
    Vec2, Workbench, configure, egui, snapshot,
};

const NATIVE_RETRY_FRAME: u16 = 120;
const OFFSCREEN_FALLBACK_FRAME: u16 = 150;
const OFFSCREEN_FALLBACK_TIMEOUT: Duration = Duration::from_secs(5);
const CAPTURE_REPAINT_INTERVAL: Duration = Duration::from_millis(16);
const OFFSCREEN_VIEWPORT_POINTS: std::ops::Range<f32> = 100.0..10_000.0;

pub(super) struct Snapshot {
    path: PathBuf,
    frames: u16,
    started: Instant,
    /// The window's pixels, once the native capture delivers them.
    captured: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
}

impl Snapshot {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            path,
            frames: 0,
            started: Instant::now(),
            captured: Arc::default(),
        }
    }
}

impl Workbench {
    pub(super) fn poll_snapshot(&mut self, ctx: &Context, frame: &eframe::Frame) {
        if let Some(shot) = &self.shot {
            if shot.started.elapsed() >= OFFSCREEN_FALLBACK_TIMEOUT {
                self.snapshot_offscreen(ctx, frame);
            } else {
                ctx.request_repaint_after(CAPTURE_REPAINT_INTERVAL);
            }
        }
    }

    /// Preselect what a `--screenshot` run shows. `view` is a comma separated
    /// list of `signals`, `node=<index>`, `wire=<index>` and `measure`.
    /// `measure` opens the scope with its measurement panel and, in an analog
    /// circuit, plots the terminals of the selected node.
    pub fn screenshot_view(&mut self, view: &str) {
        for item in view.split(',') {
            let index = |text: &str| text.parse::<usize>().ok();
            match item.split_once('=') {
                Some(("node", text)) => {
                    if let Some(index) =
                        index(text).filter(|&index| index < self.circuit().nodes.len())
                    {
                        self.select(Some(Selected::Node(index)));
                    }
                }
                Some(("wire", text)) => {
                    if let Some(index) =
                        index(text).filter(|&index| index < self.circuit().wires.len())
                    {
                        self.select(Some(Selected::Wire(index)));
                    }
                }
                _ if item == "signals" => self.signals_tab = true,
                _ if item == "measure" => {
                    self.set_analysis_mode(Some(Analysis::Timing));
                    if self.circuit().analog.is_some() {
                        self.analog_timing_view.show_measurements();
                        if let Some(Selected::Node(index)) = self.selected {
                            let node = self.circuit().nodes[index].clone();
                            for (pin, point) in node.positioned_pins() {
                                let name = format!("{} {}", node.display_label(), pin.name);
                                self.trace_analog(AnalogTraceTarget::Voltage(point), name);
                            }
                        }
                    } else {
                        self.timing_view.show_measurements();
                    }
                }
                _ => {}
            }
        }
    }

    fn finish_snapshot(&mut self, ctx: &Context, result: Result<(), String>) {
        if let Err(error) = result {
            eprintln!("Could not save screenshot: {error}");
            std::process::exit(1);
        }
        self.allow_close = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn snapshot_offscreen(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let Some(shot) = self.shot.take() else {
            return;
        };
        let capture = Context::default();
        configure(&capture);
        let (size, scale, time) = ctx.input(|input| {
            let size = input.viewport_rect().size();
            let size = if OFFSCREEN_VIEWPORT_POINTS.contains(&size.x)
                && OFFSCREEN_VIEWPORT_POINTS.contains(&size.y)
            {
                size
            } else {
                Vec2::from(snapshot::WINDOW_SIZE)
            };
            (
                size,
                input.viewport().native_pixels_per_point.unwrap_or(1.0),
                input.time,
            )
        });
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(time),
            ..Default::default()
        };
        raw.viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(scale);
        let output = capture.run_ui(raw, |ui| self.draw(ui));
        let result = frame
            .wgpu_render_state()
            .ok_or_else(|| "The graphics device is unavailable".to_owned())
            .and_then(|state| snapshot::render(state, &capture, output, size, &shot.path));
        self.finish_snapshot(ctx, result);
    }

    pub(super) fn capture_frame(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let Some(shot) = &mut self.shot else {
            return;
        };
        shot.frames += 1;
        let image = shot
            .captured
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(image) = image {
            let result = snapshot::write(&shot.path, &image);
            self.shot = None;
            self.finish_snapshot(ctx, result);
        } else if shot.frames == NATIVE_RETRY_FRAME {
            let captured = Arc::clone(&shot.captured);
            let repaint = ctx.clone();
            ctx.request_screenshot(move |image| {
                *captured
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(image);
                repaint.request_repaint();
            });
        } else if shot.frames >= OFFSCREEN_FALLBACK_FRAME {
            // An occluded Metal window can refuse drawable textures. Capture
            // the same egui view with wgpu even when the surface is unavailable.
            self.snapshot_offscreen(ctx, frame);
        }
    }
}
