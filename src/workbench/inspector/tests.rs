use super::*;
use crate::workbench::analog_ui;
use eframe::egui::{PointerButton, Pos2};

const WIDTH: f32 = 215.0;

/// Run two frames of `contents` and return the second, in which every
/// layout has settled.
fn render(
    ctx: &Context,
    editor: &mut Workbench,
    events: Vec<egui::Event>,
    contents: impl Fn(&mut Workbench, &mut Ui),
) -> egui::FullOutput {
    let frame = |editor: &mut Workbench, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, 3000.0))),
                events,
                ..Default::default()
            },
            |ui| contents(editor, ui),
        );
        output.textures_delta.clear();
        output
    };
    frame(editor, events);
    frame(editor, Vec::new())
}

/// Every painted text with the centre of its bounds, from top to bottom.
fn texts(output: &egui::FullOutput) -> Vec<(String, Pos2)> {
    let mut texts: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|entry| match &entry.shape {
            egui::Shape::Text(text) if !text.galley.text().is_empty() => Some((
                text.galley.text().to_owned(),
                text.visual_bounding_rect().center(),
            )),
            _ => None,
        })
        .collect();
    texts.sort_by(|left, right| left.1.y.total_cmp(&right.1.y));
    texts
}

fn height_of(texts: &[(String, Pos2)], title: &str) -> Option<f32> {
    texts
        .iter()
        .find(|(text, _)| text == title)
        .map(|(_, center)| center.y)
}

/// Role and label of every labelled control in the accessibility tree.
fn controls(output: &egui::FullOutput) -> Vec<(String, egui::accesskit::Role)> {
    let update = output.platform_output.accesskit_update.as_ref().unwrap();
    update
        .nodes
        .iter()
        .filter_map(|(_, node)| Some((node.label()?.to_owned(), node.role())))
        .collect()
}

/// One component of every digital kind, and one 74xx chip.
fn digital_nodes() -> Vec<Node> {
    let mut nodes: Vec<_> = crate::format::all_kinds()
        .filter(|kind| !matches!(kind, Kind::Analog(_)))
        .map(|kind| Node::new(kind, Point(0, 0), ""))
        .collect();
    let mut chip = Node::new(Kind::Subcircuit, Point(0, 0), "");
    chip.original_id = "7400.dig".into();
    chip.module = Some(chips::definition(chips::find(&chip.original_id).unwrap()));
    nodes.push(chip);
    nodes
}

fn editor_with(ctx: &Context, circuit: Circuit, selected: Selected) -> Workbench {
    let mut editor = Workbench::new(ctx, None, None);
    editor.load(circuit, "Inspector test".into(), None);
    editor.select(Some(selected));
    editor
}

#[test]
fn every_digital_kind_shows_its_sections_and_rows_in_the_canonical_order() {
    // Titles of rows that several kinds share, in the order of the card.
    const SHARED: [&str; 8] = [
        "Label",
        "Bit width",
        "Address width",
        "Number format",
        "Initial value",
        "Light color",
        "Display as chip",
        "Pin layout",
    ];
    let ctx = Context::default();
    for node in digital_nodes() {
        let kind = node.kind;
        let mut circuit = Circuit::default();
        circuit.nodes.push(node.clone());
        let mut editor = editor_with(&ctx, circuit, Selected::Node(0));
        let output = render(&ctx, &mut editor, Vec::new(), |editor, ui| {
            editor.node_inspector(ui, 0)
        });
        assert_eq!(editor.circuit().nodes[0], node, "{kind:?} changed when shown");
        let texts = texts(&output);
        let at = |title: &str| height_of(&texts, title);

        let header = at(family(&node)).unwrap_or_else(|| panic!("{kind:?} has no header"));
        let properties = at(PROPERTIES).unwrap();
        assert!(header < properties, "{kind:?}");
        let rows: Vec<_> = SHARED.iter().filter_map(|title| at(title)).collect();
        assert!(rows.is_sorted(), "{kind:?} rows {rows:?}");
        let first = if kind == Kind::Tunnel {
            "Net name"
        } else {
            "Label"
        };
        assert!(properties < at(first).unwrap(), "{kind:?}");
        let card_end = rows.last().copied().unwrap_or(properties);

        let live = at(LIVE_SIGNALS);
        assert_eq!(
            live.is_some(),
            kind == Kind::Clock || node.module.is_some() || live_value_title(&node).is_some(),
            "{kind:?}"
        );
        for action in actions(&node, true, false) {
            let button =
                at(action.title).unwrap_or_else(|| panic!("{kind:?} lacks {}", action.title));
            assert!(card_end < button, "{kind:?} {}", action.title);
            assert!(live.is_none_or(|live| button < live), "{kind:?}");
        }
        if let Some(live) = live {
            assert!(card_end < live, "{kind:?}");
            if let Some(module) = &node.module {
                for port in &module.ports {
                    let name = if node.module_chip() {
                        format!("{} · {}", port.number, port.name)
                    } else {
                        port.name.clone()
                    };
                    assert!(live < at(&name).unwrap(), "{kind:?} lacks {name}");
                }
                assert!(at("SIGNAL").is_none(), "{kind:?}");
                continue;
            }
            // The live section is the last one: a row per pin, and one
            // more for a stored value.
            let rows = node.pins().len() as f32 + 1.0;
            let last = texts.last().unwrap().1.y;
            assert!(
                last - live < 13.0 + 27.0 * rows,
                "{kind:?} draws below its live values"
            );
        }
    }
}

