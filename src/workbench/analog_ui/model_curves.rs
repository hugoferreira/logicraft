//! Characteristic curve data shared by MCP and the analog Inspector.
use super::{Arc, Context, Node, op_amp_inspector as op, semiconductor_inspector as semi};
use crate::analog::op_amp::OpAmpSettings;
use crate::analog::semiconductor::preview::{Field, Plot};
use crate::analog::semiconductor::{Effect, Parameter, Settings};
use crate::circuit::Kind;
use crate::storage::model_library::Model;
use serde_json::{Map, Value, json};

pub(in crate::workbench) enum Preview {
    OpAmp(Arc<op::CachedPreview>),
    Semiconductor(Arc<semi::CachedCurve>),
}

pub(in crate::workbench) struct DisplayRequest {
    pub(in crate::workbench) ctx: Context,
    pub(in crate::workbench) preview: Preview,
    pub(in crate::workbench) reference: bool,
}

pub(in crate::workbench) fn model(node: &Node) -> Option<Model> {
    if node.kind == Kind::Analog(crate::analog::Part::ConfigurableOpAmp) {
        Some(Model::OpAmp(node.analog.op_amp()))
    } else {
        node.semiconductor_settings().map(Model::Semiconductor)
    }
}

// In addition to the evaluation cost of the selected fixture, preparing
// the response takes O(S + P * F + U * F) time for S samples, P plots,
// at most F fields per plot, and U supplied fields. The preview retains
// O(S) samples and the JSON reply owns O(S + P * F) output.
pub(in crate::workbench) fn evaluate(
    model: Model,
    plot: Option<&str>,
    overrides: &Map<String, Value>,
    reference: bool,
) -> Result<(Preview, Value), String> {
    let (preview, mut reply) = match model {
        Model::OpAmp(settings) => op_amp(settings, plot, overrides, reference)?,
        Model::Semiconductor(settings) => semiconductor(settings, plot, overrides, reference)?,
    };
    reply["family"] = json!(model.family().label());
    Ok((preview, reply))
}

fn fields_json(fields: &[Field]) -> Vec<Value> {
    fields
        .iter()
        .map(|field| {
            json!({
                "id": field.id,
                "label": field.label,
                "unit": field.unit,
                "default": field.default,
                "min": field.range.start(),
                "max": field.range.end(),
            })
        })
        .collect()
}

fn conditions(fields: &[Field], overrides: &Map<String, Value>) -> Result<Vec<f64>, String> {
    for key in overrides.keys() {
        if !fields.iter().any(|field| field.id == key) {
            return Err(format!("Condition `{key}` does not apply to this plot."));
        }
    }
    fields
        .iter()
        .map(|field| match overrides.get(field.id) {
            None => Ok(field.default),
            Some(value) => value
                .as_f64()
                .filter(|value| field.range.contains(value))
                .ok_or_else(|| {
                    format!(
                        "Condition `{}` must be between {} and {} {}.",
                        field.id,
                        field.range.start(),
                        field.range.end(),
                        field.unit
                    )
                }),
        })
        .collect()
}

fn conditions_json(fields: &[Field], values: &[f64]) -> Map<String, Value> {
    fields
        .iter()
        .zip(values)
        .map(|(field, &value)| (field.id.to_owned(), json!(value)))
        .collect()
}

