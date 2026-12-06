use super::{
    Arc, BLUE, Color32, DIM, MINT, MUTED, ORANGE, RichText, Stroke, TEXT, Ui, egui,
    format_quantity, model_inspector, pos2, text,
};
use crate::analog::semiconductor::preview::{Curve, Plot, Reference};
use crate::analog::semiconductor::{Effect, Family, Parameter, Settings};
use crate::widgets::Property;
use model_inspector::{PlotFrame, field, tick_label};

pub(super) fn base_fields(ui: &mut Ui, settings: &mut Settings) {
    let family = settings.family();
    if family != Family::Diode {
        let labels = if family == Family::Bjt {
            ["NPN", "PNP"]
        } else {
            ["N-channel", "P-channel"]
        };
        let mut negative = settings.negative();
        Property::inspector("Polarity").choice(
            ui,
            &mut negative,
            [(false, labels[0]), (true, labels[1])],
        );
        settings.set_negative(negative);
    }
    parameter_group(ui, settings, family.base_parameters());
}

pub(super) fn effects(ui: &mut Ui, settings: &mut Settings) {
    let family = settings.family();
    let any_enabled = family
        .effects()
        .iter()
        .any(|&effect| settings.enabled(effect));
    model_inspector::effects(ui, any_enabled, |ui, disable_all| {
        if disable_all {
            settings.disable_all();
        }
        for &effect in family.effects() {
            let enabled = settings.enabled(effect);
            let row = model_inspector::effect_row(ui, effect.label(family), enabled, false);
            if row.enabled != enabled {
                settings.set_enabled(effect, row.enabled);
            }
            row.parameters(ui, |ui| {
                parameter_group(ui, settings, effect.parameters(family))
            });
        }
    });
}

fn parameter_group(ui: &mut Ui, settings: &mut Settings, parameters: &[Parameter]) {
    for &parameter in parameters {
        let mut value = settings.value(parameter);
        if field(
            ui,
            match parameter {
                Parameter::SaturationCurrent => "Sat. current",
                Parameter::ForwardGain => "Forward gain",
                Parameter::ReverseGain => "Reverse gain",
                Parameter::ChannelCoefficient => "Channel coeff.",
                Parameter::Threshold => "Threshold",
                Parameter::ChannelLengthModulation => "Channel modulation",
                _ => parameter.label(),
            },
            parameter.unit(),
            &mut value,
            parameter.range(),
        ) && let Err(message) = settings.set_value(parameter, value)
        {
            text(ui, message, 11.0, ORANGE);
        }
    }
}

pub(in crate::workbench) struct CachedCurve {
    plot: Plot,
    settings: Settings,
    values: [f64; 3],
    temperature: Option<f64>,
    pub(super) curve: Curve,
}

impl CachedCurve {
    // Keeping S fixture samples takes O(S) retained space. The cost of
    // evaluating them is that of Plot::evaluate for the selected fixture.
    pub(super) fn new(
        plot: Plot,
        settings: Settings,
        values: [f64; 3],
        temperature: Option<f64>,
    ) -> Self {
        Self {
            plot,
            settings,
            values,
            temperature,
            curve: plot.evaluate(preview_settings(settings, temperature), values),
        }
    }

    pub(super) fn reference(&self) -> Option<Reference> {
        self.plot
            .reference(preview_settings(self.settings, self.temperature), self.values)
    }
}

fn preview_settings(mut settings: Settings, temperature: Option<f64>) -> Settings {
    if let Some(value) = temperature {
        let _ = settings.set_value(Parameter::JunctionTemperature, value);
    }
    settings
}

