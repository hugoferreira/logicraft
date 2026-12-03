use super::{Env, Session};
use crate::analog::{Part, op_amp as op, semiconductor as sc};
use crate::circuit::{Circuit, Kind, Node, Point};
use crate::workbench::Selected;
use eframe::egui::{self, Context, Event, Pos2, Rect, vec2};
use serde_json::{Value, json};

pub(super) fn fixture() -> Session {
    let mut session = Session::new();
    let mut circuit = Circuit::analog_circuit();
    let mut amp = Node::new(Kind::Analog(Part::ConfigurableOpAmp), Point(0, 0), "AMP");
    amp.analog
        .set_op_amp(op::OpAmpSettings::from_preset(op::Preset::Lm101a));
    circuit.nodes.push(amp);
    for (part, preset) in [
        (Part::ConfigurableDiode, sc::Preset::N4148),
        (Part::ConfigurableBjt, sc::Preset::N3904),
        (Part::ConfigurableMosfet, sc::Preset::Irlz44n),
    ] {
        let mut node = Node::new(Kind::Analog(part), Point(160, 0), part.name());
        let settings =
            sc::Settings::from_preset(part.semiconductor_family().unwrap(), preset).unwrap();
        node.set_semiconductor_settings(settings).unwrap();
        circuit.nodes.push(node);
    }
    circuit
        .nodes
        .push(Node::new(Kind::Analog(Part::Resistor), Point(0, 80), "R"));
    session
        .editor
        .load(circuit, "Characteristic fixtures".into(), None);
    session
}

fn assert_number(actual: &Value, expected: f64) {
    let actual = actual.as_f64().expect("numeric sample");
    assert!(
        (actual - expected).abs() <= 2.0 * f64::EPSILON * expected.abs().max(1e-300),
        "expected {expected}, got {actual}"
    );
}

#[test]
fn op_amp_curves_match_the_inspector_sampling_and_units() {
    let mut session = fixture();
    let settings = session.editor.circuit().nodes[0].analog.op_amp();
    let reply = session.call("model_curve", json!({"component":0,"reference":true}));
    assert_eq!(reply["plot"], "output_swing");
    assert_eq!(reply["plots"].as_array().unwrap().len(), 2);
    assert_eq!(reply["axes"][0]["unit"], "A");
    assert_eq!(reply["axes"][1]["unit"], "V");
    let extent = settings
        .value(op::Parameter::SourceLimit)
        .max(settings.value(op::Parameter::SinkLimit))
        * 1.25;
    let expected = op::output_swing(
        &settings,
        op::SwingConditions {
            positive_rail_v: 15.0,
            negative_rail_v: -15.0,
            temperature_c: 25.0,
        },
        extent,
        81,
    );
    for (series, oracle) in reply["series"]
        .as_array()
        .unwrap()
        .iter()
        .zip([expected.source, expected.sink])
    {
        let points = series["points"].as_array().unwrap();
        assert_eq!(points.len(), oracle.len());
        for (point, expected) in points.iter().zip(oracle) {
            assert_number(&point["x"], expected.output_current_a);
            assert_eq!(point["status"], expected.status.label());
            if let Some(y) = expected.output_voltage_v {
                assert_number(&point["y"], y);
            } else {
                assert!(point["y"].is_null());
            }
        }
    }
    let first = op::LM101A_SWING_REFERENCE[0];
    assert_number(
        &reply["reference"]["series"][0]["points"][0]["x"],
        first.0 * 1e-3,
    );
    assert_number(
        &reply["reference"]["series"][1]["points"][0]["x"],
        -first.0 * 1e-3,
    );

    let response = session.call("model_curve", json!({
        "component":0, "plot":"full_power",
        "conditions":{"positive_rail_v":12,"negative_rail_v":-10,"load_ohms":1000,"closed_loop_gain":5,"output_bias_v":1},
    }));
    let frequencies =
        std::array::from_fn::<_, 101, _>(|index| 10_f64.powf(2.0 + index as f64 / 20.0));
    let oracle = op::maximum_undistorted_swing(
        &settings,
        op::FrequencyConditions {
            positive_rail_v: 12.0,
            negative_rail_v: -10.0,
            temperature_c: 25.0,
            load_ohms: 1000.0,
            closed_loop_gain: 5.0,
            output_bias_v: 1.0,
        },
        &frequencies,
    );
    assert_eq!(response["axes"][0]["unit"], "Hz");
    assert_eq!(response["axes"][1]["unit"], "Vpp");
    let points = response["series"][0]["points"].as_array().unwrap();
    assert_eq!(points.len(), oracle.len());
    for (point, expected) in points.iter().zip(oracle) {
        assert_number(&point["x"], expected.frequency_hz);
        assert_number(&point["y"], expected.output_peak_to_peak_v.unwrap());
    }
    assert!(!session.editor.dirty());
}

