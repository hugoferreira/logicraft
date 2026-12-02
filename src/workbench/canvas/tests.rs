use super::*;
use crate::format::CircuitDocument as _;
use eframe::egui::{Frame, Key};

#[test]
fn subcircuit_commands_live_in_the_canvas_context_menu() {
    let ctx = Context::default();
    let mut editor = Workbench::headless(&ctx, None);
    let mut module = Module::from_circuit("Adder".into(), Circuit::half_adder()).unwrap();
    module.embedded = true;
    let block = subcircuit::component(Arc::new(module), Point(0, 0));
    editor.load(
        Circuit {
            nodes: vec![block],
            ..Default::default()
        },
        "Context actions".into(),
        None,
    );
    editor.fit = false;
    editor.zoom = 1.0;
    editor.pan = Vec2::ZERO;
    let bounds = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let view = View {
        origin: bounds.center(),
        zoom: 1.0,
    };
    let node = paint::node_rect(&view, &editor.circuit.nodes[0]).center();
    let mut render = |events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(bounds),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ui, |ui| editor.canvas(ui));
            },
        );
        output.textures_delta.clear();
        output
    };
    render(vec![]);
    let button = |pressed| egui::Event::PointerButton {
        pos: node,
        button: PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    render(vec![egui::Event::PointerMoved(node), button(true)]);
    render(vec![button(false)]);
    let menu = render(vec![]);
    for title in [
        "Inspect in new view",
        "Edit definition",
        "Open a copy",
        "Make unique",
    ] {
        assert!(
            menu.shapes.iter().any(|entry| matches!(
                &entry.shape,
                egui::Shape::Text(text) if text.galley.text() == title
            )),
            "Missing {title}"
        );
    }
}

#[test]
fn canvas_context_menu_dims_unavailable_actions_and_omits_empty_sections() {
    let ctx = Context::default();
    let mut editor = Workbench::headless(&ctx, None);
    editor.load(Circuit::half_adder(), "Context actions".into(), None);
    let render = |editor: &mut Workbench| {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            editor.canvas_context_menu(ui, CanvasMenu::default());
        });
        output.textures_delta.clear();
        output
    };
    let text_alpha = |output: &egui::FullOutput, caption| {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == caption => {
                Some(text.override_text_color.unwrap_or(text.fallback_color).a())
            }
            _ => None,
        })
    };
    let separators = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .filter(|shape| matches!(shape.shape, egui::Shape::LineSegment { .. }))
            .count()
    };
    let empty = render(&mut editor);
    assert!(text_alpha(&empty, "Paste").unwrap() < 255);
    for name in ["Copy", "Cut", "Rotate", "Duplicate", "Delete"] {
        assert!(text_alpha(&empty, name).unwrap() < 255, "{name} should be dimmed");
    }
    assert_eq!(text_alpha(&empty, "Select all"), Some(255));
    assert_eq!(separators(&empty), 1);

    editor.select(Some(Selected::Node(2)));
    let single = render(&mut editor);
    assert_eq!(text_alpha(&single, "Copy"), Some(255));
    assert_eq!(text_alpha(&single, "Create subcircuit…"), None);
    assert_eq!(separators(&single), 1);

    editor.select_region(Region {
        nodes: vec![2, 3],
        wires: Vec::new(),
    });
    let multiple = render(&mut editor);
    assert_eq!(text_alpha(&multiple, "Create subcircuit…"), Some(255));
    assert_eq!(separators(&multiple), 2);
}