fn op_amp(
    settings: OpAmpSettings,
    plot: Option<&str>,
    overrides: &Map<String, Value>,
    reference: bool,
) -> Result<(Preview, Value), String> {
    let plot = match plot {
        None => op::Plot::default(),
        Some(id) => op::Plot::ALL
            .into_iter()
            .find(|plot| plot.id() == id)
            .ok_or_else(|| format!("No op-amp plot `{id}`."))?,
    };
    let mut parameters = op::PreviewConditions::default();
    let values = conditions(plot.fields(), overrides)?;
    for (parameter, &value) in parameters.values_mut().into_iter().zip(&values) {
        *parameter = value;
    }
    let preview = Arc::new(op::CachedPreview::new(settings, parameters, plot));
    let plots: Vec<_> = op::Plot::ALL
        .into_iter()
        .map(|plot| json!({"id": plot.id(), "label": plot.label(), "conditions": fields_json(plot.fields())}))
        .collect();
    let labels: &[&str] = match plot {
        op::Plot::OutputSwing => &["Source", "Sink"],
        op::Plot::FullPower => &["Full-power response"],
    };
    let series: Vec<_> = labels
        .iter()
        .zip(&preview.series)
        .map(|(label, line)| {
            let points: Vec<_> = line
                .iter()
                .map(|point| {
                    json!({
                        "x": point.x,
                        "y": point.y,
                        "status": op::status_label(plot, point.status),
                        "region": point.region.label(),
                    })
                })
                .collect();
            json!({"label": label, "points": points})
        })
        .collect();
    let available = preview.reference_available();
    let overlay = (reference && available).then(|| json!({
        "label": op::SWING_REFERENCE_LABEL,
        "series": [
            {"label": "Source", "points": op::swing_reference(false).map(point_json).collect::<Vec<_>>()},
            {"label": "Sink", "points": op::swing_reference(true).map(point_json).collect::<Vec<_>>()},
        ],
    }));
    let [x_unit, y_unit] = plot.units();
    let axes = match plot {
        op::Plot::OutputSwing => [("Output current", x_unit), ("Output swing", y_unit)],
        op::Plot::FullPower => [("Frequency", x_unit), ("Output swing", y_unit)],
    };
    let response = json!({
        "plots": plots,
        "plot": plot.id(),
        "conditions": conditions_json(plot.fields(), &values),
        "axes": axes_json(axes),
        "series": series,
        "reference_available": available,
        "reference": overlay,
    });
    Ok((Preview::OpAmp(preview), response))
}

fn semiconductor_fields(plot: Plot, settings: Settings) -> Vec<Field> {
    let mut fields = plot.fields().to_vec();
    if settings.enabled(Effect::Temperature) {
        let parameter = Parameter::JunctionTemperature;
        fields.push(Field::new(
            "temperature_c",
            "Preview temperature",
            parameter.unit(),
            settings.value(parameter),
            parameter.range(),
        ));
    }
    fields
}

fn semiconductor(
    settings: Settings,
    plot: Option<&str>,
    overrides: &Map<String, Value>,
    reference: bool,
) -> Result<(Preview, Value), String> {
    let plots = Plot::for_family(settings.family());
    let plot = match plot {
        None => plots[0],
        Some(id) => plots
            .iter()
            .copied()
            .find(|plot| plot.id() == id)
            .ok_or_else(|| format!("Plot `{id}` does not apply to this component."))?,
    };
    let fields = semiconductor_fields(plot, settings);
    let values = conditions(&fields, overrides)?;
    let mut parameters = [0.0; 3];
    let count = plot.fields().len();
    parameters[..count].copy_from_slice(&values[..count]);
    let temperature = overrides
        .contains_key("temperature_c")
        .then(|| values[count]);
    let preview = Arc::new(semi::CachedCurve::new(
        plot,
        settings,
        parameters,
        temperature,
    ));
    let plots: Vec<_> = plots
        .iter()
        .map(|&plot| {
            json!({
                "id": plot.id(), "label": plot.label(),
                "conditions": fields_json(&semiconductor_fields(plot, settings)),
            })
        })
        .collect();
    let series: Vec<_> = preview
        .curve
        .series
        .iter()
        .map(|line| {
            json!({
                "label": line.label,
                "points": line.points.iter().copied().map(point_json).collect::<Vec<_>>(),
            })
        })
        .collect();
    let available = preview.reference();
    let overlay = available.filter(|_| reference).map(|reference| json!({
        "label": reference.label,
        "series": [{"label": "", "points": reference.points.iter().copied().map(point_json).collect::<Vec<_>>()}],
    }));
    let response = json!({
        "plots": plots,
        "plot": plot.id(),
        "conditions": conditions_json(&fields, &values),
        "axes": axes_json(plot.axes()),
        "status": preview.curve.status,
        "series": series,
        "reference_available": available.is_some(),
        "reference": overlay,
    });
    Ok((Preview::Semiconductor(preview), response))
}

fn axes_json(axes: [(&str, &str); 2]) -> [Value; 2] {
    axes.map(|(label, unit)| json!({"label": label, "unit": unit}))
}

fn point_json([x, y]: [f64; 2]) -> Value {
    json!({"x": x, "y": y})
}
