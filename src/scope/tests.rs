use super::*;
use super::decode::{Decoder, Protocol};
use crate::circuit::{Circuit, Kind, Node, Point};
use rstest::rstest;

fn capture(updates: u64, rows: Vec<Vec<Signal>>) -> Arc<SimulationFrame> {
    let mut frame = SimulationFrame::default();
    frame.updates = updates;
    for row in rows {
        frame.trace.push(&row);
    }
    Arc::new(frame)
}

#[test]
fn digital_rows_use_available_height_and_share_the_hover_guide() {
    let mut frame = capture(8, vec![vec![Signal::Bits(0, 1); 2]; 8]);
    Arc::make_mut(&mut frame).trace_channels = Arc::new(
        ["A", "B"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                TraceChannel::root(index, &Node::new(Kind::Input, Point(0, 0), name))
            })
            .collect(),
    );
    let ctx = egui::Context::default();
    let mut view = TimingView::default();
    let mut render = |events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 320.0))),
                events,
                ..Default::default()
            },
            |ui| {
                view.show(ui, &frame);
            },
        );
        output.textures_delta.clear();
        output
    };
    let first = render(vec![]);
    let plots: Vec<_> = first
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if rect.fill == BG && rect.rect.width() > 400.0 => {
                Some(rect.rect)
            }
            _ => None,
        })
        .collect();
    assert_eq!(plots.len(), 2);
    assert_eq!(plots[0].height(), MAX_DIGITAL_ROW_HEIGHT);
    let pointer = plots[0].center();
    let hovered = render(vec![egui::Event::PointerMoved(pointer)]);
    let guides = hovered
        .shapes
        .iter()
        .filter(|shape| {
            matches!(
                &shape.shape,
                egui::Shape::LineSegment { points, stroke }
                    if stroke.color == HOVER_GUIDE.color
                        && (points[0].x - pointer.x).abs() < 1.0
                        && (points[1].x - pointer.x).abs() < 1.0
            )
        })
        .count();
    assert_eq!(guides, 3, "one guide in each row and one in the ruler");
}

#[rstest]
#[case::centered(-11.0..=11.0, &[-10.0, -5.0, 0.0, 5.0, 10.0])]
#[case::panned(-9.0..=13.0, &[-5.0, 0.0, 5.0, 10.0])]
#[case::exact_boundaries(0.0..=10.0, &[0.0, 2.0, 4.0, 6.0, 8.0, 10.0])]
#[case::empty(0.0..=0.0, &[])]
fn time_grid_keeps_round_ticks_when_the_viewport_pans(
    #[case] viewport: std::ops::RangeInclusive<f64>,
    #[case] expected: &[f64],
) {
    assert_eq!(time_ticks(viewport, 5.0).collect::<Vec<_>>(), expected);
}

#[test]
fn zoom_and_pan_keep_the_capture_stable_until_following_live() {
    let live = capture(100, vec![vec![Signal::Bits(0, 1)]; 12]);
    let newer = capture(140, vec![vec![Signal::Bits(1, 1)]; 12]);
    let mut view = TimingView::default();
    assert_eq!(view.visible_range(12), 0..12);
    view.zoom(12, true);
    assert_eq!(view.visible_range(12), 6..12);
    view.move_window(&live, -3);
    assert_eq!(view.visible_range(12), 3..9);
    assert!(Arc::ptr_eq(view.frame(&newer), &live));
    view.waveform.set_markers([Some(5), Some(7)]);
    view.zoom(12, true);
    assert!(view.visible_range(12).contains(&5));
    view.follow();
    assert!(Arc::ptr_eq(view.frame(&newer), &newer));
    assert_eq!(view.markers(), [None; 2]);
    assert_eq!(view.visible_range(12).end, 12);
}