pub(super) fn characteristics(
    ui: &mut Ui,
    settings: Settings,
    requested: Option<(&Arc<CachedCurve>, bool)>,
) -> bool {
    model_inspector::curves(ui, requested.is_some(), |ui| {
        let plots = Plot::for_family(settings.family());
        let selection = ui.scope_id().with("semiconductor plot");
        let mut index = requested
            .and_then(|(cache, _)| plots.iter().position(|&plot| plot == cache.plot))
            .or_else(|| ui.data(|data| data.get_temp::<usize>(selection)))
            .filter(|&index| index < plots.len())
            .unwrap_or(0);
        crate::widgets::menu_field(ui, selection, plots[index].label(), |ui| {
            for (candidate, plot) in plots.iter().enumerate() {
                ui.selectable_value(&mut index, candidate, plot.label());
            }
        });
        ui.data_mut(|data| data.insert_temp(selection, index));
        let plot = plots[index];
        let cache_id = selection.with((settings.family() as u8, index));
        let requested = requested.filter(|(cache, _)| cache.plot == plot);
        let cached = requested
            .map(|(cache, _)| Arc::clone(cache))
            .or_else(|| ui.data(|data| data.get_temp::<Arc<CachedCurve>>(cache_id)));
        let mut values = cached
            .as_ref()
            .map_or_else(|| plot.defaults(), |cached| cached.values);
        let mut temperature = cached.as_ref().and_then(|cached| cached.temperature);
        model_inspector::plot_conditions(ui, requested.is_some(), |ui| {
            for (value, setting) in values.iter_mut().zip(plot.fields()) {
                field(
                    ui,
                    setting.label,
                    setting.unit,
                    value,
                    setting.range.clone(),
                );
            }
            if settings.enabled(Effect::Temperature) {
                let mut override_temperature = temperature.is_some();
                Property::inspector("Set preview temperature")
                    .toggle(ui, &mut override_temperature);
                if override_temperature {
                    let parameter = Parameter::JunctionTemperature;
                    let value = temperature.get_or_insert_with(|| settings.value(parameter));
                    field(
                        ui,
                        "Preview temperature",
                        parameter.unit(),
                        value,
                        parameter.range(),
                    );
                } else {
                    temperature = None;
                }
            }
        });
        let cached = cached.filter(|cache| {
            cache.settings == settings && cache.values == values && cache.temperature == temperature
        });
        let update_cache = requested.is_some() || cached.is_none();
        let cache = cached
            .unwrap_or_else(|| Arc::new(CachedCurve::new(plot, settings, values, temperature)));
        if update_cache {
            ui.data_mut(|data| data.insert_temp(cache_id, Arc::clone(&cache)));
        }
        let reference = cache.reference().filter(|_| {
            let reference_id = cache_id.with("datasheet reference");
            let mut visible = requested
                .map(|(_, enabled)| enabled)
                .or_else(|| ui.data(|data| data.get_temp::<bool>(reference_id)))
                .unwrap_or(false);
            if Property::inspector("Datasheet reference").toggle(ui, &mut visible)
                || requested.is_some()
            {
                ui.data_mut(|data| data.insert_temp(reference_id, visible));
            }
            visible
        });
        chart(ui, plot, &cache.curve, reference);
    })
}

const SERIES: [Color32; 3] = [BLUE, MINT, ORANGE];