#[test]
fn canvas_paste_checks_clipboard_on_open_and_again_on_click() {
    use std::cell::RefCell;
    use std::rc::Rc;

    let ctx = Context::default();
    let mut editor = Workbench::headless(&ctx, None);
    editor.load(Circuit::half_adder(), "Clipboard test".into(), None);
    editor.fit = false;
    editor.zoom = 1.0;
    let clipboard = Rc::new(RefCell::new(None::<String>));
    editor.read_clipboard = Some(Rc::new({
        let clipboard = clipboard.clone();
        move || clipboard.borrow().clone()
    }));
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let render = |editor: &mut Workbench, events| {
        let mut frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ui, |ui| editor.canvas(ui));
            },
        );
        frame.textures_delta.clear();
        frame
    };
    let click = |editor: &mut Workbench, pos, button| {
        for pressed in [true, false] {
            render(
                editor,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    };
    let anchor = pos2(177.0, 428.0);
    let open = |editor: &mut Workbench| {
        egui::Popup::close_all(&ctx);
        render(editor, vec![]);
        click(editor, anchor, PointerButton::Secondary);
        let menu = render(editor, vec![]);
        let label = |caption| {
            menu.shapes.iter().find_map(|entry| match &entry.shape {
                egui::Shape::Text(text) if text.galley.text() == caption => Some((
                    text.visual_bounding_rect().center(),
                    text.override_text_color.unwrap_or(text.fallback_color).a(),
                )),
                _ => None,
            })
        };
        let (position, alpha) = label("Paste").expect("Paste row");
        let (_, enabled_alpha) = label("Select all").expect("Select all row");
        (position, alpha == enabled_alpha)
    };

    for text in [
        None,
        Some("text from another app".into()),
        Some(format!("{}invalid JSON", region::CLIPBOARD_PREFIX)),
        Some(format!(
            "{}{}",
            region::CLIPBOARD_PREFIX,
            Circuit::analog_circuit().to_json()
        )),
    ] {
        *clipboard.borrow_mut() = text;
        assert!(!open(&mut editor).1);
    }

    let text = editor
        .copy_fragment(&Region::single(Selected::Node(2)))
        .unwrap()
        .replacen('\n', "\r\n", 1);
    let at = View {
        origin: screen.center(),
        zoom: 1.0,
    }.world(anchor);
    let (fragment, delta) = editor.prepare_paste(&text, Some(at)).unwrap();
    let before = editor.circuit.nodes.len();
    *clipboard.borrow_mut() = Some(text.clone());
    let (paste, enabled) = open(&mut editor);
    assert!(enabled);
    *clipboard.borrow_mut() = None;
    click(&mut editor, paste, PointerButton::Primary);
    assert_eq!(editor.circuit.nodes.len(), before);
    assert!(editor.notice.as_deref().unwrap().contains("clipboard"));

    *clipboard.borrow_mut() = Some(text);
    let (paste, enabled) = open(&mut editor);
    assert!(enabled);
    click(&mut editor, paste, PointerButton::Primary);
    assert_eq!(editor.circuit.nodes.len(), before + 1);
    assert_eq!(editor.circuit.nodes[before].pos, fragment.nodes[0].pos + delta);
}

#[test]
fn rotated_rectangle_resizes_from_a_corner_and_keeps_its_style() {
    let ctx = Context::default();
    let mut editor = Workbench::new(&ctx, None, None);
    let mut circuit = Circuit::default();
    let mut rectangle = Node::new(Kind::Rectangle, Point(0, 0), "");
    rectangle.rotation = 1;
    rectangle.rectangle.stroke = Some([240, 80, 30, 200]);
    rectangle.rectangle.stroke_width = 4;
    rectangle.rectangle.fill = [20, 100, 160, 96];
    circuit.nodes.push(rectangle.clone());
    let loaded = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(loaded.nodes[0], rectangle);
    editor.load(loaded, "Rectangle".into(), None);
    editor.panels.controls = false;
    editor.panels.map = false;
    editor.fit = false;
    editor.zoom = 1.0;
    editor.select(Some(Selected::Node(0)));
    let revision = editor.runtime.revision();
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let press = screen.center() + vec2(60.0, -60.0);
    let moved = press + vec2(40.0, -20.0);
    let frame = |editor: &mut Workbench, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ui, |ui| editor.canvas(ui));
            },
        );
        output.textures_delta.clear();
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut editor, vec![]);
    frame(
        &mut editor,
        vec![egui::Event::PointerMoved(press), button(press, true)],
    );
    frame(&mut editor, vec![egui::Event::PointerMoved(moved)]);
    assert_eq!(editor.circuit.nodes[0], rectangle);
    assert!(editor.gestures.rectangle_resize.is_some());
    frame(&mut editor, vec![button(moved, false)]);
    assert_eq!(editor.circuit.nodes[0].dimensions, Point(4, 5));
    assert_eq!(editor.circuit.nodes[0].pos, rectangle.pos);
    assert_eq!(editor.circuit.nodes[0].rectangle, rectangle.rectangle);
    assert_eq!(editor.runtime.revision(), revision);
    assert_eq!(editor.history.undo_len(), 1);
    editor.undo(false);
    assert_eq!(editor.circuit.nodes[0], rectangle);
}