#[test]
fn waveform_gestures_zoom_at_pointer_and_select_a_range() {
    let frame = capture(64, vec![vec![Signal::Bits(0, 1)]; 64]);
    let mut view = TimingView::default();
    let ctx = egui::Context::default();
    let plot = Rect::from_min_size(pos2(40.0, 40.0), vec2(400.0, 100.0));
    let render = |view: &mut TimingView, modifiers, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 400.0))),
                events: std::iter::once(egui::Event::ModifiersChanged(modifiers))
                    .chain(events)
                    .collect(),
                ..Default::default()
            },
            |ui| {
                view.measurement_panel(ui, &frame);
                let range = view.visible_range(frame.sample_count());
                view.cursor_area(ui, &frame, plot, ui.scope_id().with("waveform"), |pos| {
                    let fraction = ((pos.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
                    range.start + (fraction * (range.len() - 1) as f32).round() as usize
                });
            },
        );
        output.textures_delta.clear();
        output
    };
    let pointer = |fraction| pos2(egui::lerp(plot.x_range(), fraction), plot.center().y);
    let no_modifiers = egui::Modifiers::NONE;
    let shift = egui::Modifiers::SHIFT;
    render(&mut view, no_modifiers, vec![]);
    render(
        &mut view,
        no_modifiers,
        vec![
            egui::Event::PointerMoved(pointer(0.25)),
            egui::Event::Zoom(2.0),
        ],
    );
    assert_eq!(view.visible_range(64), 8..40);
    assert!(Arc::ptr_eq(view.frozen.as_ref().unwrap(), &frame));
    let button = |pos, pressed, modifiers| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    };
    render(
        &mut view,
        no_modifiers,
        vec![
            egui::Event::PointerMoved(pointer(0.5)),
            button(pointer(0.5), true, no_modifiers),
        ],
    );
    render(
        &mut view,
        no_modifiers,
        vec![egui::Event::PointerMoved(pointer(0.25))],
    );
    assert_eq!(view.visible_range(64), 16..48);
    render(
        &mut view,
        no_modifiers,
        vec![
            egui::Event::PointerMoved(pointer(0.125)),
            button(pointer(0.125), false, no_modifiers),
        ],
    );
    assert_eq!(view.visible_range(64), 20..52);
    render(
        &mut view,
        shift,
        vec![
            egui::Event::PointerMoved(pointer(0.75)),
            button(pointer(0.75), true, shift),
        ],
    );
    render(
        &mut view,
        shift,
        vec![egui::Event::PointerMoved(pointer(0.25))],
    );
    render(&mut view, shift, vec![button(pointer(0.25), false, shift)]);
    assert_eq!(view.markers(), [Some(43), Some(28)]);
    assert_eq!(view.measurement_range(64), 28..44);
    assert!(view.tool == ScopeTool::Measure);
    let output = render(&mut view, no_modifiers, vec![]);
    assert!(output.shapes.iter().any(|shape| matches!(
        &shape.shape, egui::Shape::Text(text) if text.galley.text() == "Select range"
    )));
}

#[test]
fn rendered_digital_sweep_shows_the_trigger_and_exports_its_record() {
    let node = Node::new(Kind::Clock, Point(0, 0), "CLK");
    let mut frame = capture(
        10,
        [0, 0, 0, 1, 1, 1, 0, 0]
            .into_iter()
            .map(|bit| vec![Signal::Bits(bit, 1)])
            .collect(),
    );
    let owned = Arc::make_mut(&mut frame);
    owned.trace_channels = Arc::new(vec![TraceChannel::root(0, &node)]);
    owned.trace_times = [0.0, 0.001, 0.002, 0.004, 0.005, 0.007, 0.008, 0.009].into();
    let mut view = TimingView::default();
    view.acquisition.trigger.mode = Mode::Normal;
    view.acquisition.trigger.samples = 4;
    let ctx = egui::Context::default();
    let mut expanded = false;
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        view.toolbar(ui, &frame, &mut expanded, false);
        view.show(ui, &frame);
    });
    output.textures_delta.clear();
    let labels = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(labels.contains(&"T"));
    assert!(labels.contains(&"Triggered"));
    let range = view.export_range(frame.trace.len());
    assert_eq!(range, 2..6);
    let export = vcd(&frame, range).unwrap();
    assert!(export.contains("Capture starts at update 5"));
    assert!(export.contains("#2000000\n1s0"));
    assert!(!export.contains("0s0\n#"));
}