#[test]
fn semiconductor_curves_report_each_family_and_use_the_requested_fixture() {
    use sc::preview::Plot;
    let mut session = fixture();
    for (index, plot, conditions, parameters, temperature) in [
        (
            1,
            Plot::Reverse,
            json!({"voltage_span_v":35,"temperature_c":60}),
            [35.0, 0.0, 0.0],
            Some(60.0),
        ),
        (
            2,
            Plot::Collector,
            json!({"collector_voltage_span_v":8,"base_drive_a":0.0003}),
            [8.0, 0.0003, 0.0],
            None,
        ),
        (
            3,
            Plot::Transfer,
            json!({"drain_source_bias_v":20,"gate_voltage_span_v":9}),
            [20.0, 9.0, 0.0],
            None,
        ),
    ] {
        let mut settings = session.editor.circuit().nodes[index]
            .semiconductor_settings()
            .unwrap();
        let plots = Plot::for_family(settings.family());
        let actual = session.call(
            "model_curve",
            json!({
                "component":index,"plot":plot.id(),"conditions":conditions,"reference":true,
            }),
        );
        assert_eq!(actual["plots"].as_array().unwrap().len(), plots.len());
        let [x, y] = plot.axes();
        assert_eq!(actual["axes"][0]["unit"], x.1);
        assert_eq!(actual["axes"][1]["unit"], y.1);
        if let Some(temperature) = temperature {
            settings
                .set_value(sc::Parameter::JunctionTemperature, temperature)
                .unwrap();
            assert_number(&actual["conditions"]["temperature_c"], temperature);
        }
        let expected = plot.evaluate(settings, parameters);
        assert_eq!(actual["status"], json!(expected.status));
        assert_eq!(
            actual["reference_available"],
            plot.reference(settings, parameters).is_some()
        );
        let actual_series = actual["series"].as_array().unwrap();
        assert_eq!(actual_series.len(), expected.series.len());
        for (actual, expected) in actual_series.iter().zip(expected.series) {
            assert_eq!(actual["label"], expected.label);
            let points = actual["points"].as_array().unwrap();
            assert_eq!(points.len(), expected.points.len());
            for (point, [x, y]) in points.iter().zip(expected.points) {
                assert_number(&point["x"], x);
                assert_number(&point["y"], y);
            }
        }
    }
    let diode = session.call("model_curve", json!({"component":1,"reference":true}));
    assert_eq!(diode["reference_available"], true);
    assert!(
        !diode["reference"]["series"][0]["points"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(!session.editor.dirty());
}

fn in_window(session: &mut Session, args: Value) -> Value {
    let env = Env {
        ctx: &session.ctx,
        gpu: None,
        headless: false,
    };
    let reply = session.editor.mcp_call(&env, "model_curve", &args);
    assert_ne!(reply["isError"], true, "{reply}");
    serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap()
}

fn render(session: &mut Session, ctx: &Context, time: f64, events: Vec<Event>) -> egui::FullOutput {
    let mut frame = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(360.0, 1450.0))),
            time: Some(time),
            events,
            ..Default::default()
        },
        |ui| session.editor.analog_inspector(ui),
    );
    frame.textures_delta.clear();
    frame
}

