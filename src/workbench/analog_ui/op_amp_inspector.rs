use super::{
    Arc, BLUE, DIM, MINT, MUTED, ORANGE, RichText, Stroke, TEXT, Ui, egui, format_quantity,
    model_inspector, pos2, text,
};
use crate::analog::op_amp::{
    Effect, FrequencyConditions, LM101A_SWING_REFERENCE, OpAmpSettings, Parameter, Region,
    SwingConditions, SwingStatus, maximum_undistorted_swing, output_swing,
};
use model_inspector::{PlotFrame, field, tick_label};

pub(super) fn effects(ui: &mut Ui, settings: &mut OpAmpSettings) {
    let any_enabled = Effect::ALL.iter().any(|&effect| settings.enabled(effect));
    model_inspector::effects(ui, any_enabled, |ui, disable_all| {
        if disable_all {
            settings.disable_all();
        }
        for effect in Effect::ALL {
            let enabled = settings.enabled(effect);
            let row = model_inspector::effect_row(
                ui,
                effect.label(),
                enabled,
                effect == Effect::OutputSwing && enabled,
            );
            if row.enabled != enabled {
                settings.set_enabled(effect, row.enabled);
            }
            row.parameters(ui, |ui| {
                for &parameter in effect.parameters() {
                    let mut value = settings.value(parameter);
                    if field(
                        ui,
                        parameter.label(),
                        parameter.unit(),
                        &mut value,
                        parameter.range(),
                    ) && let Err(message) = settings.set_value(parameter, value)
                    {
                        text(ui, message, 11.0, ORANGE);
                    }
                }
            });
        }
    });
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Plot {
    #[default]
    OutputSwing,
    FullPower,
}

impl Plot {
    const ALL: [Self; 2] = [Self::OutputSwing, Self::FullPower];

    fn label(self) -> &'static str {
        match self {
            Self::OutputSwing => "Output swing vs. current",
            Self::FullPower => "Full-power response",
        }
    }

    fn axis_labels(self) -> [&'static str; 2] {
        match self {
            Self::OutputSwing => ["Output current (mA)", "Output swing (V)"],
            Self::FullPower => ["Frequency (Hz)", "Output swing (Vpp)"],
        }
    }

    fn units(self) -> [&'static str; 2] {
        match self {
            Self::OutputSwing => ["A", "V"],
            Self::FullPower => ["Hz", "Vpp"],
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct PreviewConditions {
    rails: SwingConditions,
    load: f64,
    gain: f64,
    bias: f64,
}

impl Default for PreviewConditions {
    fn default() -> Self {
        Self {
            rails: SwingConditions {
                positive_rail_v: 15.0,
                negative_rail_v: -15.0,
                temperature_c: 25.0,
            },
            load: 2_000.0,
            gain: 1.0,
            bias: 0.0,
        }
    }
}

struct PlotPoint {
    x: f64,
    y: Option<f64>,
    region: Region,
    status: SwingStatus,
}

impl PlotPoint {
    fn bound(&self) -> Option<f64> {
        if self.status == SwingStatus::Bounded {
            self.y
        } else {
            None
        }
    }
}

struct CachedPreview {
    settings: OpAmpSettings,
    conditions: PreviewConditions,
    plot: Plot,
    series: [Vec<PlotPoint>; 2],
}

impl CachedPreview {
    fn new(settings: OpAmpSettings, conditions: PreviewConditions, plot: Plot) -> Self {
        let series = match plot {
            Plot::OutputSwing => {
                let extent = if settings.enabled(Effect::CurrentLimit) {
                    settings
                        .value(Parameter::SourceLimit)
                        .max(settings.value(Parameter::SinkLimit))
                        * 1.25
                } else {
                    0.04
                };
                let output = output_swing(&settings, conditions.rails, extent, 81);
                [output.source, output.sink].map(|series| {
                    series
                        .into_iter()
                        .map(|sample| PlotPoint {
                            x: sample.output_current_a,
                            y: sample.output_voltage_v,
                            status: sample.status,
                            region: sample.region,
                        })
                        .collect()
                })
            }
            Plot::FullPower => {
                let frequencies = std::array::from_fn::<_, 101, _>(|index| {
                    10_f64.powf(2.0 + index as f64 / 20.0)
                });
                let samples = maximum_undistorted_swing(
                    &settings,
                    FrequencyConditions {
                        positive_rail_v: conditions.rails.positive_rail_v,
                        negative_rail_v: conditions.rails.negative_rail_v,
                        temperature_c: conditions.rails.temperature_c,
                        load_ohms: conditions.load,
                        closed_loop_gain: conditions.gain,
                        output_bias_v: conditions.bias,
                    },
                    &frequencies,
                );
                [
                    samples
                        .into_iter()
                        .map(|sample| PlotPoint {
                            x: sample.frequency_hz,
                            y: sample.output_peak_to_peak_v,
                            region: sample.region,
                            status: sample.status,
                        })
                        .collect(),
                    Vec::new(),
                ]
            }
        };
        Self {
            settings,
            conditions,
            plot,
            series,
        }
    }
}

pub(super) fn characteristics(ui: &mut Ui, settings: OpAmpSettings) {
    model_inspector::curves(ui, |ui| {
        let id = ui.id().with("op-amp preview");
        let cached = ui.data(|data| data.get_temp::<Arc<CachedPreview>>(id));
        let mut conditions = cached
            .as_ref()
            .map_or_else(PreviewConditions::default, |cache| cache.conditions);
        let mut plot = cached.as_ref().map_or(Plot::default(), |cache| cache.plot);
        crate::widgets::menu_field(ui, "characteristic plot", plot.label(), |ui| {
            for choice in Plot::ALL {
                ui.selectable_value(&mut plot, choice, choice.label());
            }
        });
        model_inspector::plot_conditions(ui, |ui| {
            field(
                ui,
                "Positive rail",
                "V",
                &mut conditions.rails.positive_rail_v,
                -1000.0..=1000.0,
            );
            field(
                ui,
                "Negative rail",
                "V",
                &mut conditions.rails.negative_rail_v,
                -1000.0..=1000.0,
            );
            if plot == Plot::FullPower {
                field(
                    ui,
                    "Resistive load",
                    "Ω",
                    &mut conditions.load,
                    0.001..=1e12,
                );
                field(
                    ui,
                    "Closed-loop gain",
                    "V/V",
                    &mut conditions.gain,
                    1.0..=1e6,
                );
                field(
                    ui,
                    "Output DC bias",
                    "V",
                    &mut conditions.bias,
                    -1000.0..=1000.0,
                );
            }
        });
        let preview = cached
            .filter(|cache| {
                cache.conditions == conditions && cache.settings == settings && cache.plot == plot
            })
            .unwrap_or_else(|| {
                let cache = Arc::new(CachedPreview::new(settings, conditions, plot));
                ui.data_mut(|data| data.insert_temp(id, Arc::clone(&cache)));
                cache
            });
        let reference_id = id.with("reference overlay");
        let mut reference_on = ui
            .data(|data| data.get_temp::<bool>(reference_id))
            .unwrap_or(false);
        let reference = if preview.plot == Plot::OutputSwing {
            let matches_conditions = conditions.rails.positive_rail_v == 15.0
                && conditions.rails.negative_rail_v == -15.0
                && conditions.rails.temperature_c == 25.0;
            crate::widgets::Property::inspector("TI LM101A reference")
                .enabled(matches_conditions)
                .disabled_hover("TI Figure 11 uses ±15 V and 25 °C")
                .toggle(ui, &mut reference_on);
            if reference_on && !matches_conditions {
                ui.label(
                    RichText::new("Reference uses ±15 V and 25 °C")
                        .size(11.0)
                        .color(MUTED),
                );
            }
            ui.data_mut(|data| data.insert_temp(reference_id, reference_on));
            matches_conditions && reference_on
        } else {
            false
        };
        characteristic_plot(ui, preview.plot, &preview.series, reference);
    });
}

// Draws and hit-tests O(n) fixture samples using O(n) transient paint storage.
fn characteristic_plot(ui: &mut Ui, kind: Plot, lines: &[Vec<PlotPoint>; 2], reference: bool) {
    let samples = || lines.iter().flatten();
    let reference_points = if reference {
        LM101A_SWING_REFERENCE.as_slice()
    } else {
        &[]
    };
    let voltage_span = samples()
        .filter_map(PlotPoint::bound)
        .map(f64::abs)
        .chain(reference_points.iter().map(|&(_, voltage)| voltage))
        .fold(1.0_f64, f64::max);
    let (x_min, x_max, y_min) = match kind {
        Plot::OutputSwing => {
            let current_span = samples()
                .map(|point| point.x.abs())
                .chain(
                    reference_points
                        .iter()
                        .map(|&(milliamps, _)| milliamps * 1e-3),
                )
                .reduce(f64::max)
                .filter(|span| *span > 0.0)
                .unwrap_or(0.001);
            (-current_span, current_span, -voltage_span)
        }
        Plot::FullPower => (2.0, 7.0, 0.0),
    };
    let x_axis = |value: f64| match kind {
        Plot::OutputSwing => value,
        Plot::FullPower => value.log10(),
    };
    let Some(frame) = PlotFrame::new(
        ui,
        kind.label(),
        kind.axis_labels(),
        [y_min, (y_min + voltage_span) * 0.5, voltage_span].map(|value| tick_label(value, "")),
    ) else {
        return;
    };
    let plot = frame.area;
    let fraction = |value: f64| ((x_axis(value) - x_min) / (x_max - x_min)) as f32;
    let position = |x: f64, y: f64| {
        pos2(
            plot.left() + fraction(x) * plot.width(),
            plot.bottom() - ((y - y_min) / (voltage_span - y_min)) as f32 * plot.height(),
        )
    };
    let x_ticks = match kind {
        Plot::OutputSwing => [x_min, 0.0, x_max].map(|x| (fraction(x), tick_label(x * 1e3, ""))),
        Plot::FullPower => {
            [100.0, 30_000.0, 10_000_000.0].map(|x| (fraction(x), tick_label(x, "")))
        }
    };
    frame.x_ticks(x_ticks);
    let plot_painter = frame.plot_painter();
    if reference {
        for side in [-1.0, 1.0] {
            let path: Vec<_> = reference_points
                .iter()
                .map(|&(milliamps, voltage)| position(side * milliamps * 1e-3, side * voltage))
                .collect();
            plot_painter.extend(egui::Shape::dashed_line(
                &path,
                Stroke::new(1.2, ORANGE),
                4.0,
                3.0,
            ));
        }
    }
    for (line, color) in lines.iter().zip([BLUE, MINT]) {
        let mut previous = None;
        for point in line {
            let Some(voltage) = point.bound() else {
                previous = None;
                continue;
            };
            let next = position(point.x, voltage);
            if let Some(start) = previous {
                plot_painter.line_segment([start, next], Stroke::new(1.8, color));
            }
            if previous.is_none()
                || kind == Plot::OutputSwing
                    && matches!(point.region, Region::SourceLimit | Region::SinkLimit)
            {
                plot_painter.circle_filled(next, 2.5, color);
            }
            previous = Some(next);
        }
    }
    if kind == Plot::OutputSwing {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Source").size(11.0).color(BLUE));
            ui.label(RichText::new("Sink").size(11.0).color(MINT));
        });
    }
    if reference {
        ui.label(
            RichText::new("TI Fig. 11 · typical · ±15 V, 25 °C")
                .size(11.0)
                .color(ORANGE),
        );
    }
    if let Some(pointer) = frame
        .response
        .hover_pos()
        .filter(|pointer| plot.contains(*pointer))
    {
        let x_coord = x_min + f64::from((pointer.x - plot.left()) / plot.width()) * (x_max - x_min);
        let line = &lines[usize::from(kind == Plot::OutputSwing && x_coord < 0.0)];
        if let Some(point) = line.iter().min_by(|left, right| {
            (x_axis(left.x) - x_coord)
                .abs()
                .total_cmp(&(x_axis(right.x) - x_coord).abs())
        }) {
            let x = position(point.x, 0.0).x;
            plot_painter.vline(x, plot.y_range(), Stroke::new(1.0, DIM));
            let [x_unit, y_unit] = kind.units();
            let detail = if let Some(voltage) = point.bound() {
                plot_painter.circle_filled(position(point.x, voltage), 3.2, TEXT);
                format!(
                    "{} · {}",
                    format_quantity(voltage, y_unit),
                    point.region.label()
                )
            } else {
                status_label(kind, point.status).into()
            };
            ui.label(
                RichText::new(format!("{} · {detail}", format_quantity(point.x, x_unit)))
                    .size(11.0),
            );
            return;
        }
    }
    let summary = samples().next().and_then(|first| {
        if first.status != SwingStatus::Bounded
            && samples().all(|sample| sample.status == first.status)
        {
            Some(status_label(kind, first.status))
        } else if kind == Plot::OutputSwing
            && samples().any(|sample| sample.status == SwingStatus::Unbounded)
            && samples().all(|sample| {
                matches!(
                    sample.status,
                    SwingStatus::Unbounded | SwingStatus::Infeasible
                )
            })
        {
            Some("Voltage is unlimited within the current limits")
        } else {
            None
        }
    });
    if let Some(summary) = summary {
        ui.label(RichText::new(summary).size(11.0).color(MUTED));
    }
}

fn status_label(plot: Plot, status: SwingStatus) -> &'static str {
    if plot == Plot::FullPower && status == SwingStatus::Infeasible {
        "Output bias outside model limits"
    } else {
        status.label()
    }
}