// Both drawing and pointer selection traverse the small, cached fixture series once.
fn chart(ui: &mut Ui, plot: Plot, curve: &Curve, reference: Option<Reference>) {
    if let Some(status) = curve.status {
        ui.label(RichText::new(status).size(11.0).color(MUTED));
        return;
    }
    let points = || curve.series.iter().flat_map(|series| &series.points);
    let log_floor = match plot {
        Plot::Forward => Some(1e-6),
        Plot::Reverse => Some(1e-10),
        Plot::Transfer | Plot::Drain => Some(0.1),
        _ => None,
    };
    let coordinates = |[x, y]: [f64; 2]| {
        [
            if plot.log_x() { x.log10() } else { x },
            log_floor.map_or(y, |floor| if y >= floor { y.log10() } else { f64::NAN }),
        ]
    };
    let mut low = [f64::INFINITY; 2];
    let mut high = [f64::NEG_INFINITY; 2];
    for &point in points() {
        for (axis, value) in coordinates(point).into_iter().enumerate() {
            if value.is_finite() {
                low[axis] = low[axis].min(value);
                high[axis] = high[axis].max(value);
            }
        }
    }
    if let Some(reference) = reference {
        for [x, y] in reference.points.iter().copied().map(coordinates) {
            if x >= low[0] && x <= high[0] && y.is_finite() {
                low[1] = low[1].min(y);
                high[1] = high[1].max(y);
            }
        }
    }
    if low.iter().any(|limit| !limit.is_finite()) {
        ui.label(
            RichText::new("No samples in the plot range.")
                .size(11.0)
                .color(MUTED),
        );
        return;
    }
    let [(x_label, x_unit), (y_label, y_unit)] = plot.axes();
    let log = [plot.log_x(), log_floor.is_some()];
    for axis in 0..2 {
        let middle = low[axis].midpoint(high[axis]);
        // Pad near-flat ranges so the tick labels give useful context for a constant trace.
        let unitless = if axis == 0 {
            x_unit.is_empty()
        } else {
            y_unit.is_empty()
        };
        let minimum = if log[axis] {
            0.025
        } else {
            (middle.abs() * 0.01).max(if unitless { 0.01 } else { 1e-15 })
        };
        if high[axis] - low[axis] < 2.0 * minimum {
            low[axis] = middle - minimum;
            high[axis] = middle + minimum;
        }
    }
    let tick = |axis: usize, fraction: f64, unit: &str| {
        let value = (high[axis] - low[axis]).mul_add(fraction, low[axis]);
        tick_label(if log[axis] { 10_f64.powf(value) } else { value }, unit)
    };
    let fractions = [0.0, 0.5, 1.0];
    let Some(frame) = PlotFrame::new(
        ui,
        plot.label(),
        [x_label, y_label],
        fractions.map(|f| tick(1, f, y_unit)),
    ) else {
        return;
    };
    frame.x_ticks(fractions.map(|f| (f as f32, tick(0, f, x_unit))));
    let rect = frame.area;
    let position = |[x, y]: [f64; 2]| {
        pos2(
            rect.left() + rect.width() * ((x - low[0]) / (high[0] - low[0])) as f32,
            rect.bottom() - rect.height() * ((y - low[1]) / (high[1] - low[1])) as f32,
        )
    };
    let plot_painter = frame.plot_painter();
    if let Some(reference) = reference {
        let path: Vec<_> = reference
            .points
            .iter()
            .copied()
            .map(coordinates)
            .map(position)
            .collect();
        plot_painter.extend(egui::Shape::dashed_line(
            &path,
            Stroke::new(1.2, ORANGE),
            4.0,
            3.0,
        ));
        ui.label(RichText::new(reference.label).size(11.0).color(ORANGE));
    }
    for (index, series) in curve.series.iter().enumerate() {
        let line = series
            .points
            .iter()
            .copied()
            .map(coordinates)
            .map(position)
            .filter(|pos| pos.x.is_finite() && pos.y.is_finite())
            .collect();
        plot_painter.add(egui::Shape::line(
            line,
            Stroke::new(1.6, SERIES[index % SERIES.len()]),
        ));
    }
    if curve.series.iter().any(|series| !series.label.is_empty()) {
        ui.horizontal_wrapped(|ui| {
            for (index, series) in curve.series.iter().enumerate() {
                if !series.label.is_empty() {
                    ui.label(
                        RichText::new(&series.label)
                            .size(10.0)
                            .color(SERIES[index % SERIES.len()]),
                    );
                }
            }
        });
    }
    if let Some(pointer) = frame
        .response
        .hover_pos()
        .filter(|pointer| rect.contains(*pointer))
        && let Some(point) = points()
            .filter(|point| coordinates(**point).iter().all(|value| value.is_finite()))
            .min_by(|a, b| {
                position(coordinates(**a))
                    .distance_sq(pointer)
                    .total_cmp(&position(coordinates(**b)).distance_sq(pointer))
            })
    {
        let cursor = position(coordinates(*point));
        plot_painter.vline(cursor.x, rect.y_range(), Stroke::new(1.0, DIM));
        plot_painter.circle_filled(cursor, 3.0, TEXT);
        ui.label(
            RichText::new(format!(
                "{} · {}",
                format_quantity(point[0], x_unit),
                format_quantity(point[1], y_unit)
            ))
            .size(11.0),
        );
    }
}