#[test]
fn canvas_marquee_moves_connected_parts_and_supports_clipboard_edits() {
    use crate::circuit::Wire;

    let ctx = Context::default();
    let mut editor = Workbench::new(&ctx, None, None);
    let mut source = Node::new(Kind::Input, Point(-160, 0), "A");
    source.initial = 1;
    let buffer = Node::new(Kind::Buffer, Point(-40, 0), "");
    let output = Node::new(Kind::Output, Point(200, 0), "Y");
    let buffer_in = buffer
        .positioned_pins()
        .find(|(pin, _)| !pin.output)
        .unwrap()
        .1;
    let buffer_out = buffer
        .positioned_pins()
        .find(|(pin, _)| pin.output)
        .unwrap()
        .1;
    let circuit = Circuit {
        wires: vec![Wire(source.pos, buffer_in), Wire(buffer_out, output.pos)],
        nodes: vec![source, buffer, output],
        ..Circuit::default()
    };
    editor.load(circuit.clone(), "Region test".into(), None);
    editor.fit = false;
    editor.zoom = 1.0;
    editor.pan = Vec2::ZERO;
    editor.panels.map = false;
    editor.panels.controls = false;

    let screen = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 650.0));
    let mut time = 0.0;
    let mut render = |editor: &mut Workbench, mut events: Vec<_>, modifiers| {
        time += 1.0 / 60.0;
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                editor.shortcuts(&ctx);
                editor.canvas(ui);
            },
        );
        output.textures_delta.clear();
        output
    };
    let none = egui::Modifiers::NONE;
    render(&mut editor, Vec::new(), none);
    let origin = editor.canvas_bounds.unwrap().center();
    let pointer_with = |pos, pressed, modifiers| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers,
    };
    let pointer = |pos, pressed| pointer_with(pos, pressed, none);
    let from = origin + vec2(editor.scene.parts[0].body.left() - 30.0, -100.0);
    let to = origin + vec2(70.0, 70.0);
    render(
        &mut editor,
        vec![egui::Event::PointerMoved(from), pointer(from, true)],
        none,
    );
    render(&mut editor, vec![egui::Event::PointerMoved(to)], none);
    assert!(editor.gestures.marquee.is_some());
    render(&mut editor, vec![pointer(to, false)], none);
    assert_eq!(editor.region.nodes, [0, 1]);
    assert_eq!(editor.region.wires, [0]);
    assert_eq!(editor.circuit, circuit);

    let shift = egui::Modifiers::SHIFT;
    let output_pos = origin + editor.scene.parts[2].body.center().to_vec2();
    for expected in [&[0, 1, 2][..], &[0, 1][..]] {
        render(
            &mut editor,
            vec![
                egui::Event::PointerMoved(output_pos),
                pointer_with(output_pos, true, shift),
            ],
            shift,
        );
        render(
            &mut editor,
            vec![pointer_with(output_pos, false, shift)],
            shift,
        );
        assert_eq!(editor.region.nodes, expected);
    }

    let from = origin + editor.scene.parts[1].body.center().to_vec2();
    let to = from + vec2(40.0, 80.0);
    render(
        &mut editor,
        vec![egui::Event::PointerMoved(from), pointer(from, true)],
        none,
    );
    render(&mut editor, vec![egui::Event::PointerMoved(to)], none);
    assert_eq!(editor.gestures.drag.as_ref().unwrap().delta, Point(40, 80));
    assert_eq!(editor.circuit, circuit);
    render(&mut editor, vec![pointer(to, false)], none);
    assert_eq!(editor.circuit.nodes[0].pos, Point(-120, 80));
    assert_eq!(editor.circuit.nodes[1].pos, Point(0, 80));
    assert_eq!(editor.circuit.nodes[2], circuit.nodes[2]);
    assert_eq!(editor.signal(2), Signal::Bits(1, 1));
    assert_eq!(editor.history.undo_len(), 1);

    let moved = editor.circuit.clone();
    let command = egui::Modifiers::COMMAND;
    let key = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    render(&mut editor, vec![key(Key::R, none)], none);
    assert_eq!(editor.circuit.nodes[1].rotation, 1);
    assert_eq!(editor.signal(2), Signal::Bits(1, 1));
    render(&mut editor, vec![key(Key::Z, command)], command);
    assert_eq!(editor.circuit, moved);
    render(&mut editor, vec![key(Key::Z, command)], command);
    assert_eq!(editor.circuit, circuit);

    render(&mut editor, vec![key(Key::A, command)], command);
    let output = render(&mut editor, vec![egui::Event::Copy], command);
    let text = output
        .platform_output
        .commands
        .into_iter()
        .find_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text),
            _ => None,
        })
        .expect("selection copied to the clipboard");
    let crlf = text.replacen('\n', "\r\n", 1);
    for text in [text, crlf] {
        render(
            &mut editor,
            vec![egui::Event::PointerGone, egui::Event::Paste(text)],
            command,
        );
        assert_eq!(editor.region.nodes, [3, 4, 5]);
        assert_eq!(editor.region.wires, [2, 3]);
        assert_eq!(editor.circuit.nodes[3].pos, Point(-160 + GRID, GRID));
        render(&mut editor, vec![egui::Event::Cut], command);
        assert_eq!(editor.circuit, circuit);
        assert!(!editor.has_selection());
    }
}

