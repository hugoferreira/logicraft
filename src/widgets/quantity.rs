//! Unit-aware fields used by the workbench.
use crate::analog::{SI_PREFIXES, format_quantity};
use eframe::egui::{self, Response, Ui};
use logicraft_ui::Property;
use std::ops::RangeInclusive;

pub(crate) trait QuantityProperty {
    fn quantity(
        self,
        ui: &mut Ui,
        value: &mut f64,
        unit: &str,
        range: RangeInclusive<f64>,
        speed: f64,
    ) -> Response;
}

impl QuantityProperty for Property<'_> {
    fn quantity(
        self,
        ui: &mut Ui,
        value: &mut f64,
        unit: &str,
        range: RangeInclusive<f64>,
        speed: f64,
    ) -> Response {
        let hint = if unit.is_empty() {
            "Drag to adjust or click to type a value.".into()
        } else {
            format!("Drag to adjust or click to type a value. With no unit, uses {unit}.")
        };
        self.number(ui, &hint, |ui, editing| {
            ui.add(
                egui::DragValue::new(value)
                    .range(range)
                    .speed(speed)
                    .custom_formatter(move |value, _| property_value(value, unit, editing))
                    .custom_parser(move |text| parse_property_value(text, unit)),
            )
        })
    }
}

fn si_unit(unit: &str) -> Option<(f64, &str)> {
    Some(match unit {
        "mA" => (1e-3, "A"),
        "µF" => (1e-6, "F"),
        "pF" => (1e-12, "F"),
        "mH" => (1e-3, "H"),
        "ms" => (1e-3, "s"),
        "µs" => (1e-6, "s"),
        "nm" => (1e-9, "m"),
        "V/µs" => (1e6, "V/s"),
        "V/ns" => (1e9, "V/s"),
        "lux" => (1.0, "lx"),
        "A" | "V" | "Ω" | "F" | "H" | "Hz" | "W" | "s" | "Ah" | "A/V" | "A/V²" | "V/V" => {
            (1.0, unit)
        }
        _ => return None,
    })
}

fn property_value(value: f64, unit: &str, editing: bool) -> String {
    if editing {
        // Editing uses the field's original unit and round-trippable precision.
        let number = if value != 0.0 && !(0.0001..1e6).contains(&value.abs()) {
            format!("{value:e}")
        } else {
            value.to_string()
        };
        return if unit.is_empty() {
            number
        } else {
            format!("{number} {unit}")
        };
    }
    if let Some((scale, base)) = si_unit(unit) {
        return format_quantity(value * scale, base);
    }
    let value = if value == 0.0 { 0.0 } else { value };
    let formatted = if value != 0.0 && value.abs() < 0.005 {
        format!("{value:.2e}")
    } else {
        format!("{value:.2}")
    };
    if unit.is_empty() {
        formatted
    } else {
        format!("{formatted} {unit}")
    }
}

fn parse_property_value(text: &str, unit: &str) -> Option<f64> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if c == '−' { '-' } else { c })
        .collect();
    let parse = |number: &str| number.parse::<f64>().ok().filter(|value| value.is_finite());
    if let Some(value) = parse(text.strip_suffix(unit).unwrap_or(&text)) {
        return Some(value);
    }
    let (scale, base) = si_unit(unit)?;
    let number = text.strip_suffix(base)?;
    SI_PREFIXES.into_iter().find_map(|(factor, prefix)| {
        let value = parse(number.strip_suffix(prefix)?)? * (factor / scale);
        value.is_finite().then_some(value)
    })
}

#[cfg(test)]
mod tests {
    use super::{QuantityProperty as _, parse_property_value, property_value};
    use eframe::egui::{self, Context, Pos2, Rect, vec2};
    use logicraft_ui::{Property, inspector_card, theme::SURFACE};

    #[test]
    fn text_choice_switch_and_quantity_controls_share_edges_and_height() {
        let ctx = Context::default();
        let mut label = String::new();
        let mut side = 1_u8;
        let mut shown = false;
        let mut resistance = 1e6;
        let mut frames = Vec::new();
        for _ in 0..2 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(240.0, 200.0))),
                    ..Default::default()
                },
                |ui| {
                    inspector_card(ui, |ui| {
                        Property::inspector("Label").text(ui, &mut label, "Optional");
                        Property::inspector("Caption").choice(
                            ui,
                            &mut side,
                            [(0, "Automatic"), (1, "Above")],
                        );
                        Property::inspector("Value in caption").toggle(ui, &mut shown);
                        Property::inspector("Resistance").quantity(
                            ui,
                            &mut resistance,
                            "Ω",
                            0.0..=1e9,
                            1.0,
                        );
                    });
                },
            );
            output.textures_delta.clear();
            frames = output
                .shapes
                .iter()
                .filter_map(|entry| match &entry.shape {
                    egui::Shape::Rect(shape) if shape.fill == SURFACE => Some(shape.rect),
                    _ => None,
                })
                .collect();
            for value in ["Optional", "Above", "Off", "1.00 MΩ"] {
                assert!(
                    output.shapes.iter().any(|entry| matches!(
                        &entry.shape,
                        egui::Shape::Text(text) if text.galley.text() == value
                    )),
                    "missing {value}"
                );
            }
        }
        assert_eq!(frames.len(), 4, "{frames:?}");
        let first = frames[0];
        for (index, frame) in frames.iter().enumerate() {
            assert!((frame.left() - first.left()).abs() < 0.01, "{frames:?}");
            assert!((frame.right() - first.right()).abs() < 0.01, "{frames:?}");
            assert!((frame.height() - 26.0).abs() < 0.01, "{frames:?}");
            if index > 0 {
                let gap = frame.top() - frames[index - 1].bottom();
                assert!((gap - 5.0).abs() < 0.01, "{frames:?}");
            }
        }
    }

    #[test]
    fn quantity_fields_keep_si_display_and_exact_edit_values() {
        assert_eq!(property_value(0.0, "mA", false), "0.00 A");
        assert_eq!(property_value(0.35, "mA", false), "350.00 µA");
        assert_eq!(property_value(200_000.0, "V/V", false), "200.00 kV/V");
        assert_eq!(parse_property_value("200.00 kV/V", "V/V"), Some(200_000.0));
        assert_eq!(parse_property_value("500.00 kV/s", "V/µs"), Some(0.5));
        assert_eq!(parse_property_value("0.50 V/µs", "V/µs"), Some(0.5));
        assert_eq!(parse_property_value("500.00 kW", "V/µs"), None);
        let saturation = 1.7143528192808883e-7;
        assert_eq!(property_value(saturation, "A", false), "171.44 nA");
        assert_eq!(
            parse_property_value(&property_value(saturation, "A", true), "A"),
            Some(saturation)
        );
    }
}
