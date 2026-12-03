use super::*;
use crate::examples::Example;
use crate::render::paint::View;
use crate::workbench::Action;
use eframe::egui::{Key, PointerButton, Vec2};

#[test]
fn analog_afterglow_preserves_the_scale_of_earlier_peaks() {
    let sample = |values: [f64; 3], start: f64| {
        let mut sample = Sample::default();
        sample
            .trace
            .extend(
                values
                    .into_iter()
                    .enumerate()
                    .map(|(i, value)| crate::analog::TraceRow {
                        time: start + i as f64,
                        values: [Some(value), None, None, None],
                    }),
            );
        sample
    };
    let live = sample([0.0, 0.0, 0.0], 10.0);
    let previous = sample([0.0, 5.0, 0.0], 0.0);
    let plot = Rect::from_min_max(pos2(100.0, 40.0), pos2(300.0, 150.0));
    let ctx = Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let current = AnalogSweep {
            sample: &live,
            range: 0..3,
            anchor: 12.0,
        };
        let history = AnalogSweep {
            sample: &previous,
            range: 0..3,
            anchor: 2.0,
        };
        draw_scope_band(
            ui.painter(),
            plot,
            &current,
            &[0],
            "V",
            |time| egui::lerp(plot.x_range(), ((time - 10.0) / 2.0) as f32),
            std::iter::once((history, 0.4)),
        );
    });
    output.textures_delta.clear();
    assert!(output.shapes.iter().any(|entry| matches!(
        &entry.shape,
        egui::Shape::Path(path) if path.stroke.width == 2.4
            && path.points.iter().all(|&point| plot.contains(point))
            && (path.points[1].x - plot.center().x).abs() < 0.01
            && path.points[1].y < plot.center().y
    )));
}