#[test]
fn a_part_or_wire_that_an_edit_puts_on_a_wire_is_connected_to_it() {
    use crate::circuit::Wire;
    for analog in [false, true] {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = if analog {
            Circuit::analog_circuit()
        } else {
            Circuit::default()
        };
        // A wire end already rests on the long wire. It was never connected.
        circuit.wires = vec![
            Wire(Point(0, 0), Point(400, 0)),
            Wire(Point(300, 0), Point(300, 80)),
        ];
        editor.load(circuit, "Contacts".into(), None);
        let view = View {
            origin: pos2(140.0, 60.0),
            zoom: 1.0,
        };
        let kind = if analog {
            Kind::Analog(AnalogPart::Probe)
        } else {
            Kind::Output
        };

        // Placing a part with its pin on the wire splits the wire there.
        editor.change_tool(Tool::Place(kind));
        editor.canvas_click(&view, view.at(Point(100, 0)), false);
        assert_eq!(
            editor.circuit.wires,
            [
                Wire(Point(0, 0), Point(100, 0)),
                Wire(Point(100, 0), Point(400, 0)),
                Wire(Point(300, 0), Point(300, 80)),
            ],
            "the resting wire end stays as it was"
        );
        assert_eq!(editor.scene.junctions, [(Point(100, 0), 3)]);
        assert_eq!(editor.history.undo_len(), 1);

        // Moving a part so that its pin lands on a wire connects it as well.
        editor.edit(|circuit| circuit.nodes.push(Node::new(kind, Point(200, 200), "")));
        editor.select(Some(Selected::Node(1)));
        editor.transform_region(Transform::Translate(Point(0, -200)));
        assert!(
            editor
                .circuit
                .wires
                .contains(&Wire(Point(100, 0), Point(200, 0)))
        );

        // A new wire that passes over the resting end picks it up.
        editor.edit(|circuit| circuit.wire_path(&[Point(260, 80), Point(340, 80)]));
        assert!(
            editor
                .circuit
                .wires
                .contains(&Wire(Point(260, 80), Point(300, 80)))
        );

        // Each edit, with the junction it made, is one step back.
        editor.undo(false);
        editor.undo(false);
        editor.undo(false);
        editor.undo(false);
        assert_eq!(editor.circuit.wires.len(), 2);
        assert!(!editor.dirty());
    }
}

#[test]
fn the_crossing_outline_of_a_wire_stops_short_of_its_ends() {
    let width = 4.0;
    // The outline is two pixels wider on each side. At a corner it would
    // reach across half the width of the wire that meets this one.
    let [start, end] = crossing_gap([pos2(100.0, 50.0), pos2(300.0, 50.0)], width).unwrap();
    assert_eq!((start.y, end.y), (50.0, 50.0));
    assert!(start.x >= 100.0 + width / 2.0 && end.x <= 300.0 - width / 2.0);
    let [top, bottom] = crossing_gap([pos2(100.0, 250.0), pos2(100.0, 50.0)], width).unwrap();
    assert!(top.y <= 250.0 - width / 2.0 && bottom.y >= 50.0 + width / 2.0);
    // A stub shorter than the two insets has no outline.
    assert!(crossing_gap([pos2(0.0, 0.0), pos2(4.0, 0.0)], width).is_none());
}

