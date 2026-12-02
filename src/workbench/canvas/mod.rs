//! Schematic canvas input, rendering and navigation.
pub(super) mod region;

use super::{
    Align2, AnalogPart, AnalogTraceTarget, Analysis, Arc, BG, BLUE, BORDER, ButtonMode, Circuit,
    Color32, Command, Context, DIM, GRID, HashMap, HashSet, HeldControl, Icon, KeyboardMode,
    KeypadMode, Kind, MINT, MINT_BG, MUTED, Module, Node, ORANGE, Painter, Point, PointerButton,
    Pos2, RECTANGLE_SIZE, RED, Rect, Region, RichText, SURFACE, Scene, Selected, Sense, Signal,
    Stroke, StrokeKind, TEXT, TOP, TimingView, Tool, Transform, Ui, Vec2, View, Workbench,
    analog_ui, egui, fast_clock, icon, keycapture, label, mono, paint, pos2, section, signal_color,
    subcircuit, text, toggling_label, vec2, world_pos,
};
use region::Motion;
use std::sync::Weak;

#[derive(Clone, Default)]
struct CanvasMenu {
    trace: Option<(Point, String)>,
    paste_at: Option<Pos2>,
}

#[derive(Default)]
pub(super) struct Gestures {
    drag: Option<Drag>,
    marquee: Option<Marquee>,
    rectangle_resize: Option<RectangleResize>,
}

impl Gestures {
    pub(super) fn cancel_resize(&mut self) {
        self.rectangle_resize = None;
    }
}

struct Drag {
    press: Pos2,
    single_node: Option<usize>,
    region: Region,
    motion: Option<Motion>,
    delta: Point,
}

struct Marquee {
    start: Pos2,
    end: Pos2,
    extend: bool,
}

struct RectangleResize {
    index: usize,
    corner: [bool; 2],
    press: Pos2,
    delta: Point,
}

pub(super) struct MatrixTexture {
    pixels: Weak<Vec<u32>>,
    handle: egui::TextureHandle,
}

pub(super) const DEFAULT_ZOOM: f32 = 1.25;
const MIN_ZOOM: f32 = 0.10;
const MAX_FIT_ZOOM: f32 = 1.45;
const MAX_MANUAL_ZOOM: f32 = 4.0;
const FIT_PADDING: Vec2 = vec2(108.0, 112.0);
const FIT_VERTICAL_OFFSET: f32 = 12.0;

const RECTANGLE_CORNERS: [[bool; 2]; 4] =
    [[false, false], [true, false], [false, true], [true, true]];

fn rectangle_corner(node: &Node, [right, bottom]: [bool; 2]) -> Point {
    node.transform(Point(
        i32::from(right) * node.dimensions.0 * GRID,
        i32::from(bottom) * node.dimensions.1 * GRID,
    ))
}

impl RectangleResize {
    fn draft(&self, node: &Node) -> Node {
        let x = node.transform(Point(1, 0)) - node.pos;
        let y = node.transform(Point(0, 1)) - node.pos;
        let local_delta = |axis: Point| (axis.0 * self.delta.0 + axis.1 * self.delta.1) / GRID;
        let resize = |size: i32, axis, high| {
            let change = local_delta(axis) * if high { 1 } else { -1 };
            (size + change).clamp(*RECTANGLE_SIZE.start(), *RECTANGLE_SIZE.end())
        };
        let [right, bottom] = self.corner;
        let width = resize(node.dimensions.0, x, right);
        let height = resize(node.dimensions.1, y, bottom);
        let mut draft = node.clone();
        draft.dimensions = Point(width, height);
        draft.pos = node.transform(Point(
            i32::from(!right) * (node.dimensions.0 - width) * GRID,
            i32::from(!bottom) * (node.dimensions.1 - height) * GRID,
        ));
        draft
    }
}

/// Background drawn on each side of a wire, which separates it from a wire
/// it crosses.
const CROSSING_GAP: f32 = 4.0;
const BUS_WIRE_WEIGHT: f32 = 1.5;
const WIRE_HIGHLIGHT_PADDING: f32 = 7.0;

/// Paints one rounded highlight in O(1) time and space. The opaque fill keeps
/// overlapping caps at a bend or junction the same shade as the straight runs.
fn paint_wire_highlight(painter: &Painter, points: [Pos2; 2], width: f32) {
    let width = width + WIRE_HIGHLIGHT_PADDING;
    paint::schematic_segment(painter, points, Stroke::new(width, MINT_BG), true);
    for point in points {
        painter.circle_filled(point, width / 2.0, MINT_BG);
    }
}

/// The stretch of a wire that gets a background outline. The outline stops
/// short of both ends, where it would cut into a wire that meets this one at
/// a corner or a junction.
fn crossing_gap([start, end]: [Pos2; 2], width: f32) -> Option<[Pos2; 2]> {
    let inset = width / 2.0 + 0.5;
    let along = end - start;
    let length = along.length();
    (length > 2.0 * inset).then(|| {
        let step = along / length * inset;
        [start + step, end - step]
    })
}

/// Draws one slash and bit count in O(1) time and space, since buses are at
/// most 64 bits. Short segments leave too little room around their contacts.
fn paint_bus_width(painter: &Painter, [start, end]: [Pos2; 2], bits: u8, color: Color32) {
    let center = start.lerp(end, 0.5);
    let delta = end - start;
    if delta.length_sq() < 44.0 * 44.0 || !painter.clip_rect().contains(center) {
        return;
    }
    // Reverse the slash for diagonal wires rising to the right so the mark
    // crosses the wire at the same angle regardless of endpoint order.
    let (slash, caption, align) = if delta.x * delta.y < 0.0 {
        (vec2(5.0, 6.0), vec2(-8.0, -8.0), Align2::RIGHT_BOTTOM)
    } else {
        (vec2(5.0, -6.0), vec2(8.0, -8.0), Align2::LEFT_BOTTOM)
    };
    painter.line_segment([center - slash, center + slash], Stroke::new(1.4, color));
    mono(
        painter,
        center + caption,
        align,
        &bits.to_string(),
        11.0,
        TEXT,
    );
}

/// The label a part gets when it is placed among `existing` parts.
pub(super) fn placement_label<'a>(kind: Kind, existing: impl Iterator<Item = &'a Node>) -> String {
    let number = || existing.filter(|node| node.kind == kind).count() + 1;
    match kind {
        Kind::DipSwitch => "DIP".into(),
        Kind::LedArray => "LEDs".into(),
        Kind::Input => format!("I{}", number()),
        Kind::Output => format!("O{}", number()),
        Kind::Clock => format!("CLK{}", number()),
        Kind::Note => "Note".into(),
        _ => String::new(),
    }
}

impl Workbench {
    fn fit_canvas(&mut self, rect: Rect) {
        let bounds = self.visible_scene().bounds;
        self.fit = false;
        if !bounds.is_finite() || bounds.is_negative() {
            self.zoom = DEFAULT_ZOOM;
            self.pan = Vec2::ZERO;
            return;
        }
        self.zoom = ((rect.width() - FIT_PADDING.x) / bounds.width().max(1.0))
            .min((rect.height() - FIT_PADDING.y) / bounds.height().max(1.0))
            .clamp(MIN_ZOOM, MAX_FIT_ZOOM);
        self.pan = -bounds.center().to_vec2() * self.zoom - vec2(0.0, FIT_VERTICAL_OFFSET);
    }

    fn zoom_at(&mut self, at: Pos2, center: Pos2, factor: f32) {
        let new = (self.zoom * factor).clamp(MIN_ZOOM, MAX_MANUAL_ZOOM);
        let origin = center + self.pan;
        self.pan = (at + (origin - at) * (new / self.zoom)) - center;
        self.zoom = new;
    }

