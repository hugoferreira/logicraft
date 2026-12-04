use super::*;
use crate::circuit::{GRID, Point, Wire};
use crate::render::paint::MINT_BG;
use crate::sim::Simulator;
use crate::subcircuit::component;
use crate::workbench::{Region, lint};
use crate::{circuit::Signal, format::CircuitDocument as _, sim::Kernel};

#[test]
fn extraction_preserves_tunnel_nets_and_the_external_truth_table() {
    let nodes = vec![
        Node::new(Kind::Input, Point(-140, 0), "A"),
        Node::new(Kind::Output, Point(180, 0), "Y"),
        Node::new(Kind::Tunnel, Point(-100, 0), "link"),
        Node::new(Kind::Tunnel, Point(-40, 0), "link"),
        Node::new(Kind::Not, Point(20, 0), "Invert"),
    ];
    let [input, output] = nodes[4]
        .positioned_pins()
        .map(|(_, at)| at)
        .collect::<Vec<_>>()[..]
    else {
        panic!("expected two inverter pins");
    };
    let original = Circuit {
        nodes,
        wires: vec![
            Wire(Point(-140, 0), Point(-100, 0)),
            Wire(Point(-40, 0), input),
            Wire(output, Point(180, 0)),
        ],
        ..Default::default()
    };
    let selected = Region {
        nodes: vec![3, 4],
        wires: vec![1],
    };
    let draft = Extraction::prepare(&original, &selected).unwrap();
    assert_eq!(draft.ports().len(), 2);
    let names = draft.names();
    let (extracted, block) = draft.finish("Inverter", &names).unwrap();
    let round_trip = Circuit::from_json(&extracted.to_json()).unwrap();
    assert_eq!(
        round_trip.nodes[block].module.as_ref().unwrap().ports.len(),
        2
    );
    for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
        let mut before = Simulator::with_kernel(&original, kernel);
        let mut after = Simulator::with_kernel(&round_trip, kernel);
        for value in [0, 1, 0] {
            let signal = Signal::Bits(value, 1);
            before.set_source(0, signal);
            after.set_source(0, signal);
            before.settle();
            after.settle();
            assert_eq!(
                before.read_node(1, &original.nodes[1]),
                Signal::Bits(1 - value, 1)
            );
            assert_eq!(
                after.read_node(1, &round_trip.nodes[1]),
                Signal::Bits(1 - value, 1),
                "{kernel:?}"
            );
        }
    }
}

#[test]
fn shared_definition_edits_keep_wiring_and_per_instance_values() {
    let mut value = Node::new(Kind::Constant, Point(0, 0), "Level");
    value.bits = 8;
    value.initial = 1;
    value.module_setting = Some(Arc::new(ModuleSetting::Parameter(1)));
    let mut pin = Node::new(Kind::Output, Point(80, 0), "Q");
    pin.bits = 8;
    let output = value.positioned_pins().next().unwrap().1;
    let definition = Circuit {
        wires: vec![Wire(output, pin.pos)],
        nodes: vec![value, pin],
        ..Default::default()
    };
    let mut definition = Module::from_circuit("Source".into(), definition).unwrap();
    definition.embedded = true;
    let definition = Arc::new(definition);
    let mut first = component(definition.clone(), Point(0, 0));
    first.module_setting = Some(Arc::new(ModuleSetting::Overrides([(1, 7)].into())));
    let second = component(definition.clone(), Point(0, 160));
    let mut root = Circuit::default();
    let mut outputs = Vec::new();
    for instance in [&first, &second] {
        let at = instance.positioned_pins().next().unwrap().1;
        let mut probe = Node::new(Kind::Output, at + Point(100, 0), "Probe");
        probe.bits = 8;
        root.wires.push(Wire(at, probe.pos));
        outputs.push(probe);
    }
    root.nodes = vec![first, second];
    root.nodes.extend(outputs);
    let ctx = Context::default();
    let mut workbench = Workbench::headless(&ctx, None);
    workbench.load(root.clone(), "Top".into(), None);
    workbench.open_definition_editor(&ctx, definition).unwrap();
    let editor = &mut workbench.definition_tabs.active_mut().unwrap().editor;
    let mut value = editor.circuit().nodes[0].clone();
    value.initial = 4;
    editor.edit_node(0, value);
    let mut pin = editor.circuit().nodes[1].clone();
    pin.label = "Renamed".into();
    editor.edit_node(1, pin);
    workbench.close_definition_editor(true).unwrap();
    assert_eq!(root.wires, workbench.circuit().wires);
    let revised = workbench.circuit().nodes[0].module.as_ref().unwrap();
    assert!(Arc::ptr_eq(
        revised,
        workbench.circuit().nodes[1].module.as_ref().unwrap()
    ));
    assert_eq!(revised.ports[0].name, "Renamed");
    let round_trip = Circuit::from_json(&workbench.circuit().to_json()).unwrap();
    for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
        let mut sim = Simulator::with_kernel(&round_trip, kernel);
        sim.settle();
        assert_eq!(sim.read_node(2, &round_trip.nodes[2]), Signal::Bits(7, 8));
        assert_eq!(sim.read_node(3, &round_trip.nodes[3]), Signal::Bits(4, 8));
    }
    workbench.undo(false);
    assert_eq!(*workbench.circuit(), root);
    workbench.undo(true);
    workbench.make_definition_unique(1).unwrap();
    let round_trip = Circuit::from_json(&workbench.circuit().to_json()).unwrap();
    assert_ne!(
        round_trip.nodes[0].module.as_ref().unwrap().path,
        round_trip.nodes[1].module.as_ref().unwrap().path
    );
}

