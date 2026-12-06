use super::*;
use crate::format::CircuitDocument as _;
use std::rc::Rc;

use logicraft_test_support::{EMPTY_DIGITAL_CIRCUIT, TestFiles};
use rstest::{fixture, rstest};

#[fixture]
fn workbench() -> (Context, Workbench) {
    let ctx = Context::default();
    let editor = Workbench::new(&ctx, None, None);
    (ctx, editor)
}

pub(super) fn dialog_frame(
    ctx: &Context,
    events: Vec<egui::Event>,
    mut draw: impl FnMut(),
) -> egui::FullOutput {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))),
            focused: true,
            events,
            ..Default::default()
        },
        |_| draw(),
    );
    output.textures_delta.clear();
    output
}

pub(super) fn dialog_key(key: Key, modifiers: egui::Modifiers) -> [egui::Event; 2] {
    [true, false].map(|pressed| egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    })
}

#[rstest]
fn remembered_dip_positions_survive_reset_save_and_undo(workbench: (Context, Workbench)) {
    let (_ctx, mut editor) = workbench;
    let mut circuit = Circuit::default();
    let mut bank = Node::new(Kind::DipSwitch, Point(0, 0), "Bank");
    bank.bits = 4;
    bank.remember_dip = true;
    circuit.nodes.push(bank);
    editor.load(circuit, "Switch positions".into(), None);
    let view = View {
        origin: pos2(140.0, 60.0),
        zoom: 1.0,
    };
    editor.canvas_click(&view, view.at(Point(-2 * GRID, 0)), false);
    assert_eq!(editor.signal(0), Signal::Bits(2, 4));
    assert!(editor.dirty());
    editor.set_live_input(0, Signal::Bits(6, 4));
    assert_eq!(editor.signal(0), Signal::Bits(6, 4));
    let reopened = Circuit::from_json(&editor.circuit().to_json()).unwrap();
    assert!(reopened.nodes[0].remember_dip);
    assert_eq!(reopened.nodes[0].initial, 6);
    editor.rebuild(false, None);
    assert_eq!(editor.signal(0), Signal::Bits(6, 4));
    editor.undo(false);
    assert_eq!(editor.signal(0), Signal::Bits(2, 4));
    editor.load(reopened, "Reopened".into(), None);
    assert_eq!(editor.signal(0), Signal::Bits(6, 4));
}

#[rstest]
fn undo_and_redo_restore_the_saved_design_status_across_edit_types(
    workbench: (Context, Workbench),
) {
    let (_ctx, mut editor) = workbench;
    let mut initial = Circuit::default();
    initial
        .nodes
        .push(Node::new(Kind::Rectangle, Point(0, 0), "Annotation"));
    editor.load(initial.clone(), "Design history".into(), None);
    assert!(!editor.dirty());
    let mut styled = initial.nodes[0].clone();
    styled.rectangle.stroke_width += 1;
    editor.edit_rectangle(0, styled.clone());
    assert!(editor.dirty());
    editor.edit(|circuit| {
        circuit.nodes.push(Node::new(Kind::And, Point(100, 0), ""));
        circuit
            .wires
            .push(crate::circuit::Wire(Point(100, 0), Point(200, 0)));
    });
    let final_circuit = editor.circuit().clone();
    editor.undo(false);
    assert_eq!(editor.circuit().nodes, [styled]);
    assert!(editor.circuit().wires.is_empty() && editor.dirty());
    editor.undo(false);
    assert_eq!(*editor.circuit(), initial);
    assert!(!editor.dirty());
    editor.undo(true);
    assert!(editor.dirty());
    editor.undo(true);
    assert_eq!(*editor.circuit(), final_circuit);
}

#[rstest]
fn automatic_counter_keeps_its_clock_phase_through_pause_and_resume(
    workbench: (Context, Workbench),
) {
    let (ctx, mut editor) = workbench;
    editor.perform(Action::Example(Example::AutomaticCounter), &ctx);
    let output = editor
        .circuit()
        .nodes
        .iter()
        .position(|n| n.label == "Q")
        .unwrap();

    assert_eq!(editor.advance_clocks(0.0), Some(0.5));
    assert_eq!(editor.advance_clocks(0.5), Some(0.5));
    assert_eq!(editor.signal(output), Signal::Bits(1, 4));

    editor.session.runtime_mut().set_time(0.75);
    editor.toggle_run();
    assert_eq!(editor.advance_clocks(10.0), None);
    assert_eq!(editor.signal(output), Signal::Bits(1, 4));
    editor.session.runtime_mut().set_time(10.0);
    editor.toggle_run();
    assert_eq!(editor.advance_clocks(10.0), Some(0.25));
    assert_eq!(editor.advance_clocks(10.25), Some(0.5));
    assert_eq!(editor.signal(output), Signal::Bits(1, 4));
    assert_eq!(editor.advance_clocks(10.75), Some(0.5));
    assert_eq!(editor.signal(output), Signal::Bits(2, 4));
}

#[rstest]
fn file_examples_open_both_kinds_of_circuit_and_close_the_menu(workbench: (Context, Workbench)) {
    let (ctx, mut editor) = workbench;
    let frame = |editor: &mut Workbench, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1260.0, 800.0))),
                events,
                ..Default::default()
            },
            |ui| editor.draw(ui),
        );
        output.textures_delta.clear();
        output
    };
    let locate = |output: &egui::FullOutput, caption: &str| {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == caption => {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        })
    };
    let click = |editor: &mut Workbench, pos| {
        let event = |pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(editor, vec![egui::Event::PointerMoved(pos), event(true)]);
        frame(editor, vec![event(false)]);
        frame(editor, vec![])
    };
    let initial = frame(&mut editor, vec![]);
    assert!(locate(&initial, "Browse examples").is_none());
    editor.panels.library = false;
    let file = locate(&frame(&mut editor, vec![]), "File").unwrap();
    let open_examples = |editor: &mut Workbench| {
        let browse = locate(&click(editor, file), "Browse examples").unwrap();
        click(editor, browse)
    };
    let digital = locate(&open_examples(&mut editor), "Digital").unwrap();
    let category = locate(&click(&mut editor, digital), "Arithmetic & bits").unwrap();
    let entry = locate(&click(&mut editor, category), "Count set bits").unwrap();
    let after = click(&mut editor, entry);
    assert_eq!(editor.example, Some(Example::CountOnes));
    assert!(locate(&after, "Browse examples").is_none());

    let analog = locate(&open_examples(&mut editor), "Analog").unwrap();
    let submenu = click(&mut editor, analog);
    assert!(locate(&submenu, "CircuitJS1 example library…").is_some());
    let category = locate(&submenu, "Fundamentals").unwrap();
    let entry = locate(&click(&mut editor, category), "Ohm’s law").unwrap();
    let after = click(&mut editor, entry);
    assert!(editor.circuit().analog.is_some());
    assert_eq!(editor.title, "Ohm’s law");
    assert!(locate(&after, "Browse examples").is_none());

    // Both banks remain reachable from an analog document.
    let from_analog = open_examples(&mut editor);
    assert!(locate(&from_analog, "Digital").is_some());
    assert!(locate(&from_analog, "Analog").is_some());
    let folder = TestFiles::default();
    for file in [
        "74xx/hexCounter.dig",
        "sequential/D-MS.dig",
        "combinatorial/HalfAdder.dig",
    ] {
        folder.write(file, EMPTY_DIGITAL_CIRCUIT);
    }
    editor.example_browser.set_catalog(
        logicraft_formats::example_catalog::Catalog::choose(ExampleLibrary::Digital, folder.path())
            .unwrap(),
    );
    // Each installed library opens from its own submenu.
    let digital = locate(&from_analog, "Digital").unwrap();
    let library = locate(&click(&mut editor, digital), "Digital example library…").unwrap();
    let browser = click(&mut editor, library);
    assert!(locate(&browser, "Half adder").is_some());
    assert!(locate(&browser, "Choose folder…").is_some());
    let sequential = locate(&browser, "Sequential logic").unwrap();
    let filtered = click(&mut editor, sequential);
    assert!(locate(&filtered, "Half adder").is_none());
    assert!(locate(&filtered, "Master–slave D flip-flop").is_some());
    let search = locate(&filtered, "Search examples or folders").unwrap();
    click(&mut editor, search);
    let searched = frame(&mut editor, vec![egui::Event::Text("counter".into())]);
    assert!(locate(&searched, "Master–slave D flip-flop").is_none());
    let entry = locate(&searched, "Three-digit hexadecimal counter").unwrap();
    let after = click(&mut editor, entry);
    assert_eq!(editor.title, "Three-digit hexadecimal counter");
    assert!(editor.path.is_none());
    assert!(editor.circuit().analog.is_none());
    assert!(locate(&after, "Digital example library").is_none());
}