fn locate(frame: &egui::FullOutput, expected: &str) -> Option<Pos2> {
    frame.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(shape) if shape.galley.text() == expected => {
            Some(shape.visual_bounding_rect().center())
        }
        _ => None,
    })
}

#[test]
fn requested_previews_reveal_and_persist_in_the_inspector_without_editing() {
    let mut session = fixture();
    let ctx = session.ctx.clone();
    let original = session.editor.mcp_document();
    session.editor.select(Some(Selected::Node(0)));
    let frame = render(&mut session, &ctx, 0.0, vec![]);
    let title = locate(&frame, "Characteristic curves").unwrap();
    let button = |pressed| Event::PointerButton {
        pos: title,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    render(
        &mut session,
        &ctx,
        0.1,
        vec![Event::PointerMoved(title), button(true)],
    );
    render(&mut session, &ctx, 0.2, vec![button(false)]);
    let closed = render(&mut session, &ctx, 1.0, vec![]);
    assert!(locate(&closed, "Output swing vs. current").is_none());

    let shown = in_window(
        &mut session,
        json!({
            "component":0,"plot":"full_power","conditions":{"positive_rail_v":12,"load_ohms":1000},"show":true,
        }),
    );
    assert_eq!(shown["shown"], true);
    render(&mut session, &Context::default(), 0.0, vec![]);
    assert!(
        session.editor.model_curve_request.is_some(),
        "a separate render consumed the request"
    );
    let frame = render(&mut session, &ctx, 1.1, vec![]);
    let frame = if locate(&frame, "12.00 V").is_some() {
        frame
    } else {
        render(&mut session, &ctx, 2.0, vec![])
    };
    assert!(locate(&frame, "Full-power response").is_some());
    assert!(locate(&frame, "Resistive load").is_some());
    assert!(locate(&frame, "12.00 V").is_some());
    assert!(session.editor.model_curve_request.is_none());

    let shown = in_window(
        &mut session,
        json!({
            "component":1,"plot":"reverse","conditions":{"voltage_span_v":35},"reference":true,"show":true,
        }),
    );
    assert_eq!(shown["reference_available"], true, "{shown}");
    render(&mut session, &ctx, 2.1, vec![]);
    let frame = render(&mut session, &ctx, 3.0, vec![]);
    assert!(locate(&frame, "Reverse current–voltage").is_some());
    assert!(locate(&frame, "35.00 V").is_some());
    assert!(
        locate(&frame, "Vishay Fig. 3 · typical · 25 °C").is_some(),
        "Inspector labels: {:?}",
        frame
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect::<Vec<_>>(),
    );
    assert!(matches!(session.editor.selected, Some(Selected::Node(1))));
    assert_eq!(session.editor.mcp_document(), original);
    assert_eq!(session.editor.session.document().undo_len(), 0);
    assert!(!session.editor.dirty());
}

#[test]
fn invalid_preview_arguments_leave_the_document_and_view_unchanged() {
    let mut session = fixture();
    let before = session.editor.mcp_document();
    for (args, phrase) in [
        (json!({"component":0,"show":true}), "window-attached"),
        (json!({"component":4}), "no configurable model"),
        (json!({"component":1,"plot":"transfer"}), "does not apply"),
        (
            json!({"component":0,"plot":"full_power","conditions":{"load_ohms":0}}),
            "load_ohms",
        ),
        (
            json!({"component":0,"conditions":{"closed_loop_gain":2}}),
            "does not apply",
        ),
    ] {
        let error = session.error("model_curve", args);
        assert!(error.contains(phrase), "{error}");
        assert!(session.editor.selected.is_none());
        assert!(session.editor.model_curve_request.is_none());
        assert_eq!(session.editor.mcp_document(), before);
    }
}