/// A definition with one eight-bit output and no inputs.
fn source(name: &str, parts: Vec<Node>) -> Arc<Module> {
    let mut value = Node::new(Kind::Constant, Point(0, 0), "Level");
    value.bits = 8;
    let mut pin = Node::new(Kind::Output, Point(80, 0), "Q");
    pin.bits = 8;
    let output = value.positioned_pins().next().unwrap().1;
    let mut nodes = vec![value, pin];
    nodes.extend(parts);
    let circuit = Circuit {
        wires: vec![Wire(output, Point(80, 0))],
        nodes,
        ..Default::default()
    };
    let mut module = Module::from_circuit(name.into(), circuit).unwrap();
    module.embedded = true;
    Arc::new(module)
}

/// Two `Mid` blocks that each hold two `Leaf` blocks, and an unplaced
/// `Spare` definition.
fn nested_document() -> (Circuit, [Arc<Module>; 3]) {
    let leaf = source("Leaf", Vec::new());
    let mid = source(
        "Mid",
        vec![
            component(leaf.clone(), Point(0, 200)),
            component(leaf.clone(), Point(0, 400)),
        ],
    );
    let spare = source("Spare", Vec::new());
    let root = Circuit {
        nodes: vec![
            component(mid.clone(), Point(0, 0)),
            component(mid.clone(), Point(0, 200)),
        ],
        subcircuits: vec![spare.clone()],
        ..Default::default()
    };
    (root, [leaf, mid, spare])
}

#[test]
fn nested_definition_edit_keeps_actions_in_the_toolbar_with_long_titles() {
    let leaf = source("Leaf", Vec::new());
    let middle = source(
        "Middle definition ".repeat(7).trim_end(),
        vec![
            component(leaf.clone(), Point(0, 200)),
            component(leaf.clone(), Point(0, 400)),
        ],
    );
    let outer = source(
        "Outer definition ".repeat(7).trim_end(),
        vec![component(middle.clone(), Point(0, 200))],
    );
    let ctx = Context::default();
    let mut workbench = Workbench::headless(&ctx, None);
    workbench.load(
        Circuit {
            nodes: vec![component(outer.clone(), Point(0, 0))],
            ..Default::default()
        },
        "Top-level document ".repeat(7).trim_end().into(),
        None,
    );
    let frame = |workbench: &mut Workbench, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1352.0, 816.0),
                )),
                events,
                ..Default::default()
            },
            |ui| workbench.draw(ui),
        );
        output.textures_delta.clear();
        output
    };
    let label = |output: &egui::FullOutput, caption: &str| {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == caption => {
                let bounds = text.visual_bounding_rect();
                assert!(
                    shape.clip_rect.contains_rect(bounds),
                    "{caption} is clipped"
                );
                Some(bounds.center())
            }
            _ => None,
        })
    };
    let click = |workbench: &mut Workbench, output: &egui::FullOutput, caption| {
        let pos = label(output, caption).unwrap_or_else(|| panic!("missing {caption}"));
        for pressed in [true, false] {
            frame(
                workbench,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        frame(workbench, vec![])
    };

    frame(&mut workbench, vec![]);
    let parent = frame(&mut workbench, vec![]);
    for definition in [outer, middle.clone(), leaf] {
        workbench
            .innermost_editor()
            .open_definition_editor(&ctx, definition)
            .unwrap();
    }
    let clean = frame(&mut workbench, vec![]);
    let apply_tint = |output: &egui::FullOutput| {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Apply" => {
                Some(text.override_text_color.unwrap_or(text.fallback_color))
            }
            _ => None,
        })
    };
    let warning = crate::render::paint::ORANGE;
    let disabled = crate::render::paint::DIM.gamma_multiply(0.62);
    assert_eq!(apply_tint(&clean), Some(disabled));
    let file = label(&clean, "File").unwrap();
    assert_eq!(file, label(&parent, "File").unwrap());
    assert_eq!(label(&clean, "Select"), label(&parent, "Select"));
    assert!((label(&clean, "Close").unwrap().y - file.y).abs() < 2.0);
    assert!(label(&clean, "No changes").unwrap().y > 784.0);
    assert!(label(&clean, "Main circuit").is_some());
    let selected_tab = |caption| {
        let position = label(&clean, caption).unwrap();
        clean
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(tab) if tab.fill == MINT_BG && tab.rect.contains(position) => {
                    Some(tab)
                }
                _ => None,
            })
            .expect("selected subcircuit tab surface")
    };
    let group = selected_tab("Leaf");
    let view = selected_tab("Circuit");
    assert_eq!(group.rect.y_range(), view.rect.y_range());
    assert_eq!(group.corner_radius, view.corner_radius);
    assert!(group.rect.top() >= crate::workbench::app::TOOLBAR_HEIGHT);
    assert!(group.rect.top() < crate::workbench::app::TOOLBAR_HEIGHT + 8.0);
    workbench.innermost_editor().edit(|circuit| {
        circuit.nodes[0].label = "Changed level".into();
    });
    workbench.innermost_editor().duplicate_active_view();

    let changed = frame(&mut workbench, vec![]);
    assert_eq!(apply_tint(&changed), Some(warning));
    let root = click(&mut workbench, &changed, "Main circuit");
    assert!(workbench.definition_tabs.active().is_none());
    assert!(label(&root, "View 2").is_none());
    let changed = click(&mut workbench, &root, "Leaf *");
    assert_eq!(workbench.innermost_editor().active_tab(), 1);
    assert!(label(&changed, "View 2").is_some());
    assert!((label(&changed, "Apply").unwrap().y - file.y).abs() < 2.0);
    assert!(label(&changed, "Unapplied changes").unwrap().y > 784.0);
    let confirm = click(&mut workbench, &changed, "Close");
    assert!(label(&confirm, "Discard the changes?").is_some());
    assert!(label(&confirm, "Discard changes").is_some());
    let changed = click(&mut workbench, &confirm, "Keep editing");
    assert!(workbench.innermost_editor().dirty());
    let saved = click(&mut workbench, &changed, "Apply");
    assert_eq!(apply_tint(&saved), Some(disabled));
    assert!(label(&saved, "No changes").is_some());
    click(&mut workbench, &saved, "Close");
    let parent = workbench.innermost_editor();
    assert_eq!(parent.title, middle.path.to_string_lossy());
    for part in &parent.circuit().nodes[2..] {
        assert_eq!(
            part.module.as_ref().unwrap().circuit.nodes[0].label,
            "Changed level"
        );
    }
}