#[rstest]
fn library_examples_use_the_existing_save_confirmation(workbench: (Context, Workbench)) {
    let (ctx, mut editor) = workbench;
    let folder = TestFiles::default();
    folder.write("74xx/hexCounter.dig", EMPTY_DIGITAL_CIRCUIT);
    editor.example_browser.set_catalog(
        logicraft_formats::example_catalog::Catalog::choose(ExampleLibrary::Digital, folder.path())
            .unwrap(),
    );
    editor.edit(|circuit| {
        circuit
            .nodes
            .push(Node::new(Kind::Note, Point(0, 0), "edit"))
    });
    let example = Action::InstalledExample {
        library: ExampleLibrary::Digital,
        index: 0,
        revision: editor.example_browser.revision(),
    };
    editor.action(example.clone(), &ctx);
    assert!(matches!(
        editor.pending,
        Some(Action::InstalledExample { library: ExampleLibrary::Digital, index: 0, .. })
    ));
    editor.perform(example, &ctx);
    assert_eq!(editor.title, "Three-digit hexadecimal counter");
    assert!(editor.path.is_none());
    assert!(!editor.dirty());
}

#[rstest]
fn status_samples_completed_updates_and_resets_when_paused(workbench: (Context, Workbench)) {
    let (ctx, mut editor) = workbench;
    editor.perform(Action::Example(Example::AutomaticCounter), &ctx);
    let frame = |editor: &mut Workbench, now| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                time: Some(now),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
                ..Default::default()
            },
            |ui| editor.draw(ui),
        );
        output.textures_delta.clear();
        output.shapes.into_iter().any(|shape| {
            matches!(shape.shape, egui::Shape::Text(text) if text.galley.text() == "≈2.00 Hz")
        })
    };
    assert!(!frame(&mut editor, 0.0));
    assert!(frame(&mut editor, 2.0));
    assert_eq!(editor.rate.hz, 2.0);
    editor.session.runtime_mut().set_time(2.1);
    editor.toggle_run();
    assert!(!frame(&mut editor, 4.1));
    assert_eq!(editor.rate.hz, 0.0);
    editor.session.runtime_mut().set_time(5.0);
    editor.toggle_run();
    assert!(!frame(&mut editor, 5.0));
    assert!(frame(&mut editor, 7.0));
}

#[rstest]
#[case(false)]
#[case(true)]
fn double_clicking_subcircuits_opens_and_reuses_instance_tabs(
    workbench: (Context, Workbench),
    #[case] embedded: bool,
) {
    let (ctx, mut editor) = workbench;
    let assembly = Example::InverterChip.circuit();
    let mut wrapper =
        subcircuit::Module::from_circuit(PathBuf::from("Wrapper.logicraft"), assembly.clone())
            .unwrap();
    wrapper.embedded = embedded;
    let wrapper = Arc::new(wrapper);
    let mut circuit = Circuit::default();
    circuit.nodes.push(subcircuit::component(wrapper.clone(), Point(0, 0)));
    if embedded {
        circuit.nodes.push(subcircuit::component(wrapper, Point(200, 0)));
    }
    editor.load(circuit, "Nested instances".into(), None);
    editor.panels.controls = false;
    editor.panels.map = false;

    let double_click = |editor: &mut Workbench, index, start_time| {
        let frame = |editor: &mut Workbench, events, time| {
            let mut target = Pos2::ZERO;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 700.0))),
                    events,
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    let rect = ui.available_rect_before_wrap();
                    editor.canvas(ui);
                    if let Some(node) = editor.visible_circuit().nodes.get(index) {
                        let view = View {
                            origin: rect.center() + editor.pan,
                            zoom: editor.zoom,
                        };
                        target = paint::node_rect(&view, node).center();
                    }
                },
            );
            output.textures_delta.clear();
            target
        };
        let pos = frame(editor, vec![], start_time);
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            editor,
            vec![egui::Event::PointerMoved(pos), click(true)],
            start_time + 0.02,
        );
        frame(editor, vec![click(false)], start_time + 0.06);
        frame(editor, vec![click(true)], start_time + 0.10);
        frame(editor, vec![click(false)], start_time + 0.14);
    };
    double_click(&mut editor, 0, 0.0);
    if embedded {
        let view = editor.active_view_id();
        assert!(editor.module_view().is_none());
        let draft = &mut *editor.definition_tabs.active_mut().unwrap().editor;
        assert!(draft.module_view().is_none());
        let mut changed = draft.circuit().nodes[2].clone();
        changed.label = "Renamed gate".into();
        draft.edit_node(2, changed);
        draft.zoom = 1.5;
        draft.duplicate_active_view();
        editor.activate_workspace_group(&[]);
        assert!(editor.has_dirty_subcircuit_tabs());
        assert_eq!(editor.active_view_id(), view);
        double_click(&mut editor, 0, 1.0);
        let draft = editor.innermost_editor();
        assert_eq!(draft.tab_count(), 2);
        assert_eq!(draft.zoom, 1.5);
        assert_eq!(draft.circuit().nodes[2].label, "Renamed gate");
        editor.close_definition_editor(true).unwrap();
        assert_eq!(editor.active_view_id(), view);
        let label = |editor: &Workbench| {
            editor.circuit().nodes[0].module.as_ref().unwrap().circuit.nodes[2].label.clone()
        };
        assert_eq!(label(&editor), "Renamed gate");
        assert_eq!(editor.session.document().undo_len(), 1);
        assert!(Arc::ptr_eq(
            editor.circuit().nodes[0].module.as_ref().unwrap(),
            editor.circuit().nodes[1].module.as_ref().unwrap(),
        ));
        editor.undo(false);
        assert_eq!(editor.active_view_id(), view);
        assert_eq!(label(&editor), assembly.nodes[2].label);
        editor.undo(true);
        assert_eq!(editor.active_view_id(), view);
        assert_eq!(label(&editor), "Renamed gate");
        double_click(&mut editor, 0, 2.0);
        assert_eq!(editor.active_view_id(), view);
        assert!(editor.definition_tabs.active().is_some());
        editor.close_definition_editor(false).unwrap();
        assert_eq!(editor.active_view_id(), view);
        assert_eq!(editor.tab_count(), 1);
        return;
    }
    assert_eq!(editor.module_view().unwrap().path, [0]);
    assert!(editor.definition_tabs.active().is_none());
    double_click(&mut editor, 2, 1.0);
    assert_eq!(editor.module_view().unwrap().path, [0, 2]);
    editor.switch_tab(0);
    double_click(&mut editor, 0, 2.0);
    assert_eq!(editor.module_view().unwrap().path, [0]);
    assert_eq!(editor.tab_count(), 3);
}