#[test]
fn a_property_has_one_control_type_for_every_kind_that_has_it() {
    use egui::accesskit::Role;
    let ctx = Context::default();
    ctx.enable_accesskit();
    let mut seen: HashMap<String, (Role, Kind)> = HashMap::new();
    let mut kinds_with = HashMap::<&str, usize>::new();
    for node in digital_nodes() {
        let kind = node.kind;
        let mut circuit = Circuit::default();
        circuit.nodes.push(node);
        let mut editor = editor_with(&ctx, circuit, Selected::Node(0));
        let output = render(&ctx, &mut editor, Vec::new(), |editor, ui| {
            editor.node_inspector(ui, 0)
        });
        for (label, role) in controls(&output) {
            for title in ["Label", "Bit width", "Number format", "Display as chip"] {
                if label == title {
                    *kinds_with.entry(title).or_default() += 1;
                }
            }
            let (first_role, first_kind) = *seen.entry(label.clone()).or_insert((role, kind));
            assert_eq!(
                role, first_role,
                "{label} is a {role:?} for {kind:?} and a {first_role:?} for {first_kind:?}"
            );
        }
    }
    assert_eq!(seen["Label"].0, Role::TextInput);
    assert_eq!(seen["Bit width"].0, Role::SpinButton);
    assert_eq!(seen["Number format"].0, Role::ComboBox);
    assert_eq!(seen["Display as chip"].0, Role::CheckBox);
    assert_eq!(seen["High"].0, Role::RadioButton);
    for (title, count) in kinds_with {
        assert!(count > 4, "{title} was found for {count} kinds");
    }
}

#[test]
fn rows_follow_one_order_and_apply_to_the_kinds_that_store_them() {
    let position = |row| Row::ORDER.iter().position(|&other| other == row).unwrap();
    assert_eq!(position(Row::Label), 0);
    assert!(position(Row::BitWidth) < position(Row::NumberFormat));
    assert!(position(Row::NumberFormat) < position(Row::Value));
    assert!(position(Row::Value) < position(Row::ChipView));
    assert!(position(Row::ChipView) < position(Row::PinLayout));
    for node in digital_nodes() {
        let has = |row: Row| row.applies(&node);
        assert!(has(Row::Label));
        assert_eq!(has(Row::BitWidth), node.kind.width_editable());
        assert_eq!(has(Row::NumberFormat), node.kind.number_format());
        assert_eq!(has(Row::Value), has_value_field(&node));
    }
}