#[test]
fn saving_a_linked_subcircuit_group_updates_its_file_and_open_instances() {
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("Linked.logicraft");
    let base = source("Base", Vec::new()).circuit.clone();
    base.save(&path).unwrap();
    let linked = Arc::new(Module::from_circuit(path.clone(), base).unwrap());
    let ctx = Context::default();
    let mut workbench = Workbench::headless(&ctx, None);
    workbench.load(
        Circuit {
            nodes: vec![
                component(linked.clone(), Point(0, 0)),
                component(linked, Point(0, 200)),
            ],
            ..Circuit::default()
        },
        "Main document".into(),
        None,
    );
    workbench.open_subcircuit_tab(0, &ctx);
    let draft = workbench.innermost_editor();
    assert_eq!(draft.path.as_ref(), Some(&path));
    draft.edit(|circuit| {
        circuit.nodes.push(Node::new(Kind::Note, Point(0, 240), "Linked note"));
    });
    assert!(workbench.save_definition_tab(DefinitionSave::Current).unwrap());
    assert!(workbench.definition_tabs.active().is_some());
    assert!(!workbench.innermost_editor().dirty());
    let saved = crate::import::open(&path).unwrap().circuit;
    for instance in &workbench.circuit().nodes {
        let module = instance.module.as_ref().unwrap();
        assert!(!module.embedded);
        assert_eq!(module.circuit, saved);
    }
}

#[test]
fn undoing_extraction_closes_obsolete_views_and_preserves_only_unapplied_drafts() {
    for dirty in [false, true] {
        let ctx = Context::default();
        let mut workbench = Workbench::headless(&ctx, None);
        let original = Circuit::half_adder();
        workbench.load(original.clone(), "Main circuit".into(), None);
        let selection = Region {
            nodes: vec![2, 3],
            wires: Vec::new(),
        };
        let extraction = Extraction::prepare(workbench.circuit(), &selection).unwrap();
        let names = extraction.names();
        let (circuit, block) = extraction.finish("Adder block", &names).unwrap();
        workbench.publish_extraction(circuit, block);
        let target = workbench.embedded_module("Adder block").unwrap();
        workbench.inspect_module_tab(block);
        workbench.open_definition_editor(&ctx, target.clone()).unwrap();
        if dirty {
            workbench.innermost_editor().edit(|circuit| {
                circuit.nodes[0].label = "Unapplied edit".into();
            });
        }
        workbench.activate_workspace_group(&[]);
        workbench.switch_tab(0);
        workbench.change_tool(Tool::Place(Kind::Subcircuit));
        workbench.placing_module = Some(target);
        workbench.undo(false);

        assert_eq!(*workbench.circuit(), original);
        assert!(workbench.embedded_modules().is_empty());
        assert!(workbench.placing_module.is_none());
        assert_eq!(workbench.tab_count(), 1);
        assert_eq!(workbench.definition_tabs.iter().len(), usize::from(dirty));
        if let Some(recovered) = workbench.definition_tabs.iter().next() {
            assert!(!recovered.editor.editing_definition);
            assert_eq!(recovered.editor.title, "Adder block (draft copy)");
            assert_eq!(recovered.editor.circuit().nodes[0].label, "Unapplied edit");
        }

        workbench.undo(true);
        assert!(workbench.embedded_module("Adder block").is_ok());
        assert_eq!(workbench.definition_tabs.iter().len(), usize::from(dirty));
    }
}