#[rstest]
fn memory_viewer_displays_ram_outside_the_live_read_port(workbench: (Context, Workbench)) {
    let (ctx, mut editor) = workbench;
    let circuit = Example::LiveRegisterBank.circuit();
    let index = |name| {
        circuit
            .nodes
            .iter()
            .position(|node| node.label == name)
            .unwrap()
    };
    let clock = index("CLK");
    let read = index("READ A");
    editor.load(circuit, "Memory test".into(), None);
    editor.pulse_clock(clock);
    editor.command(Command::SetInput(read, Signal::Bits(0, 2)));
    assert_eq!(editor.signal(0), Signal::Bits(0, 8));
    let mut frame = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(215.0, 800.0))),
            ..Default::default()
        },
        |ui| editor.node_inspector(ui, 0),
    );
    frame.textures_delta.clear();
    let labels: Vec<_> = frame
        .shapes
        .into_iter()
        .filter_map(|shape| match shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    assert!(labels.iter().any(|label| label == "Browse memory…"));
    editor.memory_viewer = Some(memory::Viewer::new(1, 0, editor.session.runtime().revision(), 2));
    let mut labels = Vec::new();
    for _ in 0..2 {
        let mut frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0))),
                ..Default::default()
            },
            |_| editor.memory_dialog(&ctx),
        );
        frame.textures_delta.clear();
        labels.extend(
            frame
                .shapes
                .into_iter()
                .filter_map(|shape| match shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                }),
        );
    }
    assert!(labels.iter().any(|label| label == "ADDRESS"));
    assert!(labels.iter().any(|label| label == "ASCII"));
    assert!(labels.iter().any(|label| label == "25"));
    assert!(labels.iter().any(|label| label == ".%.."));
    assert!(labels.iter().any(|label| label == "Last write  0x01"));
}

#[rstest]
fn dip_switch_clicks_toggle_individual_bits_after_rotation(workbench: (Context, Workbench)) {
    let (_ctx, mut editor) = workbench;
    let mut circuit = Example::SwitchLights.circuit();
    circuit.nodes[0].rotation = 1;
    editor.load(circuit, "Switch test".into(), None);
    let view = View {
        origin: pos2(300.0, 200.0),
        zoom: 1.25,
    };
    let point = |editor: &Workbench, bit: u8| {
        view.at(editor.circuit().nodes[0].transform(Point(-GRID * (i32::from(bit) + 1), 0)))
    };
    assert_eq!(editor.signal(1), Signal::Bits(0x259, 10));
    editor.canvas_click(&view, point(&editor, 0), false);
    assert_eq!(editor.signal(1), Signal::Bits(0x258, 10));
    editor.canvas_click(&view, point(&editor, 9), true);
    assert_eq!(editor.signal(1), Signal::Bits(0x058, 10));
    editor.canvas_click(&view, point(&editor, 0), false);
    assert_eq!(editor.signal(1), Signal::Bits(0x059, 10));
}

#[rstest]
fn clock_icon_click_steps_only_the_target_clock_even_while_paused(workbench: (Context, Workbench)) {
    let (_ctx, mut editor) = workbench;
    let mut circuit = Circuit::default();
    let manual = Node::new(Kind::Clock, Point(0, 0), "CLK");
    let mut automatic = Node::new(Kind::Clock, Point(140, 0), "AUTO");
    automatic.rotation = 1;
    automatic.realtime = true;
    automatic.frequency = 10;
    circuit.nodes = vec![manual, automatic];
    editor.load(circuit, "Clocks".into(), None);
    editor.toggle_run();
    let view = View {
        origin: pos2(300.0, 240.0),
        zoom: 1.0,
    };
    let click_at = |index: usize| paint::node_rect(&view, &editor.circuit().nodes[index]).center();
    let manual_face = click_at(0);
    let automatic_face = click_at(1);
    let output = view.at(editor.circuit().nodes[0].pos);

    editor.canvas_click(&view, manual_face, false);
    assert_eq!(editor.signal(0), Signal::Bits(1, 1));
    assert_eq!(editor.signal(1), Signal::Bits(0, 1));
    editor.canvas_click(&view, output, false);
    assert_eq!(editor.signal(0), Signal::Bits(1, 1));
    editor.canvas_click(&view, automatic_face, false);
    assert_eq!(editor.signal(1), Signal::Bits(1, 1));
    assert!(!editor.running);
    editor.advance_clocks(1.0);
    assert_eq!(editor.signal(1), Signal::Bits(1, 1));

    editor.toggle_run();
    editor.advance_clocks(1.0);
    editor.advance_clocks(1.051);
    assert_eq!(editor.signal(1), Signal::Bits(0, 1));
    assert_eq!(editor.signal(0), Signal::Bits(1, 1));
}