    pub(super) fn zoom_centered(&mut self, factor: f32) {
        self.fit = false;
        self.zoom_at(Pos2::ZERO, Pos2::ZERO, factor);
    }

    fn hit_node(&self, view: &View, pos: Pos2) -> Option<usize> {
        let point = view.world(pos);
        let margin = 5.0 / view.zoom;
        let nodes = &self.visible_circuit().nodes;
        let scene = self.visible_scene();
        scene
            .parts_in(Rect::from_pos(point).expand(margin))
            .rfind(|&index| {
                let part = &scene.parts[index];
                part.body.expand(margin).contains(point)
                    && (nodes[index].kind != Kind::Rectangle
                        || !part
                            .body
                            .shrink(margin.max(f32::from(nodes[index].rectangle.stroke_width)))
                            .contains(point))
            })
    }

    fn resize_handle_at(&self, view: &View, pointer: Pos2) -> Option<(usize, [bool; 2])> {
        let Some(Selected::Node(index)) = self.selected else {
            return None;
        };
        let node = &self.circuit.nodes[index];
        if node.kind != Kind::Rectangle {
            return None;
        }
        RECTANGLE_CORNERS
            .into_iter()
            .map(|corner| {
                (
                    corner,
                    view.at(rectangle_corner(node, corner)).distance_sq(pointer),
                )
            })
            .filter(|&(_, distance)| distance <= 11.0 * 11.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(corner, _)| (index, corner))
    }