#[test]
fn removing_an_earlier_workspace_group_keeps_the_active_copy_selected() {
    let ctx = Context::default();
    let mut workbench = Workbench::headless(&ctx, None);
    workbench.load(Circuit::half_adder(), "Main circuit".into(), None);
    let selection = Region {
        nodes: vec![2, 3],
        wires: Vec::new(),
    };
    let extraction = Extraction::prepare(workbench.circuit(), &selection).unwrap();
    let names = extraction.names();
    let (circuit, block) = extraction.finish("Adder block", &names).unwrap();
    workbench.publish_extraction(circuit, block);
    let target = workbench.embedded_module("Adder block").unwrap();
    workbench.open_definition_editor(&ctx, target.clone()).unwrap();
    workbench.open_definition_copy(&ctx, &target);

    workbench.undo(false);

    assert_eq!(workbench.definition_tabs.iter().len(), 1);
    assert_eq!(workbench.innermost_editor().title, "Adder block copy");
}

#[test]
fn undoing_a_definition_edit_refreshes_its_open_clean_group() {
    let (root, [leaf, _, _]) = nested_document();
    let original_label = leaf.circuit.nodes[0].label.clone();
    let ctx = Context::default();
    let mut workbench = Workbench::headless(&ctx, None);
    workbench.load(root, "Main circuit".into(), None);
    workbench.open_definition_editor(&ctx, leaf).unwrap();
    let editor = workbench.innermost_editor();
    editor.duplicate_active_view();
    editor.edit(|circuit| circuit.nodes[0].label = "Renamed input".into());
    assert!(workbench.save_definition_tab(DefinitionSave::Current).unwrap());
    workbench.activate_workspace_group(&[]);

    for (redo, label) in [(false, original_label.as_str()), (true, "Renamed input")] {
        workbench.undo(redo);
        assert_eq!(workbench.definition_tabs.iter().len(), 1);
        let group = workbench.definition_tabs.iter().next().unwrap();
        assert_eq!(group.editor.tab_count(), 2);
        assert_eq!(group.editor.circuit().nodes[0].label, label);
        assert!(!group.editor.dirty());
    }
}

#[test]
fn definition_usage_counts_nested_instances_and_removes_only_unused_definitions() {
    let (root, [leaf, mid, spare]) = nested_document();
    let ctx = Context::default();
    let mut workbench = Workbench::headless(&ctx, None);
    workbench.load(root.clone(), "Top".into(), None);
    let usage = |workbench: &Workbench, module: &Arc<Module>| {
        workbench
            .definition_usage()
            .into_iter()
            .find(|usage| Arc::ptr_eq(&usage.module, module))
            .map(|usage| (usage.instances, usage.removable))
    };
    assert_eq!(usage(&workbench, &mid), Some((2, false)));
    assert_eq!(usage(&workbench, &leaf), Some((4, false)));
    assert_eq!(usage(&workbench, &spare), Some((0, true)));
    for module in [&leaf, &mid, &spare] {
        assert_eq!(
            usage(&workbench, module).unwrap().0,
            workbench.definition_instances(module)
        );
    }

    assert!(workbench.remove_unused_definition(&mid).is_err());
    assert_eq!(*workbench.circuit(), root);
    workbench.remove_unused_definition(&spare).unwrap();
    assert_eq!(usage(&workbench, &spare), None);
    workbench.undo(false);
    assert_eq!(*workbench.circuit(), root);

    // A definition placed only inside an unplaced one has no instances,
    // and stays while that definition holds it.
    let inner = source("Inner", Vec::new());
    let holder = source("Holder", vec![component(inner.clone(), Point(0, 200))]);
    let mut held = root;
    held.subcircuits.extend([inner.clone(), holder.clone()]);
    workbench.load(held, "Top".into(), None);
    assert_eq!(usage(&workbench, &inner), Some((0, false)));
    assert_eq!(usage(&workbench, &holder), Some((0, true)));
    let error = workbench.remove_unused_definition(&inner).unwrap_err();
    assert!(error.contains("Another definition"), "{error}");
}

/// Sum and carry of a circuit with inputs A, B and Cin, for each of the
/// eight input rows.
fn adder_rows(circuit: &Circuit) -> Vec<[Signal; 2]> {
    let index = |label: &str| {
        circuit
            .nodes
            .iter()
            .position(|node| node.label == label)
            .unwrap_or_else(|| panic!("no {label}"))
    };
    let mut sim = Simulator::with_kernel(circuit, Kernel::Planned);
    (0..8u64)
        .map(|row| {
            for (bit, label) in ["A", "B", "Cin"].into_iter().enumerate() {
                sim.set_source(index(label), Signal::Bits(row >> bit & 1, 1));
            }
            sim.settle();
            ["Sum", "Cout"].map(|label| sim.read_node(index(label), &circuit.nodes[index(label)]))
        })
        .collect()
}

fn tunnels(circuit: &Circuit) -> usize {
    circuit
        .nodes
        .iter()
        .filter(|node| node.kind == Kind::Tunnel)
        .count()
}