#[test]
fn clock_labels_values_and_units_share_aligned_rows() {
    let context = Context::default();
    let mut clock = Node::new(Kind::Clock, Point(0, 0), "");
    clock.realtime = true;
    clock.frequency = 30;
    clock.duty = 50;
    let mut output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(310.0, 240.0))),
            ..Default::default()
        },
        |ui| {
            clock_controls(
                ui,
                crate::widgets::Form::Settings,
                &mut clock,
                Signal::Bits(0, 1),
                false,
                (0, 0),
            );
        },
    );
    output.textures_delta.clear();
    let bounds = |name: &str| {
        output
            .shapes
            .iter()
            .find_map(|entry| match &entry.shape {
                egui::Shape::Text(text) if text.galley.text() == name => {
                    Some(text.visual_bounding_rect())
                }
                _ => None,
            })
            .unwrap()
    };
    for (caption, value, unit) in [("Frequency", "30", "Hz"), ("High time", "50", "%")] {
        let y = bounds(caption).center().y;
        assert!((bounds(value).center().y - y).abs() < 2.5);
        assert!((bounds(unit).center().y - y).abs() < 2.5);
        assert!(bounds(value).right() < bounds(unit).left());
    }
    assert!((bounds("Hz").right() - bounds("%").right()).abs() < 1.0);
}

#[test]
fn clock_frequency_accepts_typed_values_and_fast_status_stays_steady() {
    let ctx = Context::default();
    let mut clock = Node::new(Kind::Clock, Point(0, 0), "CLK");
    clock.realtime = true;
    clock.frequency = 30;
    let identity = (0, 0);
    let frame = |clock: &mut Node, running, level, events| {
        let mut fields = [egui::Id::NULL; 2];
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(213.0, 240.0))),
                events,
                ..Default::default()
            },
            |ui| {
                fields =
                    ["Frequency", "High time"].map(|name| ui.scope_id().with((name, identity.0)));
                clock_controls(
                    ui,
                    crate::widgets::Form::Settings,
                    clock,
                    Signal::Bits(level, 1),
                    running,
                    identity,
                );
            },
        );
        output.textures_delta.clear();
        let labels: Vec<_> = output
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        (fields, labels)
    };
    let key = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    let ([field, duty], labels) = frame(&mut clock, true, 0, vec![]);
    assert!(labels.iter().any(|label| label == "Low (0)"));
    ctx.memory_mut(|memory| memory.request_focus(field));
    frame(
        &mut clock,
        true,
        0,
        vec![
            key(Key::A, egui::Modifiers::COMMAND),
            egui::Event::Text("5000".into()),
        ],
    );
    assert_eq!(clock.frequency, 30);
    let (_, labels) = frame(
        &mut clock,
        true,
        0,
        vec![key(Key::Enter, egui::Modifiers::NONE)],
    );
    assert_eq!(clock.frequency, 5000);
    assert!(labels.iter().any(|label| label == "Toggling (5.00 kHz)"));
    let (_, labels) = frame(&mut clock, true, 1, vec![]);
    assert!(labels.iter().any(|label| label == "Toggling (5.00 kHz)"));
    let (_, labels) = frame(&mut clock, false, 1, vec![]);
    assert!(labels.iter().any(|label| label == "High (1)"));

    ctx.memory_mut(|memory| memory.request_focus(field));
    frame(
        &mut clock,
        true,
        1,
        vec![
            key(Key::A, egui::Modifiers::COMMAND),
            egui::Event::Text("0".into()),
        ],
    );
    frame(
        &mut clock,
        true,
        1,
        vec![key(Key::Enter, egui::Modifiers::NONE)],
    );
    assert_eq!(clock.frequency, 5000);

    ctx.memory_mut(|memory| memory.request_focus(duty));
    frame(
        &mut clock,
        true,
        1,
        vec![
            key(Key::A, egui::Modifiers::COMMAND),
            egui::Event::Text("25".into()),
        ],
    );
    assert_eq!(clock.duty, 50);
    frame(
        &mut clock,
        true,
        1,
        vec![key(Key::Enter, egui::Modifiers::NONE)],
    );
    assert_eq!(clock.duty, 25);
}

#[rstest]
fn independent_clocks_respect_mode_frequency_and_single_edge_steps(
    workbench: (Context, Workbench),
) {
    let (_ctx, mut editor) = workbench;
    let mut circuit = Circuit::default();
    for (i, (automatic, frequency)) in [(true, 1), (true, 2), (false, 1)].into_iter().enumerate() {
        let mut clock = Node::new(Kind::Clock, Point(0, i as i32 * GRID), "");
        clock.realtime = automatic;
        clock.frequency = frequency;
        circuit.nodes.push(clock);
    }
    editor.load(circuit, "Clock test".into(), None);
    assert_eq!(editor.advance_clocks(0.0), Some(0.25));
    editor.advance_clocks(0.5);
    assert_eq!(editor.sample.updates, 2);
    assert_eq!(editor.signal(0), Signal::Bits(1, 1));
    assert_eq!(editor.signal(1), Signal::Bits(0, 1));
    assert_eq!(editor.signal(2), Signal::Bits(0, 1));

    editor.session.runtime_mut().set_time(0.5);
    editor.toggle_run();
    editor.session.runtime_mut().set_time(1.0);
    editor.pulse_clock(2);
    assert_eq!(editor.advance_clocks(50.0), None);
    assert_eq!(editor.signal(0), Signal::Bits(1, 1));
    assert_eq!(editor.signal(1), Signal::Bits(0, 1));
    assert_eq!(editor.signal(2), Signal::Bits(1, 1));
}

#[rstest]
fn clocks_with_expensive_catch_up_stay_running(workbench: (Context, Workbench)) {
    let (ctx, mut editor) = workbench;
    editor.perform(Action::Example(Example::AutomaticCounter), &ctx);
    editor.advance_clocks(0.0);
    assert_eq!(editor.advance_clocks(1000.0), Some(0.001));
    assert!(editor.running);
    assert!(editor.sample.clock_limited);
    assert_eq!(editor.sample.updates, 512);
    let next = editor.session.runtime_mut().next_edge();
    editor.advance_clocks(next);
    assert_eq!(editor.sample.updates, 513);
}

#[test]
fn grid_snap_rounds_both_half_grid_ties_toward_positive_infinity() {
    assert_eq!(paint::snap_offset(vec2(-10.0, 10.0)), Point(0, 20));
    assert_eq!(paint::snap_offset(vec2(-30.0, -10.01)), Point(-20, -20));
}

#[rstest]
fn multi_bit_input_dialog_sets_a_runtime_value_without_editing_the_document(
    workbench: (Context, Workbench),
) {
    let (ctx, mut editor) = workbench;
    let mut circuit = Circuit::default();
    let mut input = Node::new(Kind::Input, Point(0, 0), "BUS");
    input.bits = 8;
    circuit.nodes.push(input);
    editor.load(circuit, "Test".into(), None);
    editor.activate_source(0);
    assert_eq!(editor.signal(0), Signal::Bits(0, 8));
    editor.live_input.as_mut().unwrap().value = "0xA5".into();

    for events in [
        vec![],
        vec![],
        vec![egui::Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    ] {
        let mut frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 700.0))),
                events,
                ..Default::default()
            },
            |_| editor.live_input_dialog(&ctx),
        );
        frame.textures_delta.clear();
    }
    assert_eq!(editor.signal(0), Signal::Bits(0xA5, 8));
    assert!(editor.live_input.is_none());
    assert!(!editor.dirty());
}