#[test]
fn live_digital_afterglow_is_painted_and_fades_while_frozen() {
    let node = Node::new(Kind::Input, Point(0, 0), "Pulse");
    let channels = Arc::new(vec![TraceChannel::root(0, &node)]);
    let make_frame = |updates, value| {
        let mut frame = capture(updates, vec![vec![Signal::Bits(value, 1)]; 8]);
        Arc::make_mut(&mut frame).trace_channels = Arc::clone(&channels);
        frame
    };
    let high = make_frame(8, 1);
    let low = make_frame(16, 0);
    let ctx = egui::Context::default();
    let mut view = TimingView::default();
    view.acquisition.persistence = Persistence::Fade;
    let mut render = |time, live: &Arc<SimulationFrame>, freeze| {
        if freeze {
            view.freeze(live);
        }
        let input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            view.toolbar(ui, live, &mut false, false);
            view.show(ui, live);
        });
        output.textures_delta.clear();
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::LineSegment { stroke, .. } if stroke.width == 2.65 => {
                    Some(stroke.color)
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    render(0.0, &high, false);
    assert!(render(0.1, &low, false).contains(&paint::MINT.gamma_multiply(0.62)));
    assert!(render(0.475, &low, true).contains(&paint::MINT.gamma_multiply(0.31)));
    assert!(render(0.9, &low, true).is_empty());
}

#[test]
fn vcd_preserves_bus_width_floating_values_and_capture_offset() {
    let mut circuit = Circuit::default();
    let clock = Node::new(Kind::Clock, Point(0, 0), "CLK");
    let mut bus = Node::new(Kind::Output, Point(60, 0), "data bus");
    bus.bits = 8;
    circuit.nodes = vec![clock, bus];
    let mut frame = capture(
        14,
        vec![
            vec![Signal::Bits(0, 1), Signal::Z],
            vec![Signal::Bits(1, 1), Signal::Bits(10, 4)],
            vec![Signal::Bits(1, 1), Signal::Conflict],
        ],
    );
    Arc::make_mut(&mut frame).trace_channels = Arc::new(
        circuit
            .nodes
            .iter()
            .enumerate()
            .map(|(index, node)| TraceChannel::root(index, node))
            .collect(),
    );
    let text = vcd(&frame, 0..frame.trace.len()).unwrap();
    assert!(text.contains("Capture starts at update 12."));
    assert!(text.contains("$var wire 1 s0 CLK_0 $end\n$var wire 4 s1 data_bus_1 $end"));
    assert!(text.ends_with("#0\n$dumpvars\n0s0\nbz s1\n$end\n#1\n1s0\nb1010 s1\n#2\nbx s1\n"));
    let floating = vcd(&frame, 0..1).unwrap();
    assert!(floating.contains("$var wire 8 s1 data_bus_1 $end"));
    let mut short_output = [0; 32];
    let error = write_vcd(
        &mut short_output.as_mut_slice(),
        &frame,
        0..frame.trace.len(),
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WriteZero);

    // Optionally check the generated dump with GTKWave's command-line reader.
    if let Some(reader) = std::env::var_os("GTK_WAVE_VCD_READER") {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("capture.vcd");
        std::fs::write(&input, &text).unwrap();
        let result = std::process::Command::new(reader)
            .arg(input)
            .arg(dir.path().join("capture.fst"))
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(
            std::fs::metadata(dir.path().join("capture.fst"))
                .unwrap()
                .len()
                > 0
        );
    }
}