#[test]
fn extraction_inside_an_extracted_definition_keeps_the_truth_table() {
    let mut nodes = vec![
        Node::new(Kind::Input, Point(-300, 0), "A"),
        Node::new(Kind::Input, Point(-300, 100), "B"),
        Node::new(Kind::Input, Point(-300, 300), "Cin"),
        Node::new(Kind::Xor, Point(-100, 0), "X1"),
        Node::new(Kind::And, Point(-100, 160), "A1"),
        Node::new(Kind::Xor, Point(100, 20), "X2"),
        Node::new(Kind::And, Point(100, 260), "A2"),
        Node::new(Kind::Or, Point(300, 180), "O1"),
    ];
    nodes.extend([
        Node::new(Kind::Output, Point(500, 40), "Sum"),
        Node::new(Kind::Output, Point(500, 200), "Cout"),
    ]);
    let wires: Vec<_> = [
        [-300, 0, -200, 0],
        [-200, 0, -100, 0],
        [-200, 0, -200, 160],
        [-200, 160, -100, 160],
        [-300, 100, -160, 100],
        [-160, 100, -160, 40],
        [-160, 40, -100, 40],
        [-160, 100, -160, 200],
        [-160, 200, -100, 200],
        [-40, 20, 40, 20],
        [40, 20, 100, 20],
        [40, 20, 40, 260],
        [40, 260, 100, 260],
        [-300, 300, 0, 300],
        [0, 300, 100, 300],
        [0, 300, 0, 60],
        [0, 60, 100, 60],
        [160, 40, 500, 40],
        [-40, 180, 300, 180],
        [160, 280, 240, 280],
        [240, 280, 240, 220],
        [240, 220, 300, 220],
        [360, 200, 500, 200],
    ]
    .into_iter()
    .map(|[x1, y1, x2, y2]| Wire(Point(x1, y1), Point(x2, y2)))
    .collect();
    let inside = |wire: &Wire| (-100..=360).contains(&wire.0.0) && (-100..=360).contains(&wire.1.0);
    let selected = Region {
        nodes: (3..8).collect(),
        wires: (0..wires.len()).filter(|&i| inside(&wires[i])).collect(),
    };
    let original = Circuit {
        nodes,
        wires,
        ..Default::default()
    };
    let expected = adder_rows(&original);
    let bit = |value| Signal::Bits(value, 1);
    assert_eq!(expected[3], [bit(0), bit(1)]);
    assert_eq!(expected[7], [bit(1), bit(1)]);

    // Both extractions run through the editor, as the window and MCP do.
    let ctx = Context::default();
    let mut workbench = Workbench::headless(&ctx, None);
    workbench.load(original, "Top".into(), None);
    let draft = Extraction::prepare(workbench.circuit(), &selected).unwrap();
    let names = draft.names();
    let (parent, block) = draft.finish("Full adder", &names).unwrap();
    workbench.publish_extraction(parent, block);
    assert_eq!(adder_rows(workbench.circuit()), expected);
    // Extraction leaves the terminals of the parent where they were, so
    // they may stand off the axis of the block pins they now join.
    let found: Vec<_> = lint::lint(workbench.circuit())
        .into_iter()
        .filter(|finding| finding.rule != lint::Rule::TerminalOffAxis)
        .collect();
    assert_eq!(found, []);
    assert_eq!(tunnels(workbench.circuit()), 0);

    // The half adder is extracted without its wires, as a selection of
    // two components gives it. Its two outputs are adjacent block pins.
    let definition = workbench.circuit().nodes[block].module.clone().unwrap();
    workbench.open_definition_editor(&ctx, definition).unwrap();
    let editor = &mut workbench.definition_tabs.active_mut().unwrap().editor;
    assert_eq!(adder_rows(editor.circuit()), expected);
    let half = Region {
        nodes: ["X1", "A1"]
            .map(|label| {
                editor
                    .circuit()
                    .nodes
                    .iter()
                    .position(|node| node.label == label)
                    .unwrap()
            })
            .to_vec(),
        wires: Vec::new(),
    };
    let draft = Extraction::prepare(editor.circuit(), &half).unwrap();
    let names = draft.names();
    let (nested, index) = draft.finish("Half adder", &names).unwrap();
    assert_eq!(lint::lint(editor.circuit()), []);
    assert_eq!(tunnels(editor.circuit()), 0);
    editor.publish_extraction(nested, index);
    assert_eq!(adder_rows(editor.circuit()), expected);
    assert_eq!(lint::lint(editor.circuit()), []);
    let half = editor.circuit().nodes[index].module.as_ref().unwrap();
    assert_eq!(lint::lint(&half.circuit), []);
    workbench.close_definition_editor(true).unwrap();
    assert_eq!(adder_rows(workbench.circuit()), expected);
}