#[rstest]
fn chip_inspector_opens_the_datasheet_and_links_a_row_to_its_pin(workbench: (Context, Workbench)) {
    let (ctx, mut editor) = workbench;
    let mut circuit = Circuit::default();
    let index = chips::find("74245.dig").unwrap();
    let module = chips::definition(index);
    let node = subcircuit::component(module.clone(), Point(0, 0));
    let first = module
        .ports
        .iter()
        .position(|port| port.number == 2)
        .unwrap();
    let point = node.transform(node.pins()[first].offset);
    circuit.nodes.push(node);
    editor.load(circuit, "74245".into(), None);
    editor.select(Some(Selected::Node(0)));
    let mut frame = |events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 770.0))),
                events,
                ..Default::default()
            },
            |ui| editor.draw(ui),
        );
        output.textures_delta.clear();
        output
    };
    frame(Vec::new());
    let output = frame(Vec::new());
    let locate = |content: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == content => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Inspector did not render {content}"))
    };
    let a1 = locate("2 · A1");
    assert!(locate("1 · DIR").y < a1.y);
    assert!(output.shapes.iter().any(|entry| matches!(
        &entry.shape,
        egui::Shape::Rect(shape)
            if shape.rect.height() == 19.0
                && shape.rect.left() > a1.x
                && (shape.rect.center().y - a1.y).abs() < 3.0
    )));
    let link = locate("Open datasheet ↗");
    let click = |pressed| egui::Event::PointerButton {
        pos: link,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(vec![egui::Event::PointerMoved(link), click(true)]);
    let activated = frame(vec![click(false)]);
    assert!(activated.platform_output.commands.iter().any(|command| {
        matches!(command, egui::OutputCommand::OpenUrl(url)
            if url.url == "https://www.ti.com/lit/ds/symlink/sn74ls245.pdf")
    }));
    frame(vec![egui::Event::PointerMoved(a1)]);
    assert_eq!(editor.inspector_pin, Some(point));
}

#[rstest]
fn finder_selects_and_centers_a_matching_component(workbench: (Context, Workbench)) {
    let (ctx, mut editor) = workbench;
    let frame = |editor: &mut Workbench, mut events: Vec<egui::Event>, modifiers| {
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 770.0))),
                events,
                ..Default::default()
            },
            |ui| editor.draw(ui),
        );
        output.textures_delta.clear();
    };
    let key = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    frame(
        &mut editor,
        vec![key(Key::F, egui::Modifiers::COMMAND)],
        egui::Modifiers::COMMAND,
    );
    assert!(editor.finder.is_some());
    frame(
        &mut editor,
        vec![egui::Event::Text("sUm OuTpUt".into())],
        egui::Modifiers::NONE,
    );
    frame(
        &mut editor,
        vec![key(Key::Enter, egui::Modifiers::NONE)],
        egui::Modifiers::NONE,
    );
    assert!(editor.finder.is_none());
    assert!(matches!(editor.selected, Some(Selected::Node(4))));
    let view = View {
        origin: Pos2::ZERO,
        zoom: 1.0,
    };
    let expected = paint::node_rect(&view, &editor.circuit().nodes[4]).center();
    assert_eq!(editor.pan, -expected.to_vec2() * editor.zoom);
}

pub(super) fn conflicting_circuit() -> Circuit {
    use crate::circuit::Wire;
    let mut circuit = Circuit::default();
    let mut wide = Node::new(Kind::Input, Point(0, 160), "BUS");
    wide.bits = 4;
    circuit.nodes = vec![
        Node::new(Kind::Ground, Point(0, 0), ""),
        Node::new(Kind::Power, Point(0, 20), ""),
        Node::new(Kind::Tunnel, Point(100, 0), "SHARED"),
        Node::new(Kind::Tunnel, Point(400, 0), "SHARED"),
        Node::new(Kind::Output, Point(500, 0), "OUT"),
        wide,
        Node::new(Kind::Output, Point(100, 160), "NARROW"),
    ];
    circuit.wires = vec![
        Wire(Point(0, 0), Point(60, 0)),
        Wire(Point(0, 20), Point(60, 0)),
        Wire(Point(60, 0), Point(100, 0)),
        Wire(Point(400, 0), Point(500, 0)),
        Wire(Point(0, 160), Point(100, 160)),
        Wire(Point(80, -20), Point(80, 40)),
    ];
    circuit
}

#[test]
fn conflict_navigation_cycles_visible_nets_and_highlights_tunnel_branches() {
    let ctx = Context::default();
    let mut editor = Workbench::new(&ctx, None, None);
    editor.load(conflicting_circuit(), "Conflicts".into(), None);
    assert_eq!(
        editor.sample.signals.visible_conflict_points(),
        [Point(0, 0), Point(0, 160)]
    );
    editor.next_conflict();
    assert_eq!(editor.conflict_cursor, Some(Point(0, 0)));
    assert_eq!(
        editor.highlighted_net(),
        editor.sample.signals.scoped_net(0, Point(400, 0))
    );
    assert_ne!(
        editor.highlighted_net(),
        editor.sample.signals.scoped_net(0, Point(80, -20))
    );
    editor.next_conflict();
    assert_eq!(editor.conflict_cursor, Some(Point(0, 160)));
    assert!(
        editor
            .notice
            .as_deref()
            .unwrap()
            .contains("different bit widths")
    );
    editor.next_conflict();
    assert_eq!(editor.conflict_cursor, Some(Point(0, 0)));
}

#[test]
fn long_inspector_lists_keep_scroll_extent_without_building_hidden_rows() {
    let ctx = Context::default();
    let mut visible = Vec::new();
    let mut height = 0.0;
    let mut frame = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
            ..Default::default()
        },
        |ui| {
            let scroll = egui::ScrollArea::vertical()
                .max_height(120.0)
                .vertical_scroll_offset(4_000.0)
                .show(ui, |ui| {
                    panel_rows(ui, "long test list", 2_000, 28.0, |ui, index| {
                        visible.push(index);
                        ui.allocate_exact_size(vec2(100.0, 28.0), Sense::hover());
                    });
                });
            height = scroll.content_size.y;
        },
    );
    frame.textures_delta.clear();
    assert!(height > 56_000.0);
    assert!((1..=8).contains(&visible.len()));
    assert!(visible[0] > 100 && visible[0] < 150);
}