#[test]
fn both_scopes_restore_docked_height_and_analog_cursors_freeze_samples() {
    let ctx = Context::default();
    let mut editor = Workbench::new(&ctx, None, None);
    let (circuit, input, output) = rc_example();
    editor.load(circuit, "RC filter".into(), None);
    editor.set_analysis_mode(Some(Analysis::Timing));
    let render = |editor: &mut Workbench, events: Vec<egui::Event>| {
        let mut frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 650.))),
                events,
                ..Default::default()
            },
            |ui| editor.scope_panel(ui),
        );
        frame.textures_delta.clear();
        frame
    };
    let locate = |frame: &egui::FullOutput, caption: &str| {
        frame
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == caption => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing {caption}"))
    };
    render(&mut editor, Vec::new());
    let empty = render(&mut editor, Vec::new());
    let docked = locate(&empty, "Analog scope").y;
    editor.trace_analog(TraceTarget::Voltage(input), "Input".into());
    editor.trace_analog(TraceTarget::Voltage(output), "Output".into());
    editor.advance_clocks(0.1);
    let frame = render(&mut editor, Vec::new());
    assert!((locate(&frame, "Analog scope").y - docked).abs() < 1.0);
    let plot = frame
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(r)
                if r.fill == BG && r.rect.top() > docked && r.rect.height() > 170. =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .expect("scope has room for the waveform");
    let click = |editor: &mut Workbench, pos, modifiers| {
        for pressed in [true, false] {
            render(
                editor,
                vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers,
                    },
                ],
            );
        }
    };
    let no_modifiers = egui::Modifiers::NONE;
    click(
        &mut editor,
        pos2(plot.left() + plot.width() * 0.2, plot.center().y),
        no_modifiers,
    );
    let capture = Arc::clone(
        editor
            .analog_timing_view
            .frame(editor.sample.analog.as_ref().unwrap()),
    );
    editor.advance_clocks(0.2);
    let live = editor.sample.analog.as_ref().unwrap();
    assert!(live.trace.back().unwrap().time > capture.trace.back().unwrap().time);
    assert!(Arc::ptr_eq(&capture, editor.analog_timing_view.frame(live)));
    click(
        &mut editor,
        pos2(plot.left() + plot.width() * 0.75, plot.center().y),
        egui::Modifiers::SHIFT,
    );
    let [Some(a), Some(b)] = editor.analog_timing_view.markers() else {
        panic!("both analog cursors should be set");
    };
    assert!(a < b);
    let measured = render(&mut editor, Vec::new());
    let delta = format_quantity(capture.trace[b].time - capture.trace[a].time, "s");
    locate(&measured, &format!("Δ {delta}"));
    click(&mut editor, locate(&measured, "Clear"), no_modifiers);
    assert_eq!(editor.analog_timing_view.markers(), [None; 2]);

    for title in ["Analog scope", "Digital scope"] {
        if title == "Digital scope" {
            editor.perform(Action::Example(Example::AutomaticCounter), &ctx);
            editor.set_analysis_mode(Some(Analysis::Timing));
            editor.advance_clocks(1.0);
        }
        let frame = render(&mut editor, Vec::new());
        let docked = locate(&frame, title).y;
        let options = |frame: &egui::FullOutput, toolbar_y: f32| {
            let dots: Vec<_> = frame
                .shapes
                .iter()
                .filter_map(|entry| match &entry.shape {
                    egui::Shape::Circle(circle)
                        if (circle.center.y - toolbar_y).abs() < 4.0
                            && (circle.radius - 1.36).abs() < 0.01 =>
                    {
                        Some(circle.center)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(dots.len(), 3, "scope options button has three dots");
            dots[1]
        };
        click(&mut editor, options(&frame, docked), no_modifiers);
        let menu = render(&mut editor, Vec::new());
        click(&mut editor, locate(&menu, "Expand dock"), no_modifiers);
        let expanded = render(&mut editor, Vec::new());
        let expanded_y = locate(&expanded, title).y;
        assert!(expanded_y < docked - 100.);
        click(&mut editor, options(&expanded, expanded_y), no_modifiers);
        let menu = render(&mut editor, Vec::new());
        click(
            &mut editor,
            locate(&menu, "Restore dock height"),
            no_modifiers,
        );
        let restored = render(&mut editor, Vec::new());
        assert!((locate(&restored, title).y - docked).abs() < 1.0);
    }
}

#[test]
fn configurable_op_amp_inspector_fits_and_undoes_effect_edits() {
    use crate::analog::op_amp::{Effect, OpAmpSettings, Parameter, Preset};

    for width in [213.0, 244.0] {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = Circuit::analog_circuit();
        let mut node = Node::new(Kind::Analog(AnalogPart::ConfigurableOpAmp), Point(0, 0), "");
        let generic = OpAmpSettings::from_preset(Preset::Generic);
        node.analog.set_op_amp(generic);
        circuit.nodes.push(node);
        editor.load(circuit, "Configurable op-amp test".into(), None);
        editor.select(Some(Selected::Node(0)));
        let render = |editor: &mut Workbench, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 1200.0))),
                    events,
                    ..Default::default()
                },
                |ui| editor.analog_inspector(ui),
            );
            output.textures_delta.clear();
            output
        };
        render(&mut editor, Vec::new());
        let frame = render(&mut editor, Vec::new());
        let locate = |frame: &egui::FullOutput, label: &str| {
            frame
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        let bounds = text.visual_bounding_rect();
                        assert!(
                            bounds.left() >= 0.0 && bounds.right() <= width,
                            "{label} at {width}: {bounds:?}"
                        );
                        Some(bounds.center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| {
                    let labels: Vec<_> = frame
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) => Some(text.galley.text()),
                            _ => None,
                        })
                        .collect();
                    panic!("Missing {label} at {width}. Visible labels {labels:?}");
                })
        };
        for label in [
            "Model preset",
            "Generic",
            "Finite open-loop gain",
            "Output current limiting",
            "Input common-mode range",
            "Small-signal bandwidth",
            "Slew-rate limiting",
            "Output swing (V)",
            "Output current (mA)",
        ] {
            locate(&frame, label);
        }
        let click = |editor: &mut Workbench, pos: Pos2| {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            render(editor, vec![egui::Event::PointerMoved(pos), button(true)]);
            render(editor, vec![button(false)]);
        };
        assert!((locate(&frame, "Model preset").y - locate(&frame, "Generic").y).abs() < 2.0);
        let swing_tick = |frame: &egui::FullOutput| {
            let swing_y = locate(frame, "Output swing").y;
            frame
                .shapes
                .iter()
                .find_map(|entry| match &entry.shape {
                    egui::Shape::Rect(shape)
                        if (shape.rect.width() - shape.rect.height()).abs() < 0.25
                            && (9.0..=20.0).contains(&shape.rect.width())
                            && (shape.rect.center().y - swing_y).abs() < 3.0
                            && shape.rect.center().x > width - 38.0 =>
                    {
                        Some(shape.rect.center())
                    }
                    _ => None,
                })
                .expect("output swing checkbox at the right edge")
        };
        click(&mut editor, swing_tick(&frame));
        assert!(
            !editor.circuit().nodes[0]
                .analog
                .op_amp()
                .enabled(Effect::OutputSwing)
        );
        let frame = render(&mut editor, Vec::new());
        click(&mut editor, swing_tick(&frame));
        assert!(
            editor.circuit().nodes[0]
                .analog
                .op_amp()
                .enabled(Effect::OutputSwing)
        );
        let frame = render(&mut editor, Vec::new());
        let initial_headroom = format_quantity(generic.value(Parameter::HighHeadroom), "V");
        click(&mut editor, locate(&frame, &initial_headroom));
        render(&mut editor, vec![egui::Event::Text("2.25".into())]);
        let edited = editor.circuit().nodes[0].analog.op_amp();
        assert_eq!(edited.value(Parameter::HighHeadroom), 2.25);
        assert_eq!(edited.source_preset(), Some(Preset::Generic));
        assert_eq!(edited.preset(), None);
        let frame = render(&mut editor, Vec::new());
        click(&mut editor, locate(&frame, "TI LM101A reference"));
        let frame = render(&mut editor, Vec::new());
        locate(&frame, "TI Fig. 11 · typical · ±15 V, 25 °C");
        click(&mut editor, locate(&frame, "Plot conditions"));
        let frame = render(&mut editor, Vec::new());
        let source_curve_height = |frame: &egui::FullOutput| {
            let curve_y = frame
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::LineSegment { points, stroke }
                        if stroke.color == BLUE && stroke.width == 1.8 =>
                    {
                        Some(points[0].y)
                    }
                    _ => None,
                })
                .expect("source curve");
            curve_y - locate(frame, "Output swing (V)").y
        };
        let previous_height = source_curve_height(&frame);
        click(&mut editor, locate(&frame, "15.00 V"));
        render(&mut editor, vec![egui::Event::Text("12".into())]);
        render(
            &mut editor,
            vec![egui::Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert_eq!(editor.circuit().nodes[0].analog.op_amp(), edited);
        let frame = render(&mut editor, Vec::new());
        locate(&frame, "12.00 V");
        locate(&frame, "Reference uses ±15 V and 25 °C");
        assert!(source_curve_height(&frame) > previous_height + 5.0);
        click(&mut editor, locate(&frame, "Plot conditions"));
        let frame = render(&mut editor, Vec::new());
        click(&mut editor, locate(&frame, "Disable all"));
        assert!(
            Effect::ALL
                .iter()
                .all(|&effect| !editor.circuit().nodes[0].analog.op_amp().enabled(effect))
        );
        let frame = render(&mut editor, Vec::new());
        locate(&frame, "Unlimited in this model");
        editor.undo(false);
        assert_eq!(editor.circuit().nodes[0].analog.op_amp(), edited);
        editor.undo(true);
        assert!(
            Effect::ALL
                .iter()
                .all(|&effect| !editor.circuit().nodes[0].analog.op_amp().enabled(effect))
        );
        editor.select(Some(Selected::Node(0)));
        let frame = render(&mut editor, Vec::new());
        click(&mut editor, locate(&frame, "Input common-mode range"));
        assert!(
            editor.circuit().nodes[0]
                .analog
                .op_amp()
                .enabled(Effect::CommonMode)
        );
        assert!(
            !editor.circuit().nodes[0]
                .analog
                .op_amp()
                .enabled(Effect::OutputSwing)
        );
        let frame = render(&mut editor, Vec::new());
        click(&mut editor, locate(&frame, "Slew-rate limiting"));
        let frame = render(&mut editor, Vec::new());
        click(&mut editor, locate(&frame, "Output swing vs. current"));
        let frame = render(&mut editor, Vec::new());
        click(&mut editor, locate(&frame, "Full-power response"));
        let frame = render(&mut editor, Vec::new());
        locate(&frame, "Frequency (Hz)");
        locate(&frame, "Output swing (Vpp)");
        let chart = |frame: &egui::FullOutput| {
            frame
                .shapes
                .iter()
                .find_map(|entry| match &entry.shape {
                    egui::Shape::Rect(shape)
                        if shape.fill == BG && shape.rect.height() == 156.0 =>
                    {
                        Some(shape.rect)
                    }
                    _ => None,
                })
                .expect("characteristic plot background")
        };
        let collapsed = chart(&frame);
        click(&mut editor, locate(&frame, "Plot conditions"));
        let frame = render(&mut editor, Vec::new());
        let expanded = chart(&frame);
        assert_eq!(collapsed.x_range(), expanded.x_range());
        for label in [
            "Positive rail",
            "Negative rail",
            "Resistive load",
            "Closed-loop gain",
            "Output DC bias",
        ] {
            let left = frame
                .shapes
                .iter()
                .find_map(|entry| match &entry.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos.x),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing property {label}"));
            assert!(
                (left - expanded.left()).abs() <= 1.0,
                "{label} is indented at {width}"
            );
        }
    }
}

