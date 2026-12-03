//! Right-click actions and the viewport state captured when their menu opens.
use crate::widgets::menus;
use crate::workbench::{
    AnalogTraceTarget, Analysis, Circuit, Command, Point, Pos2, Region, Response, Selected,
    TimingView, Tool, Ui, View, Workbench, egui,
    arrange::{Arrangement, Axis, attach_tunnels},
};

#[derive(Clone, Default)]
struct CanvasMenu {
    trace: Option<(Point, String)>,
    paste_at: Option<Pos2>,
}

impl Workbench {
    pub(super) fn show_canvas_menu(
        &mut self,
        ui: &mut Ui,
        response: &Response,
        view: &View,
        editable: bool,
    ) {
        if self.tool != Tool::Select {
            return;
        }
        let menu_id = response.id.with("canvas menu");
        if response.secondary_clicked()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let trace = self
                .pin_at_pointer(view, pointer)
                .map(|(index, pin, point)| {
                    let node = &self.visible_circuit().nodes[index];
                    (
                        point,
                        format!("{} {}", node.display_label(), node.pin_name(&pin)),
                    )
                })
                .or_else(|| {
                    self.hit_wire(view, pointer).map(|index| {
                        let point = self.visible_circuit().wires[index].0;
                        (point, format!("Wire {},{}", point.0, point.1))
                    })
                });
            let at = view.world(pointer);
            let paste_at = (editable && self.clipboard_paste(at).is_ok()).then_some(at);
            ui.data_mut(|data| data.insert_temp(menu_id, CanvasMenu { trace, paste_at }));
        }
        menus::Menu::default().context(response, |ui| {
            let menu = ui
                .data(|data| data.get_temp::<CanvasMenu>(menu_id))
                .unwrap_or_default();
            self.canvas_context_menu(ui, menu);
        });
    }

    // Reads and validates a clipboard fragment only when the menu opens or Paste is clicked.
    fn clipboard_paste(&self, at: Pos2) -> Result<(Circuit, Point), String> {
        let text = self
            .read_clipboard
            .as_ref()
            .and_then(|read| read())
            .filter(|text| !text.is_empty())
            .ok_or("The clipboard does not contain a circuit selection.")?;
        self.prepare_paste(&text, Some(at))
    }

    fn arrange_selection(&mut self, action: Arrangement, tunnels: bool) {
        let nodes = self.selection().nodes;
        let mut groups = if tunnels { vec![nodes] } else {
            nodes.into_iter().map(|id| vec![id]).collect()
        };
        if tunnels { attach_tunnels(self.circuit(), &mut groups); }
        match self.plan_arrangement(&groups, action) {
            Ok(draft) => {
                if let Err(error) = self.apply_arrangement(draft, None) {
                    self.notice = Some(error.into());
                }
            }
            Err(error) => self.notice = Some(error.message),
        }
    }

    fn canvas_context_menu(&mut self, ui: &mut Ui, menu: CanvasMenu) {
        let editable = self.module_view().is_none();
        let analog = self.visible_circuit().analog.is_some();
        let has_components = !self.visible_circuit().nodes.is_empty();
        let has_items = has_components || !self.visible_circuit().wires.is_empty();
        let has_selection = self.has_selection();
        let can_edit_selection = editable && has_selection;
        let show_trace = menu.trace.is_some();
        if let Some((point, label)) = menu.trace {
            if analog && menus::action(ui, "Plot voltage in scope", true) {
                self.trace_analog(AnalogTraceTarget::Voltage(point), label);
            } else if !analog && menus::action(ui, "Add to timing view", true) {
                let (instance, label) = if let Some(view) = self.module_view() {
                    (
                        view.path.clone(),
                        format!("{} {:?} · {label}", self.active_view_label(), view.path),
                    )
                } else {
                    (Vec::new(), label)
                };
                self.timing_view = TimingView::default();
                self.set_analysis_mode(Some(Analysis::Timing));
                self.command(Command::TraceNet {
                    instance,
                    point,
                    label,
                });
            }
        }
        let show_module = if let Some(Selected::Node(index)) = self.selected {
            self.module_context_actions(ui, index, editable)
        } else {
            false
        };
        let show_create = editable && !analog && self.region.nodes.len() >= 2;
        if show_create && menus::action(ui, "Create subcircuit…", self.can_extract_selection()) {
            self.start_extraction();
        }
        if show_trace || show_module || show_create {
            ui.separator();
        }

        if editable && !analog && !self.selection().nodes.is_empty() {
            ui.menu_button("Arrange", |ui| {
                let nodes = self.selection().nodes;
                let anchor = nodes[0];
                for (label, axis) in [("Horizontal", Axis::Horizontal), ("Vertical", Axis::Vertical)] {
                    if menus::action(ui, format!("Align {label}"), nodes.len() >= 2) {
                        self.arrange_selection(Arrangement::Align { axis, anchor }, false);
                    }
                    if menus::action(ui, format!("Distribute {label}"), nodes.len() >= 3) {
                        self.arrange_selection(Arrangement::Distribute(axis, false), false);
                    }
                    if menus::action(ui, format!("Equal {label} Gaps"), nodes.len() >= 3) {
                        self.arrange_selection(Arrangement::Distribute(axis, true), false);
                    }
                }
                ui.separator();
                for (label, delta) in [
                    ("Move Left with Tunnels", Point(-crate::circuit::GRID,0)),
                    ("Move Right with Tunnels", Point(crate::circuit::GRID,0)),
                    ("Move Up with Tunnels", Point(0,-crate::circuit::GRID)),
                    ("Move Down with Tunnels", Point(0,crate::circuit::GRID)),
                ] {
                    if menus::action(ui, label, true) {
                        self.arrange_selection(Arrangement::Move(delta), true);
                    }
                }
            });
        }
        if menus::action(ui, "Copy", has_selection) {
            self.copy_selection(ui.ctx());
        }
        if menus::action(ui, "Cut", can_edit_selection) {
            self.cut_selection(ui.ctx());
        }
        if menus::action(ui, "Rotate", can_edit_selection) {
            self.rotate(false);
        }
        if menus::action(ui, "Duplicate", can_edit_selection) {
            self.duplicate_selection();
        }
        if menus::action(ui, "Delete", can_edit_selection) {
            self.delete();
        }
        let paste = ui
            .add_enabled(
                editable && menu.paste_at.is_some(),
                egui::Button::new("Paste"),
            )
            .on_disabled_hover_text("Copy components or wires from a circuit of the same type.");
        if menus::close_on_click(ui, paste)
            && let Some(at) = menu.paste_at
        {
            // Check again in case another app changed the clipboard while the menu was open.
            match self.clipboard_paste(at) {
                Ok((fragment, delta)) => self.insert_region(fragment, delta),
                Err(error) => self.notice = Some(error),
            }
        }
        if menus::action(ui, "Select all", has_items) {
            self.select_region(Region::all(self.visible_circuit()));
        }

        ui.separator();
        if menus::action(ui, "Find component…", has_components) {
            self.open_finder();
        }
        if !self.panels.map && menus::action(ui, "Show navigation map", true) {
            self.panels.map = true;
        }
        if !self.panels.controls && menus::action(ui, "Show canvas controls", true) {
            self.panels.controls = true;
        }
        if menus::action(ui, "Fit to circuit", has_items) {
            self.fit = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Context;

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
            assert!(
                text_alpha(&empty, name).unwrap() < 255,
                "{name} should be dimmed"
            );
        }
        assert_eq!(text_alpha(&empty, "Select all"), Some(255));
        assert_eq!(text_alpha(&empty, "Arrange"), None);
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
        assert!(text_alpha(&multiple, "Arrange").is_some());
        assert_eq!(separators(&multiple), 2);
    }
}