#[test]
fn extraction_spaces_terminals_on_one_side_by_the_terminal_pitch() {
    let gate = Node::new(Kind::And, Point(0, 0), "Gate");
    let pins: Vec<_> = gate.positioned_pins().map(|(_, at)| at).collect();
    let original = Circuit {
        wires: vec![
            Wire(Point(-200, pins[0].1), pins[0]),
            Wire(Point(-200, pins[1].1), pins[1]),
            Wire(pins[2], Point(200, pins[2].1)),
        ],
        nodes: vec![
            Node::new(Kind::Input, Point(-200, pins[0].1), "A"),
            Node::new(Kind::Input, Point(-200, pins[1].1), "B"),
            Node::new(Kind::Output, Point(200, pins[2].1), "Y"),
            gate,
        ],
        ..Default::default()
    };
    let selected = Region {
        nodes: vec![3],
        wires: Vec::new(),
    };
    let draft = Extraction::prepare(&original, &selected).unwrap();
    let names = draft.names();
    assert_eq!(names, ["A", "B", "Y"]);
    let (extracted, block) = draft.finish("Gate", &names).unwrap();
    let definition = extracted.nodes[block].module.as_ref().unwrap();
    let at = |name: &str| {
        let port = definition.ports.iter().find(|port| port.name == name);
        definition.circuit.nodes[port.unwrap().node].pos
    };
    assert_eq!(at("A").0, at("B").0);
    assert_eq!((at("A").1 - at("B").1).abs(), (3 * GRID));
}

#[test]
fn a_nested_definition_edit_reaches_instances_outside_its_parent_definition() {
    let (mut root, [leaf, mid, _]) = nested_document();
    // One more `Leaf`, placed in the circuit and not inside `Mid`.
    root.nodes.push(component(leaf.clone(), Point(400, 0)));
    let ctx = Context::default();
    let mut workbench = Workbench::headless(&ctx, None);
    workbench.load(root.clone(), "Top".into(), None);
    workbench.open_definition_editor(&ctx, mid).unwrap();
    let mid_editor = &mut workbench.definition_tabs.active_mut().unwrap().editor;
    mid_editor
        .open_definition_editor(&ctx, leaf.clone())
        .unwrap();
    let leaf_editor = &mut mid_editor.definition_tabs.active_mut().unwrap().editor;
    let mut value = leaf_editor.circuit().nodes[0].clone();
    value.initial = 9;
    leaf_editor.edit_node(0, value);
    // The first apply closes the innermost edit, the second its parent.
    workbench.close_definition_editor(true).unwrap();
    workbench.close_definition_editor(true).unwrap();
    assert!(workbench.definition_tabs.active().is_none());

    let direct = workbench.circuit().nodes[2].module.as_ref().unwrap();
    assert!(!Arc::ptr_eq(direct, &leaf));
    assert_eq!(direct.circuit.nodes[0].initial, 9);
    let revised_mid = workbench.circuit().nodes[0].module.as_ref().unwrap();
    let inside = revised_mid.circuit.nodes[2].module.as_ref().unwrap();
    assert!(Arc::ptr_eq(direct, inside));
    assert_eq!(workbench.definition_instances(direct), 5);
    workbench.undo(false);
    assert_eq!(*workbench.circuit(), root);
}

#[test]
fn nested_apply_preserves_the_identity_of_a_shared_intermediate_definition() {
    let leaf = source("Leaf", Vec::new());
    let bridge = source("Bridge", vec![component(leaf.clone(), Point(0, 200))]);
    let mid = source("Mid", vec![component(bridge.clone(), Point(0, 200))]);
    let root = Circuit {
        nodes: vec![
            component(mid.clone(), Point(0, 0)),
            component(bridge.clone(), Point(0, 200)),
        ],
        ..Default::default()
    };
    let ctx = Context::default();
    let mut workbench = Workbench::headless(&ctx, None);
    workbench.load(root.clone(), "Top".into(), None);
    workbench.open_definition_editor(&ctx, mid).unwrap();
    let draft = &mut workbench.definition_tabs.active_mut().unwrap().editor;
    draft.open_definition_editor(&ctx, leaf).unwrap();
    let leaf_editor = &mut draft.definition_tabs.active_mut().unwrap().editor;
    let mut value = leaf_editor.circuit().nodes[0].clone();
    value.initial = 9;
    leaf_editor.edit_node(0, value);
    workbench.close_definition_editor(true).unwrap();
    workbench.close_definition_editor(true).unwrap();

    let check_sharing = |circuit: &Circuit| {
        let direct = circuit.nodes[1].module.as_ref().unwrap();
        let mid = circuit.nodes[0].module.as_ref().unwrap();
        let inside = mid.circuit.nodes[2].module.as_ref().unwrap();
        assert!(Arc::ptr_eq(direct, inside), "Bridge was rebuilt twice");
        let leaf = direct.circuit.nodes[2].module.as_ref().unwrap();
        assert_eq!(leaf.circuit.nodes[0].initial, 9);
    };
    check_sharing(workbench.circuit());
    check_sharing(&Circuit::from_json(&workbench.circuit().to_json()).unwrap());
    workbench.undo(false);
    assert_eq!(*workbench.circuit(), root);
    workbench.undo(true);
    check_sharing(workbench.circuit());
}