#[test]
fn configurable_semiconductor_inspectors_fit_and_keep_preview_edits_separate() {
    use crate::analog::semiconductor::{Preset, Settings};

    for width in [213.0, 244.0] {
        for (part, preset, initial, next, axis) in [
            (
                AnalogPart::ConfigurableDiode,
                Preset::N4148,
                "Forward current–voltage",
                "Reverse recovery",
                "Time from commutation",
            ),
            (
                AnalogPart::ConfigurableBjt,
                Preset::N3904,
                "Current gain",
                "Turn-off after saturation",
                "Time from turn-off",
            ),
            (
                AnalogPart::ConfigurableMosfet,
                Preset::Irlz44n,
                "Transfer characteristics",
                "Gate charge",
                "Gate charge",
            ),
        ] {
            let ctx = Context::default();
            let mut editor = Workbench::new(&ctx, None, None);
            let mut circuit = Circuit::analog_circuit();
            let mut node = Node::new(Kind::Analog(part), Point(0, 0), "");
            let family = part.semiconductor_family().unwrap();
            let original = Settings::from_preset(family, preset).unwrap();
            node.set_semiconductor_settings(original).unwrap();
            circuit.nodes.push(node);
            editor.load(circuit, "Semiconductor Inspector test".into(), None);
            editor.select(Some(Selected::Node(0)));
            let render = |editor: &mut Workbench, events| {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 1000.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| editor.analog_inspector(ui),
                );
                output.textures_delta.clear();
                output
            };
            let locate = |frame: &egui::FullOutput, label: &str| {
                frame
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => {
                            let bounds = text.visual_bounding_rect();
                            assert!(
                                bounds.left() >= 0.0 && bounds.right() <= width,
                                "{part:?} {label}: {bounds:?} at {width}"
                            );
                            Some(bounds.center())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("Missing {part:?} {label} at {width}"))
            };
            let click = |editor: &mut Workbench, point| {
                let event = |pressed| egui::Event::PointerButton {
                    pos: point,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                render(editor, vec![egui::Event::PointerMoved(point), event(true)]);
                render(editor, vec![event(false)]);
            };
            render(&mut editor, vec![]);
            let frame = render(&mut editor, vec![]);
            let preset_value = locate(&frame, preset.label());
            assert!((preset_value.y - locate(&frame, "Model preset").y).abs() < 2.0);
            assert!(locate(&frame, "MODEL PROPERTIES").y < preset_value.y);
            let effects = locate(&frame, "MODEL EFFECTS");
            assert!(preset_value.y < effects.y);
            assert!((locate(&frame, "Disable all").y - effects.y).abs() < 3.0);
            assert!(effects.y < locate(&frame, "Characteristic curves").y);
            locate(&frame, "Datasheet reference");
            click(&mut editor, locate(&frame, initial));
            let frame = render(&mut editor, vec![]);
            click(&mut editor, locate(&frame, next));
            let frame = render(&mut editor, vec![]);
            locate(&frame, axis);
            let chart = |frame: &egui::FullOutput| {
                frame
                    .shapes
                    .iter()
                    .find_map(|entry| match &entry.shape {
                        egui::Shape::Rect(shape)
                            if shape.fill == BG && shape.rect.height() == 156.0 =>
                        {
                            Some(shape.rect)
                        }
                        _ => None,
                    })
                    .expect("characteristic plot background")
            };
            let collapsed = chart(&frame);
            click(&mut editor, locate(&frame, "Plot conditions"));
            let frame = render(&mut editor, vec![]);
            assert_eq!(collapsed.x_range(), chart(&frame).x_range());
            assert_eq!(
                editor.circuit().nodes[0].semiconductor_settings(),
                Some(original)
            );
            click(&mut editor, locate(&frame, "Disable all"));
            let disabled = editor.circuit().nodes[0].semiconductor_settings().unwrap();
            assert!(
                family
                    .effects()
                    .iter()
                    .all(|&effect| !disabled.enabled(effect))
            );
            assert_eq!(disabled.encoding().values, original.encoding().values);
            editor.undo(false);
            assert_eq!(
                editor.circuit().nodes[0].semiconductor_settings(),
                Some(original)
            );
        }
    }
}