#[test]
fn removing_a_channel_remaps_the_trigger_decoder_and_hidden_flags() {
    let mut view = TimingView::default();
    view.acquisition.trigger.mode = Mode::Normal;
    view.acquisition.trigger.channel = 3;
    view.decoder = Decoder {
        protocol: Protocol::Spi,
        data: 3,
        clock: 1,
        select: Some(2),
        ..Decoder::default()
    };
    view.hidden.insert(1);
    view.hidden.insert(2);
    view.hidden.insert(3);
    let arming = view.worker_trigger().unwrap().arming;
    view.remove_channel(2);
    assert_eq!(view.worker_trigger().unwrap().arming, arming);
    assert_eq!(view.acquisition.trigger.mode, Mode::Normal);
    assert_eq!(view.acquisition.trigger.channel, 2);
    assert_eq!(view.decoder.protocol, Protocol::Spi);
    assert_eq!(view.decoder.data, 2);
    assert_eq!(view.decoder.clock, 1);
    assert_eq!(view.decoder.select, None);
    assert_eq!(view.hidden, [1, 2].into_iter().collect());

    // A trigger or decoder on the removed channel is disarmed or turned off.
    let mut view = TimingView::default();
    view.acquisition.trigger.mode = Mode::Normal;
    view.acquisition.trigger.channel = 2;
    view.decoder = Decoder {
        protocol: Protocol::Uart,
        data: 2,
        ..Decoder::default()
    };
    view.remove_channel(2);
    assert_eq!(view.acquisition.trigger.mode, Mode::Live);
    assert_eq!(view.decoder.protocol, Protocol::Off);
}

#[test]
fn the_channel_menu_removes_an_added_net_trace_and_not_a_builtin() {
    let mut frame = capture(8, vec![vec![Signal::Bits(0, 1); 3]; 8]);
    Arc::make_mut(&mut frame).trace_channels = Arc::new(vec![
        TraceChannel::root(0, &Node::new(Kind::Input, Point(0, 0), "A")),
        TraceChannel::root(1, &Node::new(Kind::Input, Point(0, 0), "B")),
        TraceChannel::net("A net".to_owned(), 1, 0, 0),
    ]);
    let ctx = egui::Context::default();
    let mut view = TimingView::default();
    let mut action = None;
    let mut render = |events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 320.0))),
                events,
                ..Default::default()
            },
            |ui| action = view.show(ui, &frame),
        );
        output.textures_delta.clear();
        (output, action.take())
    };
    let locate = |output: &egui::FullOutput, text: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(shape) if shape.galley.text() == text => {
                    Some(shape.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{text} appears in the scope view"))
    };
    let click = |render: &mut dyn FnMut(Vec<egui::Event>) -> (egui::FullOutput, Option<ScopeAction>),
                 output: &egui::FullOutput,
                 text: &str,
                 button: egui::PointerButton|
     -> Option<ScopeAction> {
        let pos = locate(output, text);
        let mut action = None;
        for pressed in [true, false] {
            let (_, clicked) = render(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            action = action.or(clicked);
        }
        action
    };
    let offers_removal = |output: &egui::FullOutput| {
        output.shapes.iter().any(|shape| {
            matches!(
                &shape.shape,
                egui::Shape::Text(text) if text.galley.text() == "Remove trace"
            )
        })
    };
    let (first, _) = render(vec![]);
    let (second, _) = render(vec![]);
    // The built-in channel offers no removal: its menu has no such entry.
    let opened = click(&mut render, &first, "A", egui::PointerButton::Secondary);
    assert_eq!(opened, None, "opening the menu removes nothing");
    let (menu, _) = render(vec![]);
    assert!(
        !offers_removal(&menu),
        "a built-in channel must not offer removal"
    );
    render(vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    // The added net's menu does, and choosing it asks for its removal.
    let opened = click(&mut render, &second, "A net", egui::PointerButton::Secondary);
    assert_eq!(opened, None, "opening the menu removes nothing");
    let (menu, _) = render(vec![]);
    assert!(offers_removal(&menu), "the added net's menu offers removal");
    let action = click(&mut render, &menu, "Remove trace", egui::PointerButton::Primary);
    assert_eq!(action, Some(ScopeAction::RemoveDigitalTrace(2)));
}