#[rstest]
fn overflow_keeps_the_active_view_visible_and_its_close_button_works(
    workbench: (Context, Workbench),
) {
    let (ctx, mut editor) = workbench;
    for _ in 1..40 {
        editor.duplicate_tab(0);
    }
    let frame = |editor: &mut Workbench, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1010.0, 770.0))),
                events,
                ..Default::default()
            },
            |ui| editor.draw(ui),
        );
        output.textures_delta.clear();
        output
    };
    let locate = |frame: &egui::FullOutput, caption: &str| {
        frame.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == caption => {
                Some(pos2(text.pos.x, text.visual_bounding_rect().center().y))
            }
            _ => None,
        })
    };
    frame(&mut editor, vec![]);
    let right = frame(&mut editor, vec![]);
    assert!(locate(&right, "Circuit").is_some());
    assert!(locate(&right, "View 38").is_none());
    let active = locate(&right, "View 40").unwrap();
    let close = right
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::LineSegment {
                points: [a, b],
                stroke,
            } if *stroke == Stroke::new(1.3, MUTED)
                && (b.x - a.x).abs() == 6.0
                && (b.y - a.y).abs() == 6.0
                && a.x > active.x
                && ((a.y + b.y) * 0.5 - active.y).abs() < 3.0 =>
            {
                Some(a.lerp(*b, 0.5))
            }
            _ => None,
        })
        .unwrap();
    let click = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        &mut editor,
        vec![egui::Event::PointerMoved(close), click(close, true)],
    );
    let output = frame(&mut editor, vec![click(close, false)]);
    assert_eq!(editor.tab_count(), 39);
    assert_eq!(editor.active_view_label(), "View 39");
    let more = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Circle(circle)
                if (circle.radius - 16.0 * 0.085).abs() < 0.01
                    && circle.center.x > close.x
                    && (circle.center.y - active.y).abs() < 3.0 =>
            {
                Some(circle.center)
            }
            _ => None,
        })
        .unwrap();
    frame(
        &mut editor,
        vec![egui::Event::PointerMoved(more), click(more, true)],
    );
    frame(&mut editor, vec![click(more, false)]);
    let popup = frame(&mut editor, vec![]);
    let hidden = locate(&popup, "View 8").unwrap() + vec2(14.0, 0.0);
    frame(
        &mut editor,
        vec![egui::Event::PointerMoved(hidden), click(hidden, true)],
    );
    frame(&mut editor, vec![click(hidden, false)]);
    assert_eq!(editor.active_view_label(), "View 8");
    let output = frame(&mut editor, vec![]);
    assert!(locate(&output, "View 8").is_some());
}

#[rstest]
fn instances_of_one_definition_share_scene_geometry_but_keep_distinct_paths(
    workbench: (Context, Workbench),
) {
    let (_ctx, mut editor) = workbench;
    let module = chips::definition(chips::find("7404.dig").unwrap());
    let mut circuit = Circuit::default();
    circuit
        .nodes
        .push(subcircuit::component(module.clone(), Point(0, 0)));
    circuit
        .nodes
        .push(subcircuit::component(module, Point(400, 0)));
    editor.load(circuit, "Repeated instances".into(), None);
    editor.inspect_module_tab(0);
    let first = editor.module_view().unwrap().clone();
    editor.switch_tab(0);
    editor.inspect_module_tab(1);
    let second = editor.module_view().unwrap();
    assert!(Rc::ptr_eq(&first.scene, &second.scene));
    assert_ne!(
        editor.sample.signals.scope(&first.path),
        editor.sample.signals.scope(&second.path)
    );
}

#[rstest]
fn viewport_tabs_share_live_simulation_but_keep_independent_cameras(
    workbench: (Context, Workbench),
) {
    let (_ctx, mut editor) = workbench;
    let definition = chips::definition(chips::find("7404.dig").unwrap());
    let device = subcircuit::component(definition.clone(), Point(100, 100));
    let pin = |number| {
        let index = definition
            .ports
            .iter()
            .position(|port| port.number == number)
            .unwrap();
        device.transform(device.pins()[index].offset)
    };
    let input = Node::new(Kind::Input, pin(1), "INPUT");
    let output = Node::new(Kind::Output, pin(2), "OUTPUT");
    let inside_output = definition
        .ports
        .iter()
        .find(|port| port.number == 2)
        .unwrap();
    let inside_point = definition.circuit.nodes[inside_output.node].pos;
    let circuit = Circuit {
        nodes: vec![input, output, device],
        ..Circuit::default()
    };
    editor.load(circuit, "View test".into(), None);
    editor.pan = vec2(12.0, 34.0);
    editor.zoom = 1.8;
    editor.fit = false;
    editor.duplicate_tab(0);
    assert_eq!((editor.pan, editor.zoom), (vec2(12.0, 34.0), 1.8));
    editor.pan = vec2(73.0, -19.0);
    editor.zoom = 0.91;
    editor.inspect_module_tab(2);
    assert_eq!(editor.module_view().unwrap().path, [2]);
    assert_eq!(editor.visible_signal(inside_point), Signal::Bits(1, 1));
    editor.command(Command::SetInput(0, Signal::Bits(1, 1)));
    assert_eq!(editor.visible_signal(inside_point), Signal::Bits(0, 1));
    editor.switch_tab(0);
    assert_eq!((editor.pan, editor.zoom), (vec2(12.0, 34.0), 1.8));
    assert_eq!(editor.signal(1), Signal::Bits(0, 1));
    editor.switch_tab(1);
    assert_eq!((editor.pan, editor.zoom), (vec2(73.0, -19.0), 0.91));
    editor.edit(|circuit| {
        circuit.nodes.remove(1);
    });
    editor.switch_tab(2);
    assert_eq!(editor.module_view().unwrap().path, [1]);
    editor.switch_tab(0);
    editor.edit(|circuit| {
        circuit.nodes.remove(1);
    });
    assert_eq!(editor.tab_count(), 2);
}

#[rstest]
fn wheel_scroll_pans_the_canvas_and_explicit_zoom_changes_scale(workbench: (Context, Workbench)) {
    let (ctx, mut editor) = workbench;
    let frame = |editor: &mut Workbench, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1352.0, 816.0))),
                events,
                ..Default::default()
            },
            |ui| editor.draw(ui),
        );
        output.textures_delta.clear();
    };
    frame(&mut editor, vec![]);
    frame(
        &mut editor,
        vec![egui::Event::PointerMoved(pos2(550.0, 420.0))],
    );
    let (pan, zoom) = (editor.pan, editor.zoom);
    frame(
        &mut editor,
        vec![egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(4.0, -5.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        }],
    );
    assert_ne!(editor.pan, pan);
    assert_eq!(editor.zoom, zoom);
    frame(&mut editor, vec![egui::Event::Zoom(0.8)]);
    assert!(editor.zoom < zoom);
}