#[test]
fn source_properties_share_rows_and_accept_typed_values() {
    let ctx = Context::default();
    let mut editor = Workbench::new(&ctx, None, None);
    let mut circuit = Circuit::analog_circuit();
    circuit.nodes.push(Node::new(
        Kind::Analog(AnalogPart::AcVoltage),
        Point(0, 0),
        "",
    ));
    editor.load(circuit, "AC source test".into(), None);
    editor.select(Some(Selected::Node(0)));
    let mut render = |events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(212.0, 620.0))),
                events,
                ..Default::default()
            },
            |ui| editor.analog_inspector(ui),
        );
        output.textures_delta.clear();
        output
    };
    render(Vec::new());
    let frame = render(Vec::new());
    let locate = |label: &str| {
        frame
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().trim() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing property {label}"))
    };
    let amplitude = locate("Amplitude");
    let frequency = locate("Frequency");
    let amplitude_value = locate("5.00 V");
    let frequency_value = locate("40.00 Hz");
    assert!((amplitude.y - amplitude_value.y).abs() < 3.0);
    assert!((frequency.y - frequency_value.y).abs() < 3.0);
    assert!((frequency.y - amplitude.y - 31.0).abs() < 1.0);
    let click = |pressed| egui::Event::PointerButton {
        pos: amplitude_value,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    render(vec![
        egui::Event::PointerMoved(amplitude_value),
        click(true),
    ]);
    render(vec![click(false)]);
    render(vec![egui::Event::Text("7.25".into())]);
    assert_eq!(editor.circuit().nodes[0].analog.value(), 7.25);
}