#[test]
fn a_value_changed_outside_its_field_leaves_nothing_to_apply() {
    let ctx = Context::default();
    let mut circuit = Circuit::default();
    circuit.nodes.push(Node::new(Kind::Fuse, Point(0, 0), "F1"));
    circuit.nodes.push(Node::new(Kind::Dff, Point(0, 200), ""));
    for index in 0..2 {
        let mut editor = editor_with(&ctx, circuit.clone(), Selected::Node(index));
        let show = |editor: &mut Workbench| {
            let output = render(&ctx, editor, Vec::new(), |editor, ui| {
                editor.node_inspector(ui, index)
            });
            texts(&output)
        };
        assert_eq!(height_of(&show(&mut editor), APPLY), None);
        // The Blown switch and a remembered DIP position store the
        // value without the text field.
        let mut changed = editor.circuit().nodes[index].clone();
        changed.initial = 1;
        editor.edit_node(index, changed);
        let texts = show(&mut editor);
        assert_eq!(height_of(&texts, APPLY), None, "node {index}");
        assert_eq!(editor.circuit().nodes[index].initial, 1);
        assert_eq!(editor.property.as_ref().unwrap().value, "1");
    }
}

#[test]
fn labels_are_typed_then_applied_once_in_both_domains() {
    let key = |key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let ctx = Context::default();
    let mut digital = Circuit::default();
    digital.nodes.push(Node::new(Kind::And, Point(0, 0), ""));
    let (mut analog, ..) = analog_ui::rc_example();
    analog.nodes[1].label.clear();
    for (circuit, index) in [(digital, 0), (analog, 1)] {
        let analog = circuit.analog.is_some();
        let mut editor = editor_with(&ctx, circuit, Selected::Node(index));
        let show = |editor: &mut Workbench, events| {
            let output = render(&ctx, editor, events, |editor, ui| editor.inspector(ui));
            texts(&output)
        };
        let field = show(&mut editor, Vec::new())
            .into_iter()
            .find(|(text, _)| text == "Optional")
            .unwrap()
            .1;
        let button = |pressed| egui::Event::PointerButton {
            pos: field,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        show(
            &mut editor,
            vec![egui::Event::PointerMoved(field), button(true)],
        );
        show(&mut editor, vec![button(false)]);
        let texts = show(&mut editor, vec![egui::Event::Text("U7".into())]);
        assert!(height_of(&texts, APPLY).is_some(), "analog {analog}");
        assert_eq!(editor.circuit().nodes[index].label, "", "analog {analog}");
        let texts = show(&mut editor, vec![key(Key::Enter)]);
        assert_eq!(editor.circuit().nodes[index].label, "U7", "analog {analog}");
        assert_eq!(height_of(&texts, APPLY), None, "analog {analog}");
        editor.undo(false);
        assert_eq!(editor.circuit().nodes[index].label, "", "analog {analog}");
    }
}

#[test]
fn headers_wires_and_the_empty_state_read_the_same_in_both_domains() {
    let ctx = Context::default();
    let mut digital = Circuit::default();
    digital.nodes.push(Node::new(Kind::And, Point(0, 0), ""));
    digital
        .wires
        .push(crate::circuit::Wire(Point(0, 0), Point(100, 0)));
    let (analog, ..) = analog_ui::rc_example();
    for circuit in [digital, analog] {
        let analog = circuit.analog.is_some();
        let live = if analog {
            LIVE_MEASUREMENTS
        } else {
            LIVE_SIGNALS
        };
        let node = circuit.nodes[0].clone();
        let show = |selected| {
            let mut editor = editor_with(&ctx, circuit.clone(), Selected::Node(0));
            editor.select(selected);
            let output = render(&ctx, &mut editor, Vec::new(), |editor, ui| {
                editor.inspector(ui)
            });
            texts(&output)
        };

        let texts = show(Some(Selected::Node(0)));
        let order = [node.kind.name(), family(&node), PROPERTIES, "Label", live]
            .map(|title| height_of(&texts, title).unwrap_or_else(|| panic!("no {title}")));
        assert!(order.is_sorted(), "analog {analog}: {order:?}");

        let texts = show(Some(Selected::Wire(0)));
        let order = [SELECTED_WIRE, "From", "To", DELETE_WIRE, live]
            .map(|title| height_of(&texts, title).unwrap_or_else(|| panic!("no {title}")));
        assert!(order.is_sorted(), "analog {analog}: {order:?}");

        assert!(
            height_of(&show(None), EMPTY_STATE).is_some(),
            "analog {analog}"
        );
    }
}

#[test]
fn converting_an_analog_wire_preserves_both_connections_and_undoes_in_one_step() {
    let ctx = Context::default();
    let part = crate::analog::Part::PhysicalWire;
    let (original, ..) = analog_ui::rc_example();
    let wire = original.wires[0];
    let mut editor = editor_with(&ctx, original.clone(), Selected::Wire(0));
    let index = original.nodes.len();
    assert_eq!(editor.convert_physical_wire(0), Ok(index));
    assert!(matches!(editor.selected, Some(Selected::Node(i)) if i == index));
    let node = &editor.circuit().nodes[index];
    assert_eq!(node.kind, Kind::Analog(part));
    assert_eq!(
        node.positioned_pins()
            .map(|(_, point)| point)
            .collect::<Vec<_>>(),
        [wire.0, wire.1]
    );
    assert_eq!(editor.circuit().wires, original.wires[1..]);
    editor.undo(false);
    assert_eq!(*editor.circuit(), original);
}

#[test]
fn a_subcircuit_view_shows_the_same_sections_without_edits() {
    let ctx = Context::default();
    let mut circuit = Circuit::default();
    circuit.nodes.push(digital_nodes().pop().unwrap());
    let mut editor = editor_with(&ctx, circuit, Selected::Node(0));
    editor.inspect_module_tab(0);
    let module = editor.module_view().unwrap().module.clone();
    let show = |editor: &mut Workbench, selected| {
        editor.select(selected);
        let output = render(&ctx, editor, Vec::new(), |editor, ui| {
            editor.module_inspector(ui)
        });
        texts(&output)
    };

    let node = &module.circuit.nodes[0];
    let texts = show(&mut editor, Some(Selected::Node(0)));
    let order = [family(node), LIVE_SIGNALS, "PUBLIC PINS"]
        .map(|title| height_of(&texts, title).unwrap_or_else(|| panic!("no {title}")));
    assert!(order.is_sorted(), "{order:?}");
    assert_eq!(height_of(&texts, PROPERTIES), None);

    assert!(!module.circuit.wires.is_empty());
    let texts = show(&mut editor, Some(Selected::Wire(0)));
    let order = [SELECTED_WIRE, "From", "To", LIVE_SIGNALS, "PUBLIC PINS"]
        .map(|title| height_of(&texts, title).unwrap_or_else(|| panic!("no {title}")));
    assert!(order.is_sorted(), "{order:?}");
    assert_eq!(height_of(&texts, DELETE_WIRE), None);

    assert!(height_of(&show(&mut editor, None), EMPTY_STATE).is_some());
}

#[test]
fn show_in_parent_selects_the_block_without_reading_the_closed_view() {
    let ctx = Context::default();
    // The block has a higher index than any component of its definition.
    let mut circuit = Circuit::default();
    circuit
        .nodes
        .extend((0..40).map(|i| Node::new(Kind::Input, Point(0, 40 * i), "")));
    circuit.nodes.push(digital_nodes().pop().unwrap());
    let block = circuit.nodes.len() - 1;
    let mut editor = editor_with(&ctx, circuit, Selected::Node(block));
    editor.inspect_module_tab(block);
    assert!(editor.module_view().unwrap().module.circuit.nodes.len() < block);

    let show = |editor: &mut Workbench, events| {
        render(&ctx, editor, events, |editor, ui| {
            if editor.module_view().is_some() {
                editor.module_inspector(ui);
            } else {
                editor.inspector(ui);
            }
        })
    };
    let at = texts(&show(&mut editor, Vec::new()))
        .into_iter()
        .find(|(text, _)| text == "Show in parent")
        .unwrap()
        .1;
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    show(
        &mut editor,
        vec![egui::Event::PointerMoved(at), button(true)],
    );
    show(&mut editor, vec![button(false)]);
    assert_eq!(editor.active_tab(), 0);
    assert!(matches!(editor.selected, Some(Selected::Node(index)) if index == block));
}