    fn pin_at_pointer(
        &self,
        view: &View,
        pos: Pos2,
    ) -> Option<(usize, crate::circuit::Pin, Point)> {
        let point = view.world(pos);
        let radius = 10.0 / view.zoom;
        let scene = self.visible_scene();
        scene
            .parts_in(Rect::from_pos(point).expand(radius))
            .filter(|&index| scene.parts[index].extent.expand(radius).contains(point))
            .flat_map(|index| {
                scene
                    .pins(index)
                    .iter()
                    .map(move |&(pin, position)| (index, pin, position))
            })
            .map(|entry| (world_pos(entry.2).distance_sq(point), entry))
            .filter(|(distance, _)| *distance <= radius * radius)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, entry)| entry)
    }

    fn hit_pin(&self, view: &View, pos: Pos2) -> Option<Point> {
        self.pin_at_pointer(view, pos).map(|(_, _, point)| point)
    }

    fn hit_wire(&self, view: &View, pos: Pos2) -> Option<usize> {
        let point = view.world(pos);
        let radius = 8.0 / view.zoom;
        let radius_sq = radius * radius;
        let circuit = self.visible_circuit();
        let scene = self.visible_scene();
        scene
            .wires_in(Rect::from_pos(point).expand(radius))
            .filter(|&index| scene.wires[index].expand(radius).contains(point))
            .map(|index| {
                let wire = circuit.wires[index];
                let start = world_pos(wire.0);
                let axis = world_pos(wire.1) - start;
                let nearest = start + axis * paint::segment_fraction(point, start, axis);
                (index, point.distance_sq(nearest))
            })
            .filter(|(_, distance)| *distance <= radius_sq)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }

    fn aim_wire(&self, view: &View, pos: Pos2) -> (Point, bool) {
        if let Some(point) = self.hit_pin(view, pos) {
            return (point, true);
        }
        if let Some(index) = self.hit_wire(view, pos) {
            let wire = self.circuit.wires[index];
            let snapped = view.snap(pos);
            if wire.contains(snapped) {
                return (snapped, true);
            }
            let a = view.at(wire.0);
            let b = view.at(wire.1);
            let t = paint::segment_fraction(pos, a, b - a);
            let Point(dx, dy) = wire.1 - wire.0;
            let mut step_count = dx.abs();
            let mut rest = dy.abs();
            while rest != 0 {
                (step_count, rest) = (rest, step_count % rest);
            }
            if step_count > 0 {
                let i = (t * step_count as f32).round() as i32;
                return (
                    wire.0 + Point(i * (dx / step_count), i * (dy / step_count)),
                    true,
                );
            }
        }
        (view.snap(pos), false)
    }

    fn wire_route(&self, start: Point, end: Point) -> [Point; 3] {
        let bend = if self.wire_flip {
            Point(start.0, end.1)
        } else {
            Point(end.0, start.1)
        };
        [start, bend, end]
    }

    fn item_at(&self, view: &View, pointer: Pos2, body: Option<usize>) -> Option<Selected> {
        body.map(Selected::Node)
            .or_else(|| {
                self.pin_at_pointer(view, pointer)
                    .and_then(|(_, _, p)| {
                        let scene = self.visible_scene();
                        let position = world_pos(p);
                        scene.parts_in(Rect::from_pos(position)).rfind(|&index| {
                            let part = &scene.parts[index];
                            part.extent.contains(position)
                                && scene.pins(index).iter().any(|(_, pin)| *pin == p)
                        })
                    })
                    .map(Selected::Node)
            })
            .or_else(|| self.hit_wire(view, pointer).map(Selected::Wire))
    }

    pub(super) fn canvas_click(&mut self, view: &View, pointer: Pos2, double: bool) {
        let editable = self.module_view().is_none();
        if !editable && self.tool != Tool::Select {
            return;
        }
        match self.tool {
            Tool::Select => {
                let body = self.hit_node(view, pointer);
                let selected = self.item_at(view, pointer, body);
                self.select(selected);
                if let Some(Selected::Node(index)) = selected {
                    let node = &self.visible_circuit().nodes[index];
                    let toggle = match node.kind {
                        Kind::DipSwitch => paint::dip_bit_at(view, node, pointer),
                        Kind::DigitKeypad if node.keypad_mode == KeypadMode::Bus => {
                            paint::keypad_digit_at(view, node, pointer)
                        }
                        _ => None,
                    };
                    if let Some(bit) = toggle {
                        self.toggle_visible_bit(index, bit);
                        return;
                    }
                    if (node.kind == Kind::Keyboard
                        || node.kind == Kind::Terminal && node.terminal.tx)
                        && self.keyboard_capture.is_none()
                        && self.view_scope().is_some()
                    {
                        let mode = if node.kind == Kind::Terminal {
                            KeyboardMode::Uart
                        } else {
                            node.terminal.keyboard_mode
                        };
                        let mut capture = keycapture::Capture::new(
                            index,
                            mode,
                            paint::node_rect(view, node),
                        );
                        capture.instance = self.keyboard_instance();
                        self.keyboard_capture = Some(capture);
                        return;
                    }
                    if editable
                        && matches!(node.kind, Kind::Analog(part) if node.analog.toggle_positions(part) > 0)
                        && body == Some(index)
                    {
                        self.command(Command::ToggleAnalogSwitch(index));
                    } else if node.kind == Kind::Clock && body == Some(index) {
                        self.pulse_visible_clock(index);
                    } else if node.kind == Kind::Input && (self.running || !editable) {
                        self.activate_source(index);
                    }
                }
            }
            Tool::Wire => {
                let (point, attached) = self.aim_wire(view, pointer);
                if let Some(start) = self.wire_start {
                    if start == point {
                        if double {
                            self.wire_start = None;
                        }
                        return;
                    }
                    let path = self.wire_route(start, point);
                    self.edit(|c| c.wire_path(&path));
                    self.wire_start = if attached || double {
                        None
                    } else {
                        Some(point)
                    };
                } else if !double {
                    self.select(None);
                    self.wire_start = Some(point);
                }
            }
            Tool::Place(kind) => {
                let point = view.snap(pointer);
                let name = placement_label(kind, self.circuit.nodes.iter());
                let mut node = if kind == Kind::Subcircuit {
                    let Some(definition) = self.placing_module.as_ref() else {
                        return;
                    };
                    subcircuit::component(Arc::clone(definition), point)
                } else {
                    Node::new(kind, point, name)
                };
                node.rotation = self.placement_rotation;
                node.realtime = kind == Kind::Clock;
                self.edit(|circuit| circuit.nodes.push(node));
                self.select(Some(Selected::Node(self.circuit.nodes.len() - 1)));
                if !double {
                    self.change_tool(Tool::Select);
                }
            }
            Tool::Pan => {}
        }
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

    fn canvas_context_menu(&mut self, ui: &mut Ui, menu: CanvasMenu) {
        let editable = self.module_view().is_none();
        let analog = self.visible_circuit().analog.is_some();
        let has_components = !self.visible_circuit().nodes.is_empty();
        let has_items = has_components || !self.visible_circuit().wires.is_empty();
        let has_selection = self.has_selection();
        let can_edit_selection = editable && has_selection;
        let action = |ui: &mut Ui, caption, enabled| {
            let clicked = ui.add_enabled(enabled, egui::Button::new(caption)).clicked();
            if clicked {
                ui.close();
            }
            clicked
        };

        let show_trace = menu.trace.is_some();
        if let Some((point, label)) = menu.trace {
            if analog && action(ui, "Plot voltage in scope", true) {
                self.trace_analog(AnalogTraceTarget::Voltage(point), label);
            } else if !analog && action(ui, "Add to timing view", true) {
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
        if show_create && action(ui, "Create subcircuit…", self.can_extract_selection()) {
            self.start_extraction();
        }
        if show_trace || show_module || show_create {
            ui.separator();
        }

        if action(ui, "Copy", has_selection) {
            self.copy_selection(ui.ctx());
        }
        if action(ui, "Cut", can_edit_selection) && self.copy_selection(ui.ctx()) {
            self.delete();
        }
        if action(ui, "Rotate", can_edit_selection) {
            self.rotate(false);
        }
        if action(ui, "Duplicate", can_edit_selection) {
            self.duplicate_selection();
        }
        if action(ui, "Delete", can_edit_selection) {
            self.delete();
        }
        let paste = ui
            .add_enabled(editable && menu.paste_at.is_some(), egui::Button::new("Paste"))
            .on_disabled_hover_text("Copy components or wires from a circuit of the same type.");
        if paste.clicked() && let Some(at) = menu.paste_at {
            // Check again in case another app changed the clipboard while the menu was open.
            match self.clipboard_paste(at) {
                Ok((fragment, delta)) => self.insert_region(fragment, delta),
                Err(error) => self.notice = Some(error),
            }
            ui.close();
        }
        if action(ui, "Select all", has_items) {
            self.select_region(Region::all(self.visible_circuit()));
        }

        ui.separator();
        if action(ui, "Find component…", has_components) {
            self.open_finder();
        }
        if !self.panels.map && action(ui, "Show navigation map", true) {
            self.panels.map = true;
        }
        if !self.panels.controls && action(ui, "Show canvas controls", true) {
            self.panels.controls = true;
        }
        if action(ui, "Fit to circuit", has_items) {
            self.fit = true;
        }
    }

    pub(super) fn canvas(&mut self, ui: &mut Ui) {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        self.canvas_bounds = Some(rect);
        if self.fit {
            self.fit_canvas(rect);
        }
        let center = rect.center();
        let editable = self.module_view().is_none();
        let view = View {
            origin: center + self.pan,
            zoom: self.zoom,
        };
        let pointer = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| rect.contains(*p));
        let nav = Rect::from_min_size(
            pos2(rect.right() - 142.0, rect.bottom() - 52.0),
            vec2(124.0, 34.0),
        );
        let map = (self.panels.map && rect.width() >= 345.0 && rect.height() >= 210.0).then(|| {
            Rect::from_min_size(
                pos2(rect.right() - 184.0, rect.top() + 15.0),
                vec2(168.0, 110.0),
            )
        });
        let show_controls = self.panels.controls;
        let over_overlay =
            |p| show_controls && nav.contains(p) || map.is_some_and(|map| map.contains(p));
        let over_nav = pointer.is_some_and(over_overlay);
        let can_resize = editable && self.tool == Tool::Select;
        let shift = ui.input(|i| i.modifiers.shift);
        let mut button_gesture = self.held_control.is_some();
        if self.tool == Tool::Select {
            let events = ui.input(|input| {
                input
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        egui::Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            ..
                        } => Some((*pos, *pressed)),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            });
            for (pos, pressed) in events {
                if pressed
                    && self.held_control.is_none()
                    && !shift
                    && rect.contains(pos)
                    && !over_overlay(pos)
                    && (response.contains_pointer() || response.is_pointer_button_down_on())
                    && let Some(index) = self.hit_node(&view, pos)
                    && !self.region.contains(Selected::Node(index))
                {
                    let node = &self.visible_circuit().nodes[index];
                    let control =
                        if node.kind.button() && paint::button_face(&view, node).contains(pos) {
                            let instance = self.module_view().map(|view| view.path.clone());
                            let command = Self::button_command(instance.clone(), index, true);
                            Some((
                                HeldControl::Button {
                                    index,
                                    instance,
                                    hold: node.button.mode == ButtonMode::Hold,
                                },
                                command,
                            ))
                    } else if editable && node.kind == Kind::Analog(AnalogPart::PushSwitch) {
                        Some((
                            HeldControl::AnalogButton(index),
                            Command::AnalogSwitchPressed(index, true),
                        ))
                    } else if node.kind == Kind::DigitKeypad && node.keypad_mode == KeypadMode::Tone
                    {
                        paint::keypad_digit_at(&view, node, pos).map(|key| {
                            let instance = self.module_view().map(|view| view.path.clone());
                            (
                                HeldControl::ToneKey {
                                    index,
                                    instance: instance.clone(),
                                },
                                Self::tone_key_command(instance, index, Some(key)),
                            )
                        })
                    } else {
                        None
                    };
                    if let Some((held, command)) = control {
                        self.select(Some(Selected::Node(index)));
                        self.held_control = Some(held);
                        button_gesture = true;
                        self.command(command);
                    }
                } else if !pressed {
                    self.release_control();
                }
            }
        }
        if self.held_control.is_some() && !ui.input(|input| input.pointer.primary_down()) {
            self.release_control();
        }
        let handle = pointer
            .filter(|_| can_resize && !over_nav)
            .and_then(|p| self.resize_handle_at(&view, p));
        if response.hovered()
            && !over_nav
            && self.gestures.drag.is_none()
            && self.gestures.marquee.is_none()
        {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
            if let Some(at) = pointer {
                if pinch != 1.0 {
                    self.zoom_at(at, center, pinch);
                } else {
                    self.pan += scroll;
                }
            }
            ui.ctx().set_cursor_icon(match self.tool {
                Tool::Pan => egui::CursorIcon::Grab,
                Tool::Select if pointer.is_some_and(|p| self.hit_node(&view, p).is_some()) => {
                    egui::CursorIcon::PointingHand
                }
                Tool::Select => egui::CursorIcon::Default,
                _ => egui::CursorIcon::Crosshair,
            });
        }
        if can_resize
            && !shift
            && !button_gesture
            && response.drag_started_by(PointerButton::Primary)
            && let Some(press) = ui
                .input(|i| i.pointer.press_origin())
                .filter(|&p| !over_overlay(p))
            && let Some((index, corner)) = self.resize_handle_at(&view, press)
        {
            self.gestures.rectangle_resize = Some(RectangleResize {
                index,
                corner,
                press,
                delta: Point::default(),
            });
        }
        let resize_handle = self
            .gestures
            .rectangle_resize
            .as_ref()
            .map(|resize| (resize.index, resize.corner))
            .or(handle);
        if let Some((index, [right, bottom])) = resize_handle {
            let node = &self.circuit.nodes[index];
            let corner = rectangle_corner(node, [right, bottom]);
            let anchor = rectangle_corner(node, [!right, !bottom]);
            ui.ctx()
                .set_cursor_icon(if (corner.0 < anchor.0) == (corner.1 < anchor.1) {
                    egui::CursorIcon::ResizeNwSe
                } else {
                    egui::CursorIcon::ResizeNeSw
                });
        }
        if let Some(resize) = &mut self.gestures.rectangle_resize {
            if let Some(at) = ui.input(|i| i.pointer.interact_pos()) {
                resize.delta = paint::snap_offset((at - resize.press) / self.zoom);
            }
            if response.drag_stopped_by(PointerButton::Primary) {
                let resize = self.gestures.rectangle_resize.take().unwrap();
                let draft = resize.draft(&self.circuit.nodes[resize.index]);
                self.edit_rectangle(resize.index, draft);
            }
        } else if response.dragged_by(PointerButton::Middle)
            || response.dragged_by(PointerButton::Secondary)
            || self.tool == Tool::Pan && response.dragged_by(PointerButton::Primary)
        {
            self.pan += response.drag_delta();
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if self.tool == Tool::Select && !button_gesture {
            if response.drag_started_by(PointerButton::Primary)
                && let Some(press) = ui.input(|i| i.pointer.press_origin())
                && rect.contains(press)
                && !over_overlay(press)
            {
                let hit = self.item_at(&view, press, self.hit_node(&view, press));
                let in_region = !self.region.is_empty()
                    && hit.map_or_else(
                        || {
                            self.region
                                .bounds(self.visible_scene())
                                .contains(view.world(press))
                        },
                        |item| self.region.contains(item),
                    );
                if shift || hit.is_none() && !in_region {
                    self.gestures.marquee = Some(Marquee {
                        start: press,
                        end: press,
                        extend: shift,
                    });
                } else if editable {
                    if !in_region {
                        self.select(hit);
                    }
                    let region = self.selection();
                    let single_node = match self.selected {
                        Some(Selected::Node(index)) => Some(index),
                        _ => None,
                    };
                    let motion = single_node
                        .is_none()
                        .then(|| Motion::new(&self.circuit, &self.scene, &region));
                    self.gestures.drag = Some(Drag {
                        press,
                        single_node,
                        region,
                        motion,
                        delta: Point::default(),
                    });
                }
            }
            if let Some(drag) = &mut self.gestures.drag
                && let Some(at) = ui.input(|i| i.pointer.interact_pos())
            {
                drag.delta = paint::snap_offset((at - drag.press) / self.zoom);
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            if let Some(marquee) = &mut self.gestures.marquee {
                if let Some(at) = ui.input(|i| i.pointer.interact_pos()) {
                    marquee.end = rect.clamp(at);
                }
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
        }
        if response.drag_stopped_by(PointerButton::Primary) {
            if let Some(marquee) = self.gestures.marquee.take() {
                let bounds = Rect::from_two_pos(view.world(marquee.start), view.world(marquee.end));
                let mut region = Region::boxed(self.visible_scene(), bounds);
                if marquee.extend {
                    region.extend(self.selection());
                }
                self.select_region(region);
            }
            if let Some(drag) = self.gestures.drag.take()
                && drag.delta != Point::default()
            {
                if let Some(index) = drag.single_node {
                    self.edit(|circuit| {
                        let node = &circuit.nodes[index];
                        circuit.move_node(index, node.pos + drag.delta, node.rotation);
                    });
                } else if let Some(motion) = drag.motion {
                    self.apply_region_motion(
                        drag.region,
                        &motion,
                        Transform::Translate(drag.delta),
                    );
                }
            }
        } else if !ui.input(|i| i.pointer.primary_down()) {
            self.gestures.marquee = None;
            self.gestures.drag = None;
        }
        let double = response.double_clicked_by(PointerButton::Primary);
        if (double || response.clicked_by(PointerButton::Primary))
            && !over_nav
            && !button_gesture
            && (shift || handle.is_none())
            && let Some(p) = response.interact_pointer_pos()
        {
            if shift && self.tool == Tool::Select {
                if let Some(item) = self.item_at(&view, p, self.hit_node(&view, p)) {
                    let mut selection = self.selection();
                    selection.toggle(item);
                    self.select_region(selection);
                }
            } else if double
                && self.tool == Tool::Select
                && let Some(Selected::Node(index)) =
                    self.item_at(&view, p, self.hit_node(&view, p))
                && self.visible_circuit().nodes[index].module_usable()
            {
                self.select(Some(Selected::Node(index)));
                self.open_subcircuit_tab(index, ui.ctx());
            } else {
                self.canvas_click(&view, p, double);
            }
            ui.ctx().request_repaint();
        }
        if response.secondary_clicked() && !over_nav {
            if self.wire_start.is_some() {
                self.wire_start = None;
            } else if matches!(self.tool, Tool::Place(_)) {
                self.change_tool(Tool::Select);
            } else if self.tool == Tool::Select
                && let Some(p) = response.interact_pointer_pos()
            {
                let hit = self.item_at(&view, p, self.hit_node(&view, p));
                let keep_region = !self.region.is_empty()
                    && hit.map_or_else(
                        || {
                            self.region
                                .bounds(self.visible_scene())
                                .contains(view.world(p))
                        },
                        |item| self.region.contains(item),
                    );
                if !keep_region {
                    self.select(hit);
                }
            }
        }
        if self.tool == Tool::Select {
            let menu_id = response.id.with("canvas menu");
            if response.secondary_clicked()
                && let Some(pointer) = response.interact_pointer_pos()
            {
                let trace = self
                    .pin_at_pointer(&view, pointer)
                    .map(|(index, pin, point)| {
                        let node = &self.visible_circuit().nodes[index];
                        (
                            point,
                            format!("{} {}", node.display_label(), node.pin_name(&pin)),
                        )
                    })
                    .or_else(|| {
                        self.hit_wire(&view, pointer).map(|index| {
                            let point = self.visible_circuit().wires[index].0;
                            (point, format!("Wire {},{}", point.0, point.1))
                        })
                    });
                let at = view.world(pointer);
                let paste_at = (editable && self.clipboard_paste(at).is_ok()).then_some(at);
                ui.data_mut(|data| data.insert_temp(menu_id, CanvasMenu { trace, paste_at }));
            }
            response.context_menu(|ui| {
                let menu = ui
                    .data(|data| data.get_temp::<CanvasMenu>(menu_id))
                    .unwrap_or_default();
                self.canvas_context_menu(ui, menu);
            });
        }

        let view = View {
            origin: center + self.pan,
            zoom: self.zoom,
        };
        let painter = ui.painter().with_clip_rect(rect);
        paint::canvas_background(&painter, rect, &view, self.panels.background);
        let selected_rectangle = self.selected.and_then(|selected| {
            let Selected::Node(index) = selected else {
                return None;
            };
            let node = self.visible_circuit().nodes.get(index)?;
            (node.kind == Kind::Rectangle).then_some((index, node))
        });
        let preview = selected_rectangle.and_then(|(index, node)| {
            if let Some(resize) = &self.gestures.rectangle_resize {
                Some((index, resize.draft(node)))
            } else {
                self.gestures
                    .drag
                    .as_ref()
                    .filter(|drag| drag.region.contains(Selected::Node(index)))
                    .map(|drag| {
                        let mut moved = node.clone();
                        moved.pos = moved.pos + drag.delta;
                        (index, moved)
                    })
            }
        });
        let preview = preview.as_ref().map(|(index, node)| (*index, node));
        self.paint_circuit(&painter, &view, preview);
        if !self.region.is_empty() {
            let mut bounds = self.region.bounds(self.visible_scene());
            if let Some(drag) = &self.gestures.drag {
                bounds = bounds.translate(world_pos(drag.delta).to_vec2());
            }
            painter.rect_stroke(
                view.project_rect(bounds).expand(5.0),
                4.0,
                Stroke::new(1.2, MINT.gamma_multiply(0.65)),
                StrokeKind::Outside,
            );
        }
        if let Some(marquee) = &self.gestures.marquee {
            painter.rect(
                Rect::from_two_pos(marquee.start, marquee.end),
                1.0,
                MINT.gamma_multiply(0.10),
                Stroke::new(1.1, MINT),
                StrokeKind::Inside,
            );
        }
        if let Some((index, node)) = preview.or(selected_rectangle) {
            painter.rect_stroke(
                paint::node_rect(&view, node).expand(2.0),
                5.0,
                Stroke::new(1.0, MINT.gamma_multiply(0.6)),
                StrokeKind::Outside,
            );
            if can_resize {
                for corner in RECTANGLE_CORNERS {
                    let at = view.at(rectangle_corner(node, corner));
                    let handle = Rect::from_center_size(at, Vec2::splat(8.0));
                    let fill = if resize_handle == Some((index, corner)) {
                        MINT
                    } else {
                        TOP
                    };
                    painter.rect(
                        handle,
                        2.0,
                        fill,
                        Stroke::new(1.5, MINT),
                        StrokeKind::Inside,
                    );
                }
            }
        }
        let keyboard_bounds = self
            .keyboard_capture
            .as_ref()
            .and_then(|capture| self.visible_circuit().nodes.get(capture.index))
            .map(|node| paint::node_rect(&view, node));
        if let Some(bounds) = keyboard_bounds
            && let Some(capture) = &mut self.keyboard_capture
        {
            capture.bounds = bounds;
            painter.rect_stroke(
                bounds.expand(2.0),
                5.0,
                Stroke::new(2.0, ORANGE),
                StrokeKind::Outside,
            );
            label(
                &painter,
                bounds.center_bottom() + vec2(0.0, 6.0),
                Align2::CENTER_TOP,
                "Keyboard captured · Shift+Esc to release",
                11.0,
                ORANGE,
            );
        }
        if let Some(point) = self.highlighted_point() {
            let center = view.at(point);
            painter.circle_filled(center, 10.0, MINT.gamma_multiply(0.20));
            painter.circle_stroke(center, 8.0, Stroke::new(1.5, MINT));
        }
        if let Some(pos) = pointer.filter(|_| !over_nav) {
            if let Tool::Place(kind) = self.tool {
                let point = view.snap(pos);
                let mut node = match (kind, self.placing_module.as_ref()) {
                    (Kind::Subcircuit, Some(definition)) => {
                        subcircuit::component(Arc::clone(definition), point)
                    }
                    _ => Node::new(kind, point, ""),
                };
                node.rotation = self.placement_rotation;
                paint::node(
                    &painter,
                    &view,
                    &node,
                    Signal::Z,
                    paint::NodeStyle {
                        selected: true,
                        ghost: true,
                        show_symbol_labels: self.panels.show_symbol_labels,
                        ..Default::default()
                    },
                    |_| Signal::Z,
                );
            } else if self.tool == Tool::Wire {
                let (aim, attached) = self.aim_wire(&view, pos);
                if let Some(start) = self.wire_start {
                    let route = self.wire_route(start, aim).map(|p| view.at(p));
                    painter.add(egui::Shape::line(
                        route.to_vec(),
                        Stroke::new(2.0, MINT.gamma_multiply(0.8)),
                    ));
                }
                painter.circle_stroke(
                    view.at(aim),
                    if attached { 7.0 } else { 4.0 },
                    Stroke::new(1.5, MINT),
                );
            }
        }
        let tooltip_pointer = pointer.filter(|_| {
            response.hovered()
                && !over_nav
                && self.gestures.marquee.is_none()
                && self.gestures.drag.is_none()
                && matches!(self.tool, Tool::Select | Tool::Wire)
        });
        let hovered_pin = tooltip_pointer.and_then(|pos| self.pin_at_pointer(&view, pos));
        let hovered_wire = tooltip_pointer
            .filter(|_| hovered_pin.is_none())
            .and_then(|pos| self.hit_wire(&view, pos))
            .map(|index| self.visible_circuit().wires[index]);
        self.update_analog_flow_sampling(hovered_wire.is_some());
        if let Some(pos) = tooltip_pointer {
            let control = (editable && self.tool == Tool::Select)
                .then(|| self.hit_node(&view, pos))
                .flatten()
                // The hit is in the visible circuit, which is a definition
                // in the frame that opens a subcircuit view.
                .and_then(|index| self.circuit.nodes.get(index));
            let dip_bit = control
                .filter(|node| node.kind == Kind::DipSwitch)
                .and_then(|node| paint::dip_bit_at(&view, node, pos));
            let clock = control.filter(|node| node.kind == Kind::Clock);
            if hovered_pin.is_some()
                || hovered_wire.is_some()
                || dip_bit.is_some()
                || clock.is_some()
            {
                egui::Tooltip::for_enabled(&response)
                    .at_pointer()
                    .gap(14.0)
                    .width(260.0)
                    .show(|ui| {
                        if let Some(wire) = hovered_wire {
                            self.wire_tooltip(ui, wire, &view, pos);
                        }
                        if let Some((index, pin, point)) = hovered_pin {
                            let node = &self.visible_circuit().nodes[index];
                            ui.label(RichText::new(node.pin_name(&pin)).strong());
                            if self.circuit.analog.is_some() {
                                ui.label(self.voltage_at(point));
                                return;
                            }
                            let signal = self.visible_signal(point);
                            ui.horizontal(|ui| {
                                text(ui, node.format_signal(signal), 13.0, signal_color(signal));
                                if let Some(width) = pin.bits.or_else(|| {
                                    self.view_scope().and_then(|scope| {
                                        self.sample.signals.scoped_width(scope, point)
                                    })
                                }) {
                                    text(
                                        ui,
                                        format!("{width} bit{}", if width == 1 { "" } else { "s" }),
                                        12.0,
                                        MUTED,
                                    );
                                }
                            });
                        }
                        if let Some(bit) = dip_bit {
                            text(ui, format!("Bit {bit} · Click to toggle"), 12.0, MUTED);
                        }
                        if let Some(clock) = clock {
                            ui.strong(clock.display_label());
                            if fast_clock(clock, self.running) {
                                text(ui, toggling_label(clock), 12.0, MINT);
                            }
                            text(ui, "Click to step one edge", 12.0, MUTED);
                        }
                        if let Some(issue) =
                            hovered_pin.and_then(|(_, _, point)| self.visible_issue(point))
                        {
                            text(ui, issue, 12.0, ORANGE);
                        }
                    });
            }
        }
        if !editable {
            let mut trail = vec!["Circuit".to_owned()];
            trail.extend(
                self.module_view_trail()
                    .into_iter()
                    .map(|name| crate::workbench::subcircuits::elided(name, 28).into_owned()),
            );
            // Leave room for the navigation map in the opposite corner.
            let path = paint::one_line(
                &painter,
                &trail.join("  ›  "),
                egui::FontId::proportional(16.0),
                TEXT,
                rect.width() - 230.0,
            );
            painter.galley(rect.min + vec2(21.0, 22.0), path, TEXT);
            label(
                &painter,
                rect.min + vec2(21.0, 45.0),
                Align2::LEFT_TOP,
                "Live instance",
                12.0,
                MUTED,
            );
        }
        if self.visible_circuit().nodes.is_empty()
            && self.visible_circuit().wires.is_empty()
            && !matches!(self.tool, Tool::Place(_))
        {
            label(
                &painter,
                center - vec2(0.0, 8.0),
                Align2::CENTER_CENTER,
                "Start with a component",
                21.0,
                TEXT,
            );
            label(
                &painter,
                center + vec2(0.0, 21.0),
                Align2::CENTER_CENTER,
                "Choose a part from the library, then click the canvas to place it.",
                13.0,
                MUTED,
            );
        }
        if self.panels.controls {
            self.canvas_footer(ui, &painter, rect, nav);
        }
        if let Some(map) = map {
            self.navigation_map(ui, &painter, rect, map);
        }
    }

    fn paint_circuit(
        &self,
        painter: &Painter,
        view: &View,
        rectangle_preview: Option<(usize, &Node)>,
    ) {
        let circuit = self.visible_circuit();
        let scene = self.visible_scene();
        let scope = self.view_scope();
        let at = |point| {
            scope.map_or(Signal::Unknown, |scope| {
                self.sample.signals.scoped_at(scope, point)
            })
        };
        let clip = painter.clip_rect();
        let world_clip = Rect::from_min_max(view.world(clip.min), view.world(clip.max));
        let wire_clip = world_clip.expand(9.0 / view.zoom);
        let drag = self.gestures.drag.as_ref();
        let parts = scene.drawn_parts(world_clip, view.zoom);
        let mut parts: Vec<_> = parts.collect();
        if let Some(drag) = drag {
            parts.extend(&drag.region.nodes);
            parts.sort_unstable();
            parts.dedup();
        }
        if let Some((index, _)) = rectangle_preview
            && let Err(at) = parts.binary_search(&index)
        {
            parts.insert(at, index);
        }
        let dragged_pins: HashSet<_> = drag
            .and_then(|drag| drag.single_node)
            .into_iter()
            .flat_map(|index| scene.pins(index).iter().map(|&(_, pin)| pin))
            .collect();
        let delta_for = |index| {
            drag.filter(|drag| drag.region.contains(Selected::Node(index)))
                .map_or(Point::default(), |drag| drag.delta)
        };
        let group_motion = drag.and_then(|drag| {
            let motion = drag.motion.as_ref()?;
            (drag.delta != Point::default()).then_some((
                drag,
                motion,
                Transform::Translate(drag.delta),
            ))
        });
        let shifted = |point: Point| {
            if let Some(drag) = drag
                && dragged_pins.contains(&point)
            {
                point + drag.delta
            } else {
                point
            }
        };

        for &index in &parts {
            let (node, part) = (&circuit.nodes[index], &scene.parts[index]);
            if node.kind == Kind::Rectangle {
                if let Some((_, draft)) = rectangle_preview.filter(|(active, _)| *active == index) {
                    paint::node(
                        painter,
                        view,
                        draft,
                        Signal::Z,
                        paint::NodeStyle::default(),
                        |_| Signal::Z,
                    );
                } else {
                    let offset = world_pos(delta_for(index)).to_vec2();
                    if part.visible(view, clip, offset, true) {
                        let shifted = View {
                            origin: view.origin + offset * view.zoom,
                            zoom: view.zoom,
                        };
                        paint::node(
                            painter,
                            &shifted,
                            node,
                            Signal::Z,
                            paint::NodeStyle::default(),
                            |_| Signal::Z,
                        );
                    }
                }
            }
        }

        let electrons = self.electron_display.enabled && circuit.analog.is_some();
        let thick_buses = self.panels.thick_bus_wires && circuit.analog.is_none();
        let bus_widths =
            self.panels.show_bus_widths && circuit.analog.is_none() && view.zoom >= 0.65;
        let highlighted_net = self.highlighted_net();
        let wire_color = |point, signal| {
            if electrons && !self.electron_display.show_voltage {
                DIM
            } else if self.circuit.analog.is_some() {
                self.sample
                    .analog
                    .as_ref()
                    .and_then(|sample| sample.voltage(point))
                    .map_or(DIM, analog_ui::voltage_color)
            } else {
                signal_color(signal)
            }
        };
        let mut layers: [Vec<_>; 5] = std::array::from_fn(|_| Vec::new());
        let wires = if drag.is_some() {
            crate::scene::Candidates::All(0..circuit.wires.len())
        } else {
            scene.wires_in(wire_clip)
        };
        let mut queue_wire = |point, wire: crate::circuit::Wire, selected| {
            if !wire_clip.intersects(Rect::from_two_pos(world_pos(wire.0), world_pos(wire.1))) {
                return;
            }
            let net = scope.and_then(|scope| self.sample.signals.read_net(scope, point));
            let signal = net.as_ref().map_or(
                if scope.is_some() {
                    Signal::Z
                } else {
                    Signal::Unknown
                },
                |net| net.signal(),
            );
            let bits = if thick_buses || bus_widths {
                net.as_ref()
                    .and_then(|net| net.width())
                    .filter(|&bits| bits > 1)
            } else {
                None
            };
            let highlighted = highlighted_net.is_some()
                && net.is_some_and(|net| Some(net.index) == highlighted_net);
            let layer = match signal {
                Signal::Z => 0,
                Signal::Unknown | Signal::PartialBus { .. } => 1,
                Signal::Bits(0, _) => 2,
                Signal::Bits(_, _) => 3,
                Signal::Conflict => 4,
            };
            layers[layer].push((
                selected,
                highlighted,
                point,
                [view.at(wire.0), view.at(wire.1)],
                signal,
                bits,
            ));
        };
        for index in wires {
            let wire = circuit.wires[index];
            let selected = self.region.contains(Selected::Wire(index))
                || matches!(self.selected, Some(Selected::Wire(i)) if i == index);
            if let Some((drag, motion, transform)) = group_motion {
                motion.segments(&drag.region, index, wire, transform, |segment| {
                    queue_wire(wire.0, segment, selected);
                });
            } else {
                queue_wire(
                    wire.0,
                    crate::circuit::Wire(shifted(wire.0), shifted(wire.1)),
                    selected,
                );
            }
        }
        if let Some((_, motion, transform)) = group_motion {
            motion.bridge_segments(transform, |point, wire| queue_wire(point, wire, false));
        }
        let width = (2.0 * view.zoom).clamp(1.3, 4.4);
        let bus_weight = width * BUS_WIRE_WEIGHT;
        let wire_width = |bits: Option<u8>| {
            if thick_buses && bits.is_some() {
                bus_weight
            } else {
                width
            }
        };
        // Keep the entire highlight below the wire strokes so a segment
        // cannot cover its neighbour's signal colour at a shared endpoint.
        // This pass takes O(W) time for W queued segments and emits three
        // shapes per highlighted segment, with O(1) auxiliary space.
        if highlighted_net.is_some()
            || !self.region.wires.is_empty()
            || matches!(self.selected, Some(Selected::Wire(_)))
        {
            for &(selected, highlighted, _, points, _, bits) in layers.iter().flatten() {
                if selected || highlighted {
                    paint_wire_highlight(painter, points, wire_width(bits));
                }
            }
        }
        for (selected, highlighted, point, points, signal, bits) in layers.into_iter().flatten() {
            let width = wire_width(bits);
            let color = wire_color(point, signal);
            if !highlighted
                && !selected
                && let Some(gap) = crossing_gap(points, width)
            {
                paint::schematic_segment(
                    painter,
                    gap,
                    Stroke::new(width + CROSSING_GAP, BG),
                    thick_buses,
                );
            }
            paint::schematic_segment(
                painter,
                points,
                Stroke::new(if selected { width + 1.3 } else { width }, color),
                thick_buses,
            );
            if bus_widths && let Some(bits) = bits {
                paint_bus_width(painter, points, bits, color);
            }
        }
        if electrons
            && group_motion.is_none()
            && let Some(sample) = &self.sample.analog
        {
            for wire in &sample.wire_flow {
                if !crate::analog::wire_flow::moving(wire.current) {
                    continue;
                }
                let a = shifted(wire.start);
                let b = shifted(wire.end);
                if wire_clip.intersects(Rect::from_two_pos(world_pos(a), world_pos(b))) {
                    paint::electron_dots(
                        painter,
                        [view.at(a), view.at(b)],
                        self.electron_display.wire_phase(wire.start, wire.end),
                    );
                }
            }
        }
        let junctions = if drag.is_some() {
            crate::scene::Candidates::All(0..scene.junctions.len())
        } else {
            scene.junctions_in(wire_clip)
        };
        for index in junctions.filter(|_| group_motion.is_none()) {
            let (point, count) = scene.junctions[index];
            let shifted = shifted(point);
            if wire_clip.contains(world_pos(shifted)) {
                let radius = if count >= 3 {
                    (3.0 * view.zoom).clamp(1.5, 6.0)
                } else if thick_buses
                    && scope
                        .and_then(|scope| self.sample.signals.scoped_width(scope, point))
                        .is_some_and(|bits| bits > 1)
                {
                    bus_weight / 2.0
                } else {
                    width / 2.0
                };
                painter.circle_filled(view.at(shifted), radius, wire_color(point, at(point)));
            }
        }

        for index in parts {
            let (node, part) = (&circuit.nodes[index], &scene.parts[index]);
            let selected = self.region.contains(Selected::Node(index))
                || matches!(self.selected, Some(Selected::Node(i)) if i == index);
            if node.kind == Kind::Rectangle {
                continue;
            }
            let delta = delta_for(index);
            let offset = world_pos(delta).to_vec2();
            let overview = view.zoom < 0.30 && !selected;
            if !part.visible(view, clip, offset, !overview) {
                continue;
            }
            let signal = if scope == Some(0) && node.kind == Kind::DigitKeypad {
                self.sample.signals.source_value(index)
            } else if node.kind == Kind::DigitKeypad
                && node.keypad_mode == KeypadMode::Tone
                && let Some(scope) = scope
            {
                self.sample.signals.tone_key_value(scope, index)
            } else if scope == Some(0) {
                self.signal(index)
            } else {
                part.primary_pin.map_or(Signal::Z, at)
            };
            let bus_port_width = if thick_buses && (node.kind.source() || node.kind.sink()) {
                scope.zip(part.primary_pin)
                    .and_then(|(scope, pin)| self.sample.signals.scoped_width(scope, pin))
                    .filter(|&bits| bits > 1)
                    .map(|_| bus_weight)
            } else {
                None
            };
            let style = paint::NodeStyle {
                selected,
                ghost: false,
                show_symbol_labels: self.panels.show_symbol_labels,
                center_pin_leads: thick_buses,
                bus_port_width,
            };
            if overview {
                let body = view.project_rect(part.body.translate(offset));
                let fill = if node.kind.source() || node.kind.sink() {
                    signal_color(signal).gamma_multiply(0.60)
                } else {
                    DIM.gamma_multiply(0.80)
                };
                painter.rect_filled(body.expand(0.7), 1.2, fill);
            } else if matches!(node.kind, Kind::Analog(_)) {
                let shifted = View {
                    origin: view.origin + offset * view.zoom,
                    zoom: view.zoom,
                };
                let sample = self.sample.analog.as_ref();
                let position = sample
                    .and_then(|sample| sample.switches.get(index))
                    .copied()
                    .flatten()
                    .unwrap_or(node.initial);
                let measurement = sample
                    .and_then(|sample| sample.part_reading(index, node))
                    .map(|(_, value)| value);
                paint::analog_node(
                    painter,
                    &shifted,
                    node,
                    selected,
                    position,
                    measurement,
                    |pin, point| {
                        let phase = if electrons {
                            sample.and_then(|sample| {
                                self.electron_display.pin_phase(sample, index, pin)
                            })
                        } else {
                            None
                        };
                        (wire_color(point, Signal::Z), phase)
                    },
                );
                if node.kind == Kind::Analog(crate::analog::Part::CrtDisplay)
                    && let Some(frame) = sample.and_then(|sample| sample.raster(index))
                {
                    let texture = self.pixel_texture(painter, (0, index), frame.size, &frame.pixels);
                    paint::crt_screen(painter, &shifted, node, texture, frame.size);
                }
            } else if delta != Point::default() {
                let mut moved = node.clone();
                moved.pos = moved.pos + delta;
                paint::node(painter, view, &moved, signal, style, |point| {
                    at(point - delta)
                });
                if node.kind == Kind::MatrixDisplay
                    && let Some(scope) = scope
                {
                    self.paint_matrix(painter, view, &moved, scope, index);
                }
            } else {
                paint::node(painter, view, node, signal, style, at);
                if matches!(node.kind, Kind::Terminal | Kind::ParallelTerminal)
                    && let Some(terminal) =
                        scope.and_then(|scope| self.sample.signals.terminal(scope, index))
                {
                    paint::terminal_content(painter, view, node, &terminal.screen);
                }
                if node.kind == Kind::MatrixDisplay
                    && let Some(scope) = scope
                {
                    self.paint_matrix(painter, view, node, scope, index);
                }
                if node.kind.register_view() && node.package().is_none() && view.zoom >= 0.65 {
                    let value = if node.kind.writable_memory() {
                        scope
                            .and_then(|scope| self.sample.signals.register_words(scope, index))
                            .map(|words| {
                                if let Some(address) = words.last_write {
                                    format!("R{address} {}", node.format_signal(words.get(address)))
                                } else {
                                    format!("{} words", words.len())
                                }
                            })
                    } else {
                        Some(node.format_signal(signal))
                    };
                    if let Some(value) = value {
                        paint::register_badge(painter, view, node, &value);
                    }
                }
            }
        }
    }

    fn paint_matrix(
        &self,
        painter: &Painter,
        view: &View,
        node: &Node,
        scope: usize,
        index: usize,
    ) {
        let Some(pixels) = self.sample.signals.matrix_pixels(scope, index) else {
            return;
        };
        let size = [
            usize::from(node.matrix.width),
            usize::from(node.matrix.height),
        ];
        if pixels.len() != size[0] * size[1] {
            return;
        }
        let texture = self.pixel_texture(painter, (scope, index), size, pixels);
        paint::matrix_screen(painter, view, node, texture);
    }

    fn pixel_texture(
        &self,
        painter: &Painter,
        key: (usize, usize),
        size: [usize; 2],
        pixels: &Arc<Vec<u32>>,
    ) -> egui::TextureId {
        let image = || {
            egui::ColorImage::new(
                size,
                pixels
                    .iter()
                    .map(|&pixel| {
                        let [_, r, g, b] = pixel.to_be_bytes();
                        Color32::from_rgb(r, g, b)
                    })
                    .collect(),
            )
        };
        let mut textures = self.matrix_textures.borrow_mut();
        let texture = textures
            .entry(key)
            .or_insert_with(|| MatrixTexture {
                pixels: Arc::downgrade(pixels),
                handle: painter.ctx().load_texture(
                    "Display pixels",
                    image(),
                    egui::TextureOptions::NEAREST,
                ),
            });
        if texture.pixels.as_ptr() != Arc::as_ptr(pixels) {
            texture.handle.set(image(), egui::TextureOptions::NEAREST);
            texture.pixels = Arc::downgrade(pixels);
        }
        texture.handle.id()
    }

    fn navigation_map(&mut self, ui: &mut Ui, painter: &Painter, canvas: Rect, map: Rect) {
        let bounds = self.visible_scene().bounds;
        if !bounds.is_finite() || bounds.is_negative() {
            return;
        }
        let bounds = bounds.expand(16.0);
        let inner = Rect::from_min_max(map.min + vec2(8.0, 25.0), map.max - vec2(8.0, 8.0));
        let scale = (inner.width() / bounds.width()).min(inner.height() / bounds.height());
        let origin = inner.center() - bounds.center().to_vec2() * scale;
        let map_view = View {
            origin,
            zoom: scale,
        };
        let response = ui.interact(map, ui.id().with("navigation map"), Sense::click_and_drag());
        if let Some(pointer) = response
            .interact_pointer_pos()
            .filter(|p| inner.contains(*p))
            && (response.clicked_by(PointerButton::Primary)
                || response.dragged_by(PointerButton::Primary))
        {
            self.fit = false;
            self.pan = -((pointer - origin) / scale) * self.zoom;
            ui.ctx().request_repaint();
        }
        response
            .on_hover_text("Click or drag to move the viewport")
            .context_menu(|ui| {
                if ui.button("Fit to circuit").clicked() {
                    self.fit = true;
                    ui.close();
                }
                if ui.button("Hide navigation map").clicked() {
                    self.panels.map = false;
                    ui.close();
                }
            });
        painter.rect(map, 8.0, TOP, Stroke::new(1.0, BORDER), StrokeKind::Inside);
        label(
            painter,
            map.min + vec2(9.0, 7.0),
            Align2::LEFT_TOP,
            "Navigation map",
            10.5,
            MUTED,
        );
        let map_painter = painter.with_clip_rect(inner);
        let scene = self.visible_scene();
        let mesh = scene.map_mesh(&map_painter, self.visible_circuit(), &map_view);
        let half = canvas.size() / self.zoom * scale / 2.0;
        let current = Rect::from_center_size(origin - self.pan / self.zoom * scale, half * 2.0);
        let clipped = current.intersect(inner);
        if !clipped.is_negative() {
            map_painter.rect_filled(clipped, 2.0, MINT.gamma_multiply(0.11));
        }
        if !mesh.is_empty() {
            map_painter.add(egui::Shape::Mesh(mesh));
        }
        if !clipped.is_negative() {
            painter.rect_stroke(
                clipped,
                2.0,
                Stroke::new(1.0, MINT.gamma_multiply(0.78)),
                StrokeKind::Inside,
            );
        } else {
            let nearest = current.center().clamp(inner.min, inner.max);
            map_painter.circle_filled(
                nearest.clamp(inner.min + vec2(3.0, 3.0), inner.max - vec2(3.0, 3.0)),
                2.8,
                MINT,
            );
        }
    }

    fn canvas_controls_menu(&mut self, ui: &mut Ui) {
        if self.circuit.analog.is_some() {
            self.analog_signal_display(ui);
            ui.separator();
        }
        if ui.button("Hide canvas controls").clicked() {
            self.panels.controls = false;
            ui.close();
        }
    }

    fn canvas_footer(&mut self, ui: &mut Ui, painter: &Painter, rect: Rect, nav: Rect) {
        ui.interact(nav, ui.id().with("canvas controls options"), Sense::click())
            .context_menu(|ui| self.canvas_controls_menu(ui));
        let legend_left = rect.left() + 17.0;
        let legend = Rect::from_min_size(pos2(legend_left, nav.top()), vec2(244.0, nav.height()));
        if legend.right() + 8.0 < nav.left() {
            ui.interact(legend, ui.id().with("legend options"), Sense::click())
                .context_menu(|ui| self.canvas_controls_menu(ui));
            painter.rect(
                legend,
                7.0,
                TOP,
                Stroke::new(1.0, BORDER),
                StrokeKind::Inside,
            );
            let analog = self.circuit.analog.is_some();
            let electrons = analog && self.electron_display.enabled;
            let entries: &[(f32, Color32, &str)] =
                if electrons && self.electron_display.show_voltage {
                    &[
                        (13.0, ORANGE, "Negative"),
                        (78.0, DIM, "0 V"),
                        (121.0, MINT, "Positive"),
                        (184.0, BLUE, "Flow"),
                    ]
                } else if electrons {
                    &[(13.0, BLUE, "Dots show current")]
                } else if analog {
                    &[
                        (13.0, ORANGE, "Negative"),
                        (93.0, DIM, "0 V"),
                        (152.0, MINT, "Positive"),
                    ]
                } else {
                    &[
                        (13.0, MINT, "1 High"),
                        (77.0, BLUE, "0 Low"),
                        (135.0, DIM, "Z Floating"),
                        (213.0, RED, "!"),
                    ]
                };
            for &(x, tint, title) in entries {
                let point = pos2(legend.left() + x, legend.center().y);
                if electrons && tint == BLUE {
                    painter.circle_filled(point + vec2(5.0, 0.0), 2.2, tint);
                } else {
                    painter.line_segment([point, point + vec2(10.0, 0.0)], Stroke::new(2.0, tint));
                }
                label(
                    painter,
                    point + vec2(15.0, 0.0),
                    Align2::LEFT_CENTER,
                    title,
                    11.5,
                    MUTED,
                );
            }
        }
        painter.rect(nav, 7.0, TOP, Stroke::new(1.0, BORDER), StrokeKind::Inside);
        mono(
            painter,
            pos2(nav.left() + 52.0, nav.center().y),
            Align2::CENTER_CENTER,
            &format!("{}%", (self.zoom * 100.0).round() as u32),
            12.5,
            TEXT,
        );
        let (zoom_out, zoom_in) = if cfg!(target_os = "macos") {
            ("Zoom out (⌘−)", "Zoom in (⌘+)")
        } else {
            ("Zoom out (Ctrl+−)", "Zoom in (Ctrl++)")
        };
        for (offset, symbol, tip) in [
            (17.0, Icon::Minus, zoom_out),
            (85.0, Icon::Plus, zoom_in),
            (109.0, Icon::Fit, "Fit to circuit (0)"),
        ] {
            let center = pos2(nav.left() + offset, nav.center().y);
            let rect_button = Rect::from_center_size(center, vec2(25.0, 26.0));
            let res = ui.interact(rect_button, ui.id().with(tip), Sense::click());
            if res.hovered() {
                painter.rect_filled(rect_button, 4.0, SURFACE);
            }
            icon(painter, center, 16.0, MUTED, symbol);
            let res = res.on_hover_text(tip);
            if res.clicked() {
                match symbol {
                    Icon::Minus => self.zoom_centered(1.0 / 1.2),
                    Icon::Plus => self.zoom_centered(1.2),
                    Icon::Fit => self.fit = true,
                    _ => {}
                }
            }
            res.context_menu(|ui| self.canvas_controls_menu(ui));
        }
    }
}

#[cfg(test)]
mod tests;