#[test]
fn analog_readings_share_columns_and_scope_buttons_toggle_the_signal() {
    let ctx = Context::default();
    let mut editor = Workbench::new(&ctx, None, None);
    let mut circuit = Circuit::analog_circuit();
    circuit.nodes.push(Node::new(
        Kind::Analog(AnalogPart::Optocoupler),
        Point(0, 0),
        "",
    ));
    let pin = circuit.nodes[0].positioned_pins().next().unwrap().1;
    editor.load(circuit, "Optocoupler test".into(), None);
    editor.select(Some(Selected::Node(0)));
    let frame = |editor: &mut Workbench, events| {
        editor.inspector_pin = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(212., 620.))),
                events,
                ..Default::default()
            },
            |ui| editor.analog_inspector(ui),
        );
        output.textures_delta.clear();
        output
    };
    frame(&mut editor, Vec::new());
    let output = frame(&mut editor, Vec::new());
    let locate = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(Rect::from_min_size(text.pos, text.galley.size()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing measurement {label}"))
    };
    let anode = locate("Anode");
    let cathode = locate("Cathode");
    let volts = locate("0.00");
    let volt_unit = locate("V");
    let amp_unit = locate("A");
    let current = locate("Current");
    assert!((anode.left() - cathode.left()).abs() < 0.5);
    assert!((volt_unit.left() - amp_unit.left()).abs() < 0.5);
    assert!(volts.right() < volt_unit.left());
    assert!((current.center().y - amp_unit.center().y).abs() < 1.0);
    assert!((anode.center().y - volts.center().y).abs() < 1.0);
    assert!(cathode.center().y - anode.center().y < 30.0);
    assert_eq!(format_quantity(-0.0, "V"), "0.00 V");
    frame(&mut editor, vec![egui::Event::PointerMoved(anode.center())]);
    assert_eq!(editor.inspector_pin, Some(pin));

    let plot = volt_unit.right_center() + vec2(19., 0.);
    let click = |pressed| egui::Event::PointerButton {
        pos: plot,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let target = TraceTarget::Voltage(pin);
    for plotted in [true, false] {
        frame(
            &mut editor,
            vec![egui::Event::PointerMoved(plot), click(true)],
        );
        frame(&mut editor, vec![click(false)]);
        assert_eq!(
            editor
                .sample
                .analog
                .as_ref()
                .unwrap()
                .trace_channels
                .iter()
                .flatten()
                .any(|channel| channel.target == target),
            plotted,
        );
    }
}

#[test]
fn signal_lists_share_columns_between_analog_and_digital_panels() {
    const SIZE: Vec2 = vec2(244., 620.);
    let texts = |output: &egui::FullOutput, matches: &dyn Fn(&str) -> bool| -> Vec<Rect> {
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if matches(text.galley.text()) => {
                    Some(Rect::from_min_size(text.pos, text.galley.size()))
                }
                _ => None,
            })
            .collect()
    };
    let render = |ctx: &Context, editor: &mut Workbench, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
                events,
                ..Default::default()
            },
            |ui| editor.inspector(ui),
        );
        output.textures_delta.clear();
        output
    };
    // Name left edge, number right edge and unit left edge of one list.
    let columns = |output: &egui::FullOutput, name: &str| {
        let name = texts(output, &|text| text.ends_with(name))[0];
        let number = texts(output, &|text| text == "0.00")[0];
        let unit = texts(output, &|text| text == "V")[0];
        assert!((name.center().y - number.center().y).abs() < 1.0);
        (name, number.right(), unit.left())
    };

    let ctx = Context::default();
    let mut analog = Workbench::new(&ctx, None, None);
    let mut circuit = Circuit::analog_circuit();
    circuit.nodes.push(Node::new(
        Kind::Analog(AnalogPart::Optocoupler),
        Point(0, 0),
        "",
    ));
    let pin = circuit.nodes[0].positioned_pins().next().unwrap().1;
    analog.load(circuit, "Optocoupler test".into(), None);
    analog.select(Some(Selected::Node(0)));
    let mut lists = Vec::new();
    for signals in [false, true] {
        analog.signals_tab = signals;
        render(&ctx, &mut analog, Vec::new());
        let output = render(&ctx, &mut analog, Vec::new());
        lists.push(columns(&output, "Anode"));
    }
    let (name, number_right, unit_left) = lists[0];
    assert!((name.left() - lists[1].0.left()).abs() < 0.5);
    assert!((number_right - lists[1].1).abs() < 0.5);
    assert!((unit_left - lists[1].2).abs() < 0.5);

    // A digital row has its name at the analog name edge and its badge
    // ends where the analog unit column ends.
    let ctx = Context::default();
    let mut digital = Workbench::new(&ctx, None, None);
    digital.signals_tab = true;
    render(&ctx, &mut digital, Vec::new());
    let output = render(&ctx, &mut digital, Vec::new());
    let first = digital.circuit().nodes[digital.scene.signals[0]].display_label();
    let digital_name = texts(&output, &|text| text == first)[0];
    assert!((digital_name.left() - name.left()).abs() < 0.5);
    let dot = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Circle(circle) if circle.radius == 3.0 => Some(circle.center),
            _ => None,
        })
        .expect("level dot");
    assert!(dot.x < digital_name.left());
    let row = Rect::from_min_max(
        pos2(dot.x - 6.0, dot.y - SIGNAL_ROW_HEIGHT / 2.0),
        pos2(SIZE.x, dot.y + SIGNAL_ROW_HEIGHT / 2.0),
    );
    let badge = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if (rect.rect.center().y - dot.y).abs() < 0.5 => {
                Some(rect.rect)
            }
            _ => None,
        })
        .next_back()
        .expect("value badge");
    let layout = crate::widgets::SignalColumns::of(row.with_max_x(badge.right() + 30.0));
    assert!((layout.name_left - name.left()).abs() < 0.5);
    assert!((layout.unit_left - unit_left).abs() < 0.5);
    assert!(number_right < layout.unit_left);

    // The action slot found from the digital badge toggles the scope in
    // both analog lists.
    let plot = pos2(layout.action.center().x, name.center().y);
    let target = TraceTarget::Voltage(pin);
    for (signals, plotted) in [(false, true), (true, false)] {
        analog.signals_tab = signals;
        let y = lists[usize::from(signals)].0.center().y;
        let pos = pos2(plot.x, y);
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        render(&ctx, &mut analog, Vec::new());
        render(
            &ctx,
            &mut analog,
            vec![egui::Event::PointerMoved(pos), click(true)],
        );
        render(&ctx, &mut analog, vec![click(false)]);
        let live = analog.sample.analog.as_ref().unwrap();
        assert_eq!(
            live.trace_channels.iter().flatten().any(|channel| channel
                .target
                .same_signal(target, Some(live.voltage_nodes().as_ref()))),
            plotted,
        );
    }
}