#[test]
fn hovering_wire_segments_shows_live_details_and_connected_widths() {
    use crate::circuit::Wire;

    let ctx = Context::default();
    let mut editor = Workbench::new(&ctx, None, None);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let mut circuit = Circuit::default();
    for (y, input_width, output_width, initial, floating) in [
        (-90, 8, 8, 0xa5, false),
        (-30, 4, 64, 0, false),
        (30, 16, 16, 0, true),
    ] {
        let mut input = Node::new(Kind::Input, Point(-180, y), "A");
        input.bits = input_width;
        input.initial = initial;
        input.high_z = floating;
        let mut output = Node::new(Kind::Output, Point(180, y), "B");
        output.bits = output_width;
        circuit.nodes.extend([input, output]);
        circuit.wires.push(Wire(Point(-180, y), Point(180, y)));
    }
    circuit.wires.push(Wire(Point(-180, 90), Point(180, 90)));
    editor.load(circuit, "Hover details".into(), None);
    editor.panels.controls = false;
    editor.panels.map = false;
    editor.fit = false;
    editor.zoom = 1.0;
    let mut origin = Pos2::ZERO;
    let mut time = 0.0;
    let mut frame = |editor: &mut Workbench, y: Option<f32>| {
        let events = y
            .map(|y| egui::Event::PointerMoved(origin + vec2(0.0, y)))
            .into_iter()
            .collect();
        time += 0.5;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 700.0))),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                origin = ui.available_rect_before_wrap().center();
                editor.canvas(ui);
            },
        );
        output.textures_delta.clear();
        output
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    frame(&mut editor, None);
    for (y, expected) in [
        (-90.0, &["Wire · 8 bits", "0xA5", "165", "0b10100101"][..]),
        (
            -30.0,
            &["Wire · Width mismatch", "Connected widths · 4, 64 bits"][..],
        ),
        (30.0, &["Wire · 16 bits", "High impedance (Z)"][..]),
        (
            90.0,
            &[
                "Wire · Width unknown",
                "No connected pin specifies a width.",
            ][..],
        ),
    ] {
        frame(&mut editor, Some(y));
        let labels = frame(&mut editor, Some(y));
        for label in expected {
            assert!(
                labels.iter().any(|actual| actual == label),
                "missing {label}: {labels:?}"
            );
        }
    }
}

#[rstest]
fn map_click_recenters_and_status_has_a_hide_menu(workbench: (Context, Workbench)) {
    let (ctx, mut editor) = workbench;
    let frame = |editor: &mut Workbench, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1352.0, 816.0))),
                events,
                ..Default::default()
            },
            |ui| editor.draw(ui),
        );
        output.textures_delta.clear();
        output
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
            .unwrap_or_else(|| panic!("Missing UI text {caption}"))
    };
    let click = |pos, button, pressed| egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut editor, vec![]);
    let first = frame(&mut editor, vec![]);
    let map = locate(&first, "Navigation map") + vec2(55.0, 35.0);
    let pan = editor.pan;
    frame(&mut editor, vec![egui::Event::PointerMoved(map)]);
    frame(&mut editor, vec![click(map, PointerButton::Primary, true)]);
    frame(&mut editor, vec![click(map, PointerButton::Primary, false)]);
    assert_ne!(editor.pan, pan);

    let status = pos2(100.0, 803.0);
    frame(&mut editor, vec![egui::Event::PointerMoved(status)]);
    frame(
        &mut editor,
        vec![click(status, PointerButton::Secondary, true)],
    );
    frame(
        &mut editor,
        vec![click(status, PointerButton::Secondary, false)],
    );
    let menu = frame(&mut editor, vec![]);
    let hide = locate(&menu, "Hide status bar");
    frame(&mut editor, vec![egui::Event::PointerMoved(hide)]);
    frame(&mut editor, vec![click(hide, PointerButton::Primary, true)]);
    frame(
        &mut editor,
        vec![click(hide, PointerButton::Primary, false)],
    );
    assert!(!editor.panels.status);
}

#[rstest]
fn button_face_presses_immediately_and_releases_after_dragging_outside(
    workbench: (Context, Workbench),
) {
    let (ctx, mut editor) = workbench;
    let mut circuit = Circuit::default();
    circuit.nodes.push(Node::new(Kind::Button, Point(0, 0), ""));
    editor.load(circuit, "Button".into(), None);
    editor.panels.controls = false;
    editor.panels.map = false;
    editor.fit = false;
    editor.zoom = 1.0;
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let inside = screen.center() - vec2(30.0, 0.0);
    let outside = screen.center() + vec2(120.0, 100.0);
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
        vec![egui::Event::PointerMoved(inside), button(inside, true)],
    );
    assert_eq!(editor.signal(0), Signal::Bits(1, 1));
    frame(&mut editor, vec![egui::Event::PointerMoved(outside)]);
    assert_eq!(editor.signal(0), Signal::Bits(1, 1));
    frame(&mut editor, vec![button(outside, false)]);
    assert_eq!(editor.signal(0), Signal::Bits(0, 1));
    assert_eq!(editor.circuit().nodes[0].pos, Point(0, 0));
    assert!(!editor.session.document().can_undo());
}

#[rstest]
fn an_imported_circuit_is_untitled_and_a_native_one_keeps_its_path(
    workbench: (Context, Workbench),
) {
    let (_ctx, mut editor) = workbench;
    let folder = tempfile::tempdir().unwrap();
    let foreign = folder.path().join("Adder.dig");
    std::fs::write(
        &foreign,
        r#"<circuit><version>1</version><visualElements><visualElement>
        <elementName>And</elementName><elementAttributes>
        <entry><string>futureOption</string><boolean>true</boolean></entry>
        </elementAttributes><pos x="0" y="0"/></visualElement></visualElements><wires/></circuit>"#,
    )
    .unwrap();
    editor.open_path(foreign);
    assert_eq!(editor.title, "Adder");
    assert!(editor.path.is_none());
    assert_eq!(editor.circuit().nodes[0].kind, Kind::And);
    assert_eq!(
        editor.import_report,
        Some(("Digital", vec!["Dropped “futureOption” on And.".to_owned()]))
    );
    assert!(
        editor
            .notice
            .as_ref()
            .unwrap()
            .contains("Imported from Digital")
    );

    let native = folder.path().join("Adder.logicraft");
    editor.circuit().save(&native).unwrap();
    editor.import_report = None;
    editor.open_path(native.clone());
    assert_eq!(editor.path, Some(native));
    assert!(editor.import_report.is_none());
    assert_eq!(editor.circuit().nodes[0].kind, Kind::And);

    let broken = folder.path().join("Broken.logicraft");
    std::fs::write(&broken, "{\"format\": \"logicraft\", \"version\": 99}").unwrap();
    editor.open_path(broken);
    assert!(
        editor
            .notice
            .as_ref()
            .unwrap()
            .contains("newer file format")
    );
    assert_eq!(editor.title, "Adder");
}