#[test]
fn nested_apply_propagates_the_revision_still_present_in_the_draft() {
    for (undo_latest, expected) in [(false, 14), (true, 9)] {
        let (mut root, [leaf, mid, _]) = nested_document();
        root.nodes.push(component(leaf, Point(400, 0)));
        let ctx = Context::default();
        let mut workbench = Workbench::headless(&ctx, None);
        workbench.load(root, "Top".into(), None);
        workbench.open_definition_editor(&ctx, mid).unwrap();
        let draft = &mut workbench.definition_tabs.active_mut().unwrap().editor;
        for initial in [9, 14] {
            let current = draft.circuit().nodes[2].module.as_ref().unwrap().clone();
            draft.open_definition_editor(&ctx, current).unwrap();
            let editor = &mut draft.definition_tabs.active_mut().unwrap().editor;
            let mut value = editor.circuit().nodes[0].clone();
            value.initial = initial;
            editor.edit_node(0, value);
            draft.close_definition_editor(true).unwrap();
        }
        if undo_latest {
            draft.undo(false);
        }
        workbench.close_definition_editor(true).unwrap();

        let direct = workbench.circuit().nodes[2].module.as_ref().unwrap();
        let mid = workbench.circuit().nodes[0].module.as_ref().unwrap();
        let inside = mid.circuit.nodes[2].module.as_ref().unwrap();
        assert!(Arc::ptr_eq(direct, inside));
        assert_eq!(direct.circuit.nodes[0].initial, expected);
    }
}

#[test]
fn a_nested_revision_undone_in_its_parent_edit_stays_out_of_the_document() {
    let (mut root, [leaf, mid, _]) = nested_document();
    root.nodes.push(component(leaf.clone(), Point(400, 0)));
    let ctx = Context::default();
    let mut workbench = Workbench::headless(&ctx, None);
    workbench.load(root, "Top".into(), None);
    workbench.open_definition_editor(&ctx, mid).unwrap();
    let mid_editor = &mut workbench.definition_tabs.active_mut().unwrap().editor;
    mid_editor
        .open_definition_editor(&ctx, leaf.clone())
        .unwrap();
    let leaf_editor = &mut mid_editor.definition_tabs.active_mut().unwrap().editor;
    let mut value = leaf_editor.circuit().nodes[0].clone();
    value.initial = 9;
    leaf_editor.edit_node(0, value);
    workbench.close_definition_editor(true).unwrap();
    let mid_editor = &mut workbench.definition_tabs.active_mut().unwrap().editor;
    mid_editor.undo(false);
    // A different change keeps the parent edit dirty.
    let mut pin = mid_editor.circuit().nodes[1].clone();
    pin.label = "Renamed".into();
    mid_editor.edit_node(1, pin);
    workbench.close_definition_editor(true).unwrap();
    assert!(Arc::ptr_eq(
        workbench.circuit().nodes[2].module.as_ref().unwrap(),
        &leaf
    ));
}

#[test]
fn a_nested_live_view_names_its_path_and_returns_to_its_parent() {
    let (root, _) = nested_document();
    let ctx = Context::default();
    let mut workbench = Workbench::headless(&ctx, None);
    workbench.load(root, "Top".into(), None);
    assert!(workbench.module_view_trail().is_empty());
    assert_eq!(workbench.parent_view(), None);

    workbench.inspect_module_tab(1);
    // The two leaf blocks follow the constant and the output of `Mid`.
    workbench.inspect_module_tab(3);
    assert_eq!(workbench.module_view_trail(), ["Mid", "Leaf"]);
    assert_eq!(workbench.parent_view(), Some(1));

    workbench.show_in_parent();
    assert_eq!(workbench.active_tab(), 1);
    assert!(matches!(workbench.selected, Some(Selected::Node(3))));
    assert_eq!(workbench.module_view_trail(), ["Mid"]);
    workbench.show_in_parent();
    assert_eq!(workbench.active_tab(), 0);
    assert!(matches!(workbench.selected, Some(Selected::Node(1))));
}

fn extraction_test_dialog(ctx: &Context) -> Workbench {
    let mut workbench = Workbench::headless(ctx, None);
    workbench.load(
        Circuit {
            nodes: vec![
                Node::new(Kind::Not, Point(0, 0), "Inverter"),
                Node::new(Kind::Not, Point(140, 0), "Second inverter"),
            ],
            ..Default::default()
        },
        "Top".into(),
        None,
    );
    workbench.select_region(Region {
        nodes: vec![0, 1],
        wires: vec![],
    });
    workbench.start_extraction();
    workbench
}

#[test]
fn create_subcircuit_is_only_offered_for_eligible_selections_in_the_menu() {
    let ctx = Context::default();
    let mut workbench = Workbench::headless(&ctx, None);
    workbench.load(Circuit::half_adder(), "Top".into(), None);
    for (nodes, wires, expected) in [
        (vec![], vec![0, 1], false),
        (vec![2], vec![], false),
        (vec![2], vec![0, 1], false),
        (vec![2, 3], vec![], true),
    ] {
        workbench.select_region(Region { nodes, wires });
        let mut frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(260.0, 650.0),
                )),
                ..Default::default()
            },
            |ui| workbench.inspector(ui),
        );
        frame.textures_delta.clear();
        assert!(
            !frame.shapes.iter().any(|entry| matches!(
                &entry.shape,
                egui::Shape::Text(text) if text.galley.text() == "Create subcircuit…"
            ))
        );
        assert_eq!(workbench.can_extract_selection(), expected);
        workbench.start_extraction();
        assert_eq!(workbench.extraction.take().is_some(), expected);
    }
}