#[test]
fn wire_tooltip_stays_on_one_line_and_reads_both_sides_of_a_junction() {
    let ctx = Context::default();
    let mut editor = Workbench::new(&ctx, None, None);
    let mut circuit = Circuit::analog_circuit();
    let wire = crate::circuit::Wire(Point(0, 0), Point(200, 0));
    circuit
        .nodes
        .push(Node::new(Kind::Analog(AnalogPart::DcRail), wire.0, ""));
    for x in [80, 200] {
        let mut load = Node::new(Kind::Analog(AnalogPart::Resistor), Point(x, 0), "");
        load.rotation = 3;
        circuit.nodes.push(load);
        circuit.nodes.push(Node::new(
            Kind::Analog(AnalogPart::Ground),
            Point(x, 80),
            "",
        ));
    }
    circuit.wires.push(wire);
    // The first load's pin lies along the wire and splits it in two.
    assert!(circuit.join_contacts());
    editor.load(circuit, "Wire tooltip test".into(), None);
    assert!(!editor.electron_display.enabled);
    assert!(editor.sample.analog.as_ref().unwrap().wire_flow.is_empty());
    editor.update_analog_flow_sampling(true);
    let view = View {
        origin: pos2(200.0, 250.0),
        zoom: 1.0,
    };
    let render = |editor: &Workbench, x| {
        let wire = *editor
            .circuit()
            .wires
            .iter()
            .find(|wire| wire.contains(Point(x, 0)))
            .unwrap();
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_max_width(45.0);
            editor.wire_tooltip(ui, wire, &view, view.at(Point(x, 2)));
        });
        frame.textures_delta.clear();
        frame
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(text) => {
                    Some((text.galley.text().to_owned(), text.galley.rows.len()))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    for (x, expected) in [(30, "10.00 mA"), (130, "5.00 mA")] {
        let labels = render(&editor, x);
        assert!(labels.contains(&("Analog Wire".into(), 1)));
        assert!(labels.contains(&("Voltage  5.00 V".into(), 1)));
        assert!(labels.contains(&(format!("Current  {expected}"), 1)));
    }
    editor.edit(|circuit| circuit.nodes[0].analog.set_value(AnalogPart::DcRail, 0.0));
    assert!(render(&editor, 30).contains(&("Current  0.00 A".into(), 1)));
    editor.electron_display.enabled = true;
    assert!(render(&editor, 30).contains(&("No current flows here.".into(), 1)));
    editor.electron_display.enabled = false;
    editor.update_analog_flow_sampling(false);
    assert!(editor.sample.analog.as_ref().unwrap().wire_flow.is_empty());
}