#[test]
fn signal_hover_rounds_wire_elbows_without_covering_the_wire() {
    use crate::circuit::Wire;

    let ctx = Context::default();
    let mut editor = Workbench::new(&ctx, None, None);
    let start = Point(0, 100);
    let elbow = Point(0, 0);
    let end = Point(160, 0);
    let mut input = Node::new(Kind::Input, start, "Bus");
    let mut output = Node::new(Kind::Output, end, "Output");
    input.bits = 3;
    output.bits = 3;
    editor.load(
        Circuit {
            nodes: vec![input, output],
            wires: vec![Wire(start, elbow), Wire(elbow, end)],
            ..Circuit::default()
        },
        "Hovered elbow".into(),
        None,
    );
    editor.sample_simulation();
    editor.inspector_pin = Some(start);
    let view = View {
        origin: pos2(200.0, 160.0),
        zoom: 1.0,
    };
    for thick in [false, true] {
        editor.panels.thick_bus_wires = thick;
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            editor.paint_circuit(ui.painter(), &view, None);
        });
        frame.textures_delta.clear();
        let width = if thick { 2.0 * BUS_WIRE_WEIGHT } else { 2.0 };
        let halo_width = width + WIRE_HIGHLIGHT_PADDING;
        let legs = [
            [view.at(start), view.at(elbow)],
            [view.at(elbow), view.at(end)],
        ];
        let last_halo = frame
            .shapes
            .iter()
            .rposition(|entry| match &entry.shape {
                egui::Shape::Path(path) => path.stroke.width == halo_width,
                egui::Shape::Circle(circle) => circle.fill == MINT_BG,
                _ => false,
            })
            .expect("highlight behind the wire");
        for leg in legs {
            let ink = frame
                .shapes
                .iter()
                .position(|entry| match &entry.shape {
                    egui::Shape::Path(path) if thick => {
                        path.points == leg && path.stroke.width == width
                    }
                    egui::Shape::LineSegment { points, stroke } if !thick => {
                        *points == leg && stroke.width == width
                    }
                    _ => false,
                })
                .expect("signal stroke");
            assert!(ink > last_halo);
        }
        assert!(frame.shapes.iter().any(|entry| matches!(
            &entry.shape,
            egui::Shape::Circle(circle)
                if circle.center == view.at(elbow)
                    && circle.radius == halo_width / 2.0
                    && circle.fill == MINT_BG
        )));
    }
}

#[test]
fn bus_wire_weight_and_markers_are_independent() {
    use crate::circuit::Wire;

    let ctx = Context::default();
    let mut editor = Workbench::new(&ctx, None, None);
    let mut circuit = Circuit::default();
    for (y, length, source_bits, sink_bits) in [
        (0, 160, 3, 3),
        (60, 160, 1, 1),
        (120, 160, 4, 8),
        (180, 20, 2, 2),
    ] {
        let mut source = Node::new(Kind::Input, Point(0, y), "Source");
        source.bits = source_bits;
        source.high_z = true;
        let mut sink = Node::new(Kind::Output, Point(length, y), "Sink");
        sink.bits = sink_bits;
        circuit.wires.push(Wire(source.pos, sink.pos));
        circuit.nodes.extend([source, sink]);
    }
    let wires = circuit.wires.clone();
    editor.load(circuit, "Bus wire styles".into(), None);
    editor.sample_simulation();
    let view = View {
        origin: pos2(200.0, 160.0),
        zoom: 1.0,
    };
    let normal = [2.0; 4];
    let thick = [2.0 * BUS_WIRE_WEIGHT, 2.0, 2.0, 2.0 * BUS_WIRE_WEIGHT];
    for (use_weight, use_markers, expected_strokes) in [
        (false, false, normal),
        (true, false, thick),
        (false, true, normal),
        (true, true, thick),
    ] {
        editor.panels.thick_bus_wires = use_weight;
        editor.panels.show_bus_widths = use_markers;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            editor.paint_circuit(ui.painter(), &view, None);
        });
        output.textures_delta.clear();
        let stroke_at = |expected_points: [Pos2; 2]| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Path(path) if use_weight && path.points == expected_points => {
                    Some(path.stroke.width)
                }
                egui::Shape::LineSegment { points, stroke }
                    if !use_weight && *points == expected_points =>
                {
                    Some(stroke.width)
                }
                _ => None,
            })
        };
        for (wire, expected) in wires.iter().zip(expected_strokes) {
            assert_eq!(
                stroke_at([view.at(wire.0), view.at(wire.1)]),
                Some(expected),
                "{wire:?}"
            );
            for (point, lead) in [(wire.0, Point(-9, 0)), (wire.1, Point(9, 0))] {
                assert_eq!(
                    stroke_at([view.at(point), view.at(point + lead)]),
                    Some(expected),
                    "port at {point:?}"
                );
            }
        }
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .filter(|label| label.parse::<u8>().is_ok())
            .collect();
        assert_eq!(labels, if use_markers { &["3"][..] } else { &[] });
        assert_eq!(
            output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::LineSegment { points, .. }
                if *points == [pos2(275.0, 166.0), pos2(285.0, 154.0)])
            }),
            use_markers
        );
    }
}