#[rstest]
fn keypad_bus_places_star_and_hash_on_independent_bits(workbench: (Context, Workbench)) {
    let (_ctx, mut editor) = workbench;
    let mut circuit = Circuit::default();
    circuit
        .nodes
        .push(Node::new(Kind::DigitKeypad, Point(0, 0), ""));
    let keypad = |attributes: &str| {
        format!(
            "<circuit><visualElements><visualElement>\
             <elementName>LogicraftDigitKeypad</elementName>\
             <elementAttributes>{attributes}</elementAttributes>\
             <pos x=\"0\" y=\"0\"/></visualElement></visualElements><wires/></circuit>"
        )
    };
    let mode = |mode: &str| {
        format!("<entry><string>logicraftKeypadMode</string><string>{mode}</string></entry>")
    };
    let saved = keypad(&mode("bus"));
    for legacy in [keypad(""), keypad(&mode("pins"))] {
        let old_keypad = &crate::import::digital::from_xml(&legacy).unwrap().nodes[0];
        assert_eq!(old_keypad.keypad_mode, KeypadMode::Bus);
        let pins = old_keypad.pins();
        assert_eq!(pins.len(), 1);
        assert_eq!(pins[0].bits, Some(12));
    }
    editor.load(
        crate::import::digital::from_xml(&saved).unwrap(),
        "Keypad".into(),
        None,
    );
    let view = View {
        origin: Pos2::ZERO,
        zoom: 1.0,
    };
    for (x, keys) in [(26.0, 0x400), (82.0, 0xc00), (26.0, 0x800)] {
        editor.canvas_click(&view, pos2(x, 42.0), false);
        assert_eq!(
            editor.sample.signals.at(Point(140, 0)),
            Signal::Bits(keys, 12)
        );
    }
}

#[rstest]
fn keyboard_capture_drives_row_and_column_outputs(workbench: (Context, Workbench)) {
    let (ctx, mut editor) = workbench;
    let mut circuit = Circuit::default();
    let mut keyboard = Node::new(Kind::Keyboard, Point(100, 0), "");
    keyboard.terminal.keyboard_mode = KeyboardMode::Matrix;
    circuit.nodes = vec![keyboard];
    editor.load(circuit, "Keyboard".into(), None);
    let view = View {
        origin: Pos2::ZERO,
        zoom: 1.0,
    };
    editor.canvas_click(&view, pos2(180.0, 10.0), false);
    assert!(editor.keyboard_capture.is_some());
    let send = |editor: &mut Workbench, key, pressed, modifiers| {
        let mut result = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::WindowFocused(true),
                    egui::Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed,
                        repeat: false,
                        modifiers,
                    },
                ],
                ..Default::default()
            },
            |_| {
                assert!(editor.keyboard_input(&ctx));
            },
        );
        result.textures_delta.clear();
    };
    let matrix = |editor: &Workbench| {
        let signals = &editor.sample.signals;
        [signals.at(Point(240, 40)), signals.at(Point(240, 0))]
    };
    let levels = |row, column| [Signal::Bits(row, 8), Signal::Bits(column, 8)];
    assert_eq!(matrix(&editor), levels(0xff, 0xff));
    send(&mut editor, Key::A, true, egui::Modifiers::NONE);
    assert_eq!(matrix(&editor), levels(0xf7, 0xf7));
    send(&mut editor, Key::W, true, egui::Modifiers::NONE);
    assert_eq!(matrix(&editor), levels(0xf5, 0x77));
    send(&mut editor, Key::A, false, egui::Modifiers::NONE);
    assert_eq!(matrix(&editor), levels(0xfd, 0x7f));
    send(&mut editor, Key::Escape, true, egui::Modifiers::SHIFT);
    assert!(editor.keyboard_capture.is_none());
    assert_eq!(matrix(&editor), levels(0xff, 0xff));
}

#[rstest]
fn shortcuts_rotate_the_placement_preview_and_toggle_analysis(workbench: (Context, Workbench)) {
    let (ctx, mut editor) = workbench;
    let press = |editor: &mut Workbench, key, modifiers| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    },
                ],
                ..Default::default()
            },
            |_| editor.shortcuts(&ctx),
        );
        output.textures_delta.clear();
    };
    let none = egui::Modifiers::NONE;
    let original = editor.circuit().nodes[2].rotation;
    editor.change_tool(Tool::Place(Kind::Not));
    press(&mut editor, Key::R, none);
    assert_eq!(editor.placement_rotation, 1);
    assert_eq!(editor.circuit().nodes[2].rotation, original);
    let view = View {
        origin: Pos2::ZERO,
        zoom: 1.0,
    };
    editor.canvas_click(&view, pos2(500.0, 100.0), false);
    assert_eq!(editor.circuit().nodes.last().unwrap().rotation, 1);
    press(&mut editor, Key::R, egui::Modifiers::SHIFT);
    assert_eq!(editor.circuit().nodes.last().unwrap().rotation, 0);
    assert_eq!(editor.placement_rotation, 0);

    press(&mut editor, Key::W, none);
    assert!(editor.tool == Tool::Wire);
    press(&mut editor, Key::V, none);
    assert!(editor.tool == Tool::Select);
    press(&mut editor, Key::F6, none);
    assert!(editor.analysis == Some(Analysis::Timing));
    press(&mut editor, Key::F9, none);
    assert!(editor.analysis == Some(Analysis::Truth));

    let zoom = editor.zoom;
    press(
        &mut editor,
        Key::Plus,
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
    );
    assert!(editor.zoom > zoom);
    assert!(!editor.fit);
    press(&mut editor, Key::Minus, egui::Modifiers::COMMAND);
    assert!((editor.zoom - zoom).abs() < f32::EPSILON * 2.0);

    editor.load(Example::Counter.circuit(), "Counter".into(), None);
    let clock = editor
        .circuit()
        .nodes
        .iter()
        .position(|node| node.kind == Kind::Clock)
        .unwrap();
    let before = editor.signal(clock);
    press(&mut editor, Key::C, none);
    assert_ne!(editor.signal(clock), before);
}

#[rstest]
fn canvas_input_and_keyboard_shortcuts_work_together(workbench: (Context, Workbench)) {
    let (ctx, mut editor) = workbench;
    let mut time = 0.0;
    let mut frame = |events| {
        time += 1.0 / 60.0;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1352.0, 816.0))),
                events,
                time: Some(time),
                ..Default::default()
            },
            |ui| editor.draw(ui),
        );
        output.textures_delta.clear();
        (
            editor.signal(1),
            editor.signal(4),
            editor.tool,
            editor.running,
        )
    };
    frame(Vec::new());
    frame(Vec::new());
    let pointer = pos2(335.0, 511.0);
    frame(vec![egui::Event::PointerMoved(pointer)]);
    let pointer_button = |pressed| egui::Event::PointerButton {
        pos: pointer,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(vec![pointer_button(true)]);
    let (input, sum, _, _) = frame(vec![pointer_button(false)]);
    assert_eq!((input, sum), (Signal::Bits(1, 1), Signal::Bits(0, 1)));
    let key = |key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let (_, _, tool, _) = frame(vec![key(Key::W)]);
    assert!(tool == Tool::Wire);
    let (_, _, _, running) = frame(vec![key(Key::Space)]);
    assert!(!running);
}