#[test]
fn extraction_dialog_ime_commit_can_share_a_frame_with_return() {
    use super::super::tests::{dialog_frame, dialog_key};

    let ctx = Context::default();
    let mut workbench = extraction_test_dialog(&ctx);
    let mut frame = |events| {
        let _ = dialog_frame(&ctx, events, || workbench.extraction_dialog(&ctx));
        workbench
            .extraction
            .as_ref()
            .map(|dialog| dialog.name.clone())
    };
    assert!(frame(vec![]).is_some());
    let _ = frame(vec![egui::Event::Ime(egui::ImeEvent::Preedit {
        text: "へんかん".into(),
        active_range_chars: None,
    })]);
    let enter = || dialog_key(Key::Enter, egui::Modifiers::NONE);
    assert!(
        frame(enter().into()).is_some(),
        "the composition is still active"
    );
    let [press, release] = enter();
    let commit = vec![
        egui::Event::Ime(egui::ImeEvent::Commit("変換".into())),
        press.clone(),
    ];
    let name = frame(commit).expect("committing IME text must leave the dialog open");
    assert!(name.contains("変換"), "{name:?}");
    assert_eq!(
        frame(vec![press, release]).as_deref(),
        Some(name.as_str()),
        "a held Return must not submit after composition"
    );
    assert!(frame(enter().into()).is_none());
    assert_eq!(workbench.circuit().nodes[0].kind, Kind::Subcircuit);
    assert!(
        workbench.circuit().nodes[0]
            .module
            .as_ref()
            .unwrap()
            .path
            .to_string_lossy()
            .contains("変換")
    );
}

#[test]
fn extraction_dialog_return_activates_the_focused_cancel_button() {
    use super::super::tests::{dialog_frame, dialog_key};

    let ctx = Context::default();
    let mut workbench = extraction_test_dialog(&ctx);
    let original = workbench.circuit().clone();
    let mut frame = |events| dialog_frame(&ctx, events, || workbench.extraction_dialog(&ctx));
    let _ = frame(vec![]);
    let output = frame(vec![]);
    let cancel = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Cancel" => {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        })
        .expect("the Cancel button is rendered");
    for _ in 0..5 {
        let focused = ctx.memory(|memory| memory.focused());
        if focused
            .and_then(|id| ctx.read_response(id))
            .is_some_and(|response| response.rect.contains(cancel))
        {
            let _ = frame(dialog_key(Key::Enter, egui::Modifiers::NONE).into());
            assert!(workbench.extraction.is_none());
            assert_eq!(*workbench.circuit(), original);
            return;
        }
        let _ = frame(dialog_key(Key::Tab, egui::Modifiers::NONE).into());
    }
    panic!("Tab did not focus Cancel");
}

#[test]
fn the_extraction_dialog_proposes_a_free_name_and_reports_unusable_names() {
    let mut taken = Module::from_circuit(
        "Subcircuit".into(),
        Circuit {
            nodes: vec![Node::new(Kind::Output, Point(0, 0), "Q")],
            ..Default::default()
        },
    )
    .unwrap();
    taken.embedded = true;
    let inverter = Node::new(Kind::Not, Point(20, 0), "Invert");
    let second = Node::new(Kind::Not, Point(120, 0), "Invert again");
    let [input, internal_output] = inverter
        .positioned_pins()
        .map(|(_, at)| at)
        .collect::<Vec<_>>()[..]
    else {
        panic!("expected two inverter pins");
    };
    let [internal_input, output] = second
        .positioned_pins()
        .map(|(_, at)| at)
        .collect::<Vec<_>>()[..]
    else {
        panic!("expected two inverter pins");
    };
    let root = Circuit {
        nodes: vec![
            Node::new(Kind::Input, Point(-140, 0), "A"),
            Node::new(Kind::Output, Point(300, 0), "Y"),
            inverter,
            second,
        ],
        wires: vec![
            Wire(Point(-140, 0), input),
            Wire(internal_output, internal_input),
            Wire(output, Point(300, 0)),
        ],
        subcircuits: vec![Arc::new(taken)],
        ..Default::default()
    };
    let ctx = Context::default();
    let mut workbench = Workbench::headless(&ctx, None);
    workbench.load(root, "Top".into(), None);
    workbench.select_region(Region {
        nodes: vec![2, 3],
        wires: vec![1],
    });
    workbench.start_extraction();
    let dialog = workbench.extraction.as_mut().unwrap();
    assert_eq!(dialog.name, "Subcircuit 2");
    assert_eq!((dialog.components, dialog.wires), (2, 1));
    assert_eq!(dialog.names, ["A", "Y"]);
    assert_eq!(dialog.issue(), None);

    dialog.names[1] = " A ".into();
    assert!(dialog.issue().unwrap().contains("Two pins are named A"));
    dialog.names[1] = " ".into();
    assert_eq!(dialog.issue().as_deref(), Some("Name every pin."));
    dialog.names[1] = "Y".into();
    for name in ["", "a/b", "a\\b"] {
        dialog.name = name.into();
        assert!(dialog.issue().is_some(), "{name:?}");
    }
}