#[test]
fn electron_display_speed_direction_and_pause() {
    let mut display = ElectronDisplay {
        enabled: true,
        ..ElectronDisplay::default()
    };
    let start = Point(0, 0);
    let end = Point(80, 0);
    let mut sample = Sample::default();
    sample.wire_flow.push(crate::analog::wire_flow::Segment {
        start,
        end,
        current: 0.001,
    });
    assert!(display.advance(&sample, 0.0, true));
    let initial = display.wire_phase(start, end);
    display.advance(&sample, 0.01, true);
    let normal = display.wire_phase(start, end);
    assert!(normal < initial);
    display.speed = 2.0;
    display.advance(&sample, 0.02, true);
    let fast = display.wire_phase(start, end);
    assert!(((normal - fast) - 2.0 * (initial - normal)).abs() < 1e-5);
    assert!(!display.advance(&sample, 1.0, false));
    assert_eq!(display.wire_phase(start, end), fast);
    sample.wire_flow[0].current = -0.001;
    display.advance(&sample, 1.01, true);
    assert!(display.wire_phase(start, end) > fast);
}

#[test]
fn analog_example_runs_scopes_steps_and_returns_to_digital() {
    let ctx = Context::default();
    let mut editor = Workbench::new(&ctx, None, None);
    editor.perform(Action::RcExample, &ctx);
    assert!(editor.analysis == Some(Analysis::Timing));
    let first = editor.sample.analog.as_ref().unwrap().time;
    editor.advance_clocks(0.01);
    let sample = editor.sample.analog.as_ref().unwrap();
    assert!(sample.time > first);
    assert!(sample.trace.len() > 3);
    assert!(sample.trace.back().unwrap().values[1].unwrap() > 0.0);
    assert_eq!(sample.trace_channels[0].as_ref().unwrap().label, "Vin");
    assert_eq!(sample.trace_channels[1].as_ref().unwrap().label, "Vout");
    editor.trace_analog(TraceTarget::Current(1), "R1".into());
    let sample = editor.sample.analog.as_ref().unwrap();
    let channels = sample
        .trace_channels
        .iter()
        .enumerate()
        .filter_map(|(slot, channel)| Some((slot, channel.as_ref()?)))
        .collect::<Vec<_>>();
    assert_eq!(scope_slots(&channels, "V"), [0, 1]);
    assert_eq!(scope_slots(&channels, "A"), [2]);
    let mut csv = Vec::new();
    scope_csv(&mut csv, sample, 0..sample.trace.len()).unwrap();
    let csv = String::from_utf8(csv).unwrap();
    assert_eq!(
        csv.lines().next(),
        Some("Time (s),Voltage Vin (V),Voltage Vout (V),Current R1 (A)")
    );
    assert!(csv.lines().nth(1).unwrap().ends_with(','));
    assert!(!csv.lines().last().unwrap().ends_with(','));
    editor.step();
    let stepped = editor.sample.analog.as_ref().unwrap().time;
    editor.advance_clocks(1.0);
    assert_eq!(editor.sample.analog.as_ref().unwrap().time, stepped);

    let mut frame = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1352.0, 848.0))),
            ..Default::default()
        },
        |ui| editor.draw(ui),
    );
    frame.textures_delta.clear();
    let labels: Vec<_> = frame
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        })
        .collect();
    assert!(labels.contains(&"Analog scope"));
    assert!(labels.contains(&"Resistor"));

    editor.perform(Action::Example(Example::HalfAdder), &ctx);
    assert!(editor.sample.analog.is_none());
    assert!(editor.analysis.is_none());
    assert_eq!(editor.circuit().nodes.len(), 6);
}
