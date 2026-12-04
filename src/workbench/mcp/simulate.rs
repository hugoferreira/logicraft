//! Tools that run the simulation, drive its inputs, and read its signals.
use super::{
    Args, Reply, flag, index_or, integer, integration_id, kernel_id, node_index, point,
    signal_value, text,
};
use crate::analog::{Integration, Part as AnalogPart, Settings, TraceTarget, format_quantity};
use crate::circuit::{ButtonMode, Kind, Point, Signal, mask};
use crate::keypad::{KEY_BITS, KeypadMode};
use crate::runtime::Command;
use crate::sim::Kernel;
use crate::terminal::KeyboardMode;
use crate::workbench::{Workbench, keycapture};
use eframe::egui;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

const MAX_STEPS: usize = 100_000;

#[derive(Clone)]
struct SignalProbes {
    components: Option<Vec<usize>>,
    points: Vec<Point>,
    wires: Vec<(usize, Point)>,
}

impl SignalProbes {
    fn needs_flow(&self, editor: &Workbench) -> bool {
        !self.wires.is_empty() && !editor.analog_flow_sampling
    }
}

struct ClockStep {
    instance: Arc<[usize]>,
    node: usize,
    edge_high: Option<bool>,
}

impl ClockStep {
    fn toggle(&self, when_high: Option<bool>) -> Command {
        Command::StepClock {
            instance: self.instance.clone(),
            node: self.node,
            when_high,
        }
    }

    fn advance(&self, editor: &mut Workbench) {
        // Leave the requested level first if necessary, then advance to it.
        if self.edge_high.is_some() {
            editor.command(self.toggle(self.edge_high));
        }
        editor.command(self.toggle(None));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PressAction {
    Click,
    Press,
    Release,
}

impl PressAction {
    fn parse(action: &str) -> Result<Self, String> {
        match action {
            "click" => Ok(Self::Click),
            "press" => Ok(Self::Press),
            "release" => Ok(Self::Release),
            _ => Err(format!(
                "action must be click, press or release, not `{action}`"
            )),
        }
    }
}

impl Workbench {
    pub(super) fn tool_mount_sd_image(&mut self, a: &Args) -> Reply {
        if self.view_scope().is_none() && (!self.settle() || self.view_scope().is_none()) {
            return Err("The active subcircuit is not running.".into());
        }
        let circuit = self.visible_circuit();
        let component = node_index(
            a.get("component").ok_or("Missing `component`.")?,
            circuit.nodes.len(),
        )?;
        let card = &circuit.nodes[component];
        if card.kind != Kind::SdCard {
            return Err(format!("Component {component} is not an SD card."));
        }
        let path = text(a, "path")?;
        if path.is_some() {
            self.root_editable()?;
        }
        let image = path.unwrap_or(&card.sd_card.image);
        if !Path::new(image).is_absolute() {
            return Err("Choose an absolute SD image path before inserting the card.".into());
        }
        if image.contains('\0') {
            return Err("An SD image path cannot contain a NUL character.".into());
        }
        let image = image.to_owned();
        let capacity_mib = card.sd_card.size_mib;
        let path_changed = image != card.sd_card.image;
        if path_changed {
            let mut replacement = card.clone();
            replacement.sd_card.image.clone_from(&image);
            self.edit_node(component, replacement);
            self.property = None;
        }
        self.insert_sd_image(image.clone());
        if !self.settle() {
            return Err("The simulation worker has not confirmed SD image insertion yet.".into());
        }
        let scope = self.view_scope().ok_or("The active subcircuit is not running.")?;
        let signals = &self.sample.signals;
        if !signals.sd_image_mounted(&image) {
            return Err("The simulation worker did not insert the SD image.".into());
        }
        Ok(json!({
            "component": component,
            "path": image,
            "capacity_mib": capacity_mib,
            "inserted": true,
            "path_changed": path_changed,
            "storage_error": signals.sd_card_error(scope, component),
        }))
    }

    fn simulation_summary(&mut self) -> Value {
        let current = self.settle();
        let sample = current.then_some(self.sample.as_ref());
        simulation_values(self.circuit(), self.running, self.kernel, sample)
    }

    pub(super) fn tool_set_simulation(&mut self, a: &Args) -> Reply {
        use crate::runtime::SAMPLE_RATES_HZ;

        let kernel = if let Some(kernel) = text(a, "kernel")? {
            if self.circuit().analog.is_some() {
                return Err("`kernel` applies to digital circuits".into());
            }
            Some(match kernel {
                "changedSignals" => Kernel::Dirty,
                "combinationalPlan" => Kernel::Planned,
                "fullScan" => Kernel::FullScan,
                other => {
                    return Err(format!(
                        "kernel must be changedSignals, combinationalPlan or fullScan, not `{other}`"
                    ));
                }
            })
        } else {
            None
        };
        let integration = text(a, "integration")?;
        let step = a.get("step_ns").filter(|value| !value.is_null());
        let analog = if integration.is_some() || step.is_some() {
            self.root_editable()?;
            let mut settings = self
                .circuit()
                .analog
                .ok_or("`integration` and `step_ns` apply to analog circuits")?;
            if let Some(integration) = integration {
                settings.integration = match integration {
                    "trapezoidal" => Integration::Trapezoidal,
                    "backwardEuler" => Integration::BackwardEuler,
                    "hybrid" => Integration::ExactRcRl,
                    other => {
                        return Err(format!(
                            "integration must be trapezoidal, backwardEuler or hybrid, not `{other}`"
                        ));
                    }
                };
            }
            if let Some(step) = step {
                let range = Settings::STEP_RANGE;
                settings.step_ns = u32::try_from(integer(step, "`step_ns`")?)
                    .ok()
                    .filter(|step| range.contains(step))
                    .ok_or_else(|| {
                        format!("step_ns must be {} to {}", range.start(), range.end())
                    })?;
            }
            Some(settings)
        } else {
            None
        };
        let refresh = a
            .get("display_refresh_hz")
            .filter(|value| !value.is_null())
            .map(|value| {
                u32::try_from(integer(value, "`display_refresh_hz`")?)
                    .ok()
                    .filter(|hz| SAMPLE_RATES_HZ.contains(hz))
                    .ok_or_else(|| {
                        format!("`display_refresh_hz` must be one of {SAMPLE_RATES_HZ:?}")
                    })
            })
            .transpose()?;

        if let Some(kernel) = kernel
            && kernel != self.kernel
        {
            self.kernel = kernel;
            self.command(Command::SetKernel(kernel));
        }
        if let Some(settings) = analog
            && Some(settings) != self.circuit().analog
        {
            self.edit(|circuit| circuit.analog = Some(settings));
        }
        if let Some(hz) = refresh {
            self.set_display_refresh_rate(hz);
        }
        if let Some(running) = a.get("running").and_then(Value::as_bool)
            && running != self.running
        {
            self.toggle_run();
        }
        if flag(a, "restart") {
            self.restart_simulation();
        }
        let mut summary = self.simulation_summary();
        summary["display_refresh_hz"] = json!(self.sample_rate);
        Ok(summary)
    }

    pub(super) fn tool_step(&mut self, a: &Args) -> Reply {
        let count = step_count(a)?;
        let probes = self.observation(a)?;
        let clock = self.step_clock(a)?;
        let temporary_flow = probes
            .as_ref()
            .is_some_and(|probes| probes.needs_flow(self));
        if temporary_flow {
            self.command(Command::ShowAnalogFlow(true));
        }
        if let Some(clock) = clock {
            self.running = false;
            self.rate = Default::default();
            for _ in 0..count {
                clock.advance(self);
            }
        } else {
            for _ in 0..count {
                self.step();
            }
        }
        let mut summary = self.simulation_summary();
        summary["steps"] = json!(count);
        if let Some(probes) = probes {
            summary["observation"] = if summary["sample_current"] == true {
                self.probe_readings(probes).unwrap_or_else(|error| {
                    summary["observation_error"] = json!(error);
                    Value::Null
                })
            } else {
                Value::Null
            };
        }
        if temporary_flow {
            self.command(Command::ShowAnalogFlow(false));
        }
        Ok(summary)
    }

    fn observation(&self, a: &Args) -> Result<Option<SignalProbes>, String> {
        a.get("observe")
            .filter(|value| !value.is_null())
            .map(|value| {
                let selectors = value.as_object().ok_or("`observe` must be an object.")?;
                if let Some(key) = selectors.keys().find(|key| {
                    !matches!(key.as_str(), "components" | "points" | "wire_currents")
                }) {
                    return Err(format!("Unknown observation selector `{key}`."));
                }
                self.signal_probes(selectors)
            })
            .transpose()
    }

    /// Validate every stimulus before pausing or writing any input. There is
    /// one selected transition per row. A stalled runtime returns the prefix
    /// that actually published and identifies the row already queued.
    pub(super) fn tool_stimulus(&mut self, a: &Args) -> Reply {
        if self.circuit().analog.is_some() {
            return Err("Clocked stimuli apply to digital circuits.".into());
        }
        let steps = a.get("steps").and_then(Value::as_array)
            .filter(|steps| (1..=128).contains(&steps.len()))
            .ok_or("Supply 1 to 128 stimulus steps.")?;
        let default_watch = self.observation(a)?;
        let plan = steps.iter().enumerate().map(|(index, step)| {
            let step = step.as_object().ok_or_else(|| format!("Step {index} must be an object."))?;
            if let Some(key) = step.keys().find(|key| !matches!(key.as_str(), "clock" | "edge" | "values" | "observe")) {
                return Err(format!("Unknown field `{key}` in step {index}."));
            }
            let writes = if step.contains_key("values") {
                self.prepare_inputs(step)?
            } else {
                Vec::new()
            };
            let clock = self.step_clock(step)?;
            let watch = self.observation(step)?.or_else(|| default_watch.clone());
            Ok((writes, clock, watch))
        }).collect::<Result<Vec<_>, String>>()?;
        if self.module_view().is_some() {
            self.require_instance_sample()?;
        }
        if self.running {
            self.toggle_run();
        }
        let mut rows = Vec::with_capacity(plan.len());
        for (index, (writes, clock, watch)) in plan.into_iter().enumerate() {
            self.apply_inputs(&writes);
            if let Some(clock) = &clock {
                clock.advance(self);
            }
            if !self.settle() {
                return Ok(json!({"complete": false, "completed": rows.len(), "queued_step": index,
                    "rows": rows, "diagnostic": "Timed out waiting for the queued step. Inspect live state before retrying."}));
            }
            let clock = clock.and_then(|clock| {
                let scope = self.view_scope()?;
                let level = self.sample.signals.scoped_at(scope, self.visible_circuit().nodes[clock.node].pos);
                Some(json!({"component": clock.node, "value": signal_value(level),
                    "edge": if level == Signal::Bits(1,1) { "rising" } else { "falling" }}))
            });
            let observation = watch.map(|probes| self.probe_readings(probes)).transpose()?;
            rows.push(json!({"step":index,"clock":clock,"observation":observation}));
        }
        Ok(json!({"complete":true,"completed":rows.len(),"rows":rows}))
    }

    fn step_clock(&self, a: &Args) -> Result<Option<ClockStep>, String> {
        let edge = text(a, "edge")?;
        let Some(clock) = a.get("clock").filter(|value| !value.is_null()) else {
            if edge.is_some() {
                return Err("`edge` requires a selected `clock`.".into());
            }
            return Ok(None);
        };
        let nodes = &self.visible_circuit().nodes;
        let node = self.visible_component(clock)?;
        if nodes[node].kind != Kind::Clock {
            return Err(format!("Component {node} is not a digital clock."));
        }
        let instance = match self.visible_clock_command(node)? {
            Command::Pulse(_) => Vec::new(),
            Command::InstanceClockPulse { instance, .. } => instance,
            _ => unreachable!(),
        };
        let high = match edge {
            None | Some("either") => None,
            Some("rising") => Some(true),
            Some("falling") => Some(false),
            Some(_) => return Err("`edge` must be rising, falling or either.".into()),
        };
        Ok(Some(ClockStep {
            instance: instance.into(),
            node,
            edge_high: high,
        }))
    }

    fn source_signal(&self, index: usize, value: &Value) -> Result<Signal, String> {
        let node = &self.visible_circuit().nodes[index];
        let bits = node.bits;
        let number = match value {
            Value::String(text) if text.eq_ignore_ascii_case("z") => {
                if !node.can_float() {
                    return Err(format!("component {index} cannot be disconnected (Z)"));
                }
                return Ok(Signal::Z);
            }
            Value::String(text) => {
                crate::circuit::number(text).ok_or_else(|| format!("`{text}` is not a number"))?
            }
            Value::Bool(level) => u64::from(*level),
            other => other.as_u64().ok_or_else(|| {
                format!(
                    "a value is a non-negative integer, a number as text, or \"Z\", not {other}"
                )
            })?,
        };
        if number & !mask(bits) != 0 {
            return Err(format!(
                "{number} does not fit the {bits} bit(s) of component {index}"
            ));
        }
        Ok(Signal::Bits(number, bits))
    }

    /// For W writes, P public ports, B bytes of parsed and formatted strings,
    /// and instance depth D, planning and serialization use expected
    /// O(W + P + B + D) time and space. Propagation is handled by the worker.
    fn prepare_inputs(&self, a: &Args) -> Result<Vec<(usize,Signal)>, String> {
        if self.circuit().analog.is_some() {
            return Err("set_inputs drives digital inputs. Use press for analog switches and update_component for source values.".into());
        }
        let values = a
            .get("values")
            .and_then(Value::as_array)
            .ok_or("`values` must be an array of {component, value}")?;
        let circuit = self.visible_circuit();
        let public_inputs: HashSet<_> = self
            .module_view()
            .into_iter()
            .flat_map(|view| view.parent_driven_nodes())
            .collect();
        let mut writes = Vec::with_capacity(values.len());
        for entry in values {
            let index = self.visible_component(
                entry.get("component").ok_or("each entry needs `component`")?,
            )?;
            let kind = circuit.nodes[index].kind;
            if !matches!(kind, Kind::Input | Kind::DipSwitch) {
                return Err(format!(
                    "component {index} is a {}; set_inputs takes inputs and DIP switches",
                    kind.name()
                ));
            }
            if public_inputs.contains(&index) {
                return Err(format!("The parent drives component {index} through its public input."));
            }
            let value = entry.get("value").ok_or("each entry needs `value`")?;
            writes.push((index, self.source_signal(index, value)?));
        }
        Ok(writes)
    }

    fn apply_inputs(&mut self, writes: &[(usize, Signal)]) {
        if self.module_view().is_some() {
            self.queue_instance_inputs(writes.iter().map(|&(i,s)| (i,Some(s))).collect());
        } else {
            self.set_live_inputs(writes);
        }
    }

    pub(super) fn tool_set_inputs(&mut self, a: &Args) -> Reply {
        let writes = self.prepare_inputs(a)?;
        let in_instance = self.module_view().is_some();
        let mut instance_values = HashMap::new();
        if in_instance {
            self.require_instance_sample()?;
            instance_values.extend(writes.iter().copied());
        }
        self.apply_inputs(&writes);
        let sample_current = self.settle();
        let circuit = self.visible_circuit();
        let unsaved = writes.iter().any(|&(index, signal)| {
            let node = &circuit.nodes[index];
            signal != Signal::Bits(node.initial & mask(node.bits), node.bits)
        });
        let mut reply = json!({
            "set": writes
                .iter()
                .map(|&(index, _)| json!({
                    "component": index,
                    "label": circuit.nodes[index].label,
                    "value": sample_current.then(|| signal_value(if in_instance {
                        instance_values[&index]
                    } else {
                        self.sample.signals.source_value(index)
                    })),
                }))
                .collect::<Vec<_>>(),
            "running": self.running,
            "sample_current": sample_current,
        });
        if in_instance && !writes.is_empty() {
            reply["note"] = json!("These values are live in the instance. Edit the definition to change startup values.");
        } else if unsaved {
            reply["note"] = json!(
                "Live values are not saved with the circuit. To store a starting value, set the \
                 `initial` property with update_component."
            );
        }
        Ok(reply)
    }

    fn require_instance_sample(&mut self) -> Result<(), String> {
        if self.settle() && self.view_scope().is_some() {
            Ok(())
        } else {
            Err("The active subcircuit has no current simulation frame.".into())
        }
    }

    pub(super) fn tool_press(&mut self, a: &Args) -> Reply {
        let circuit = self.visible_circuit();
        let index = node_index(
            a.get("component").ok_or("missing `component`")?,
            circuit.nodes.len(),
        )?;
        let node = &circuit.nodes[index];
        let kind = node.kind;
        let nested = self.module_view().is_some();
        let toggle_bits = node.toggle_bit_count();
        let action_name = text(a, "action")?.unwrap_or("click");
        if nested && toggle_bits.is_some() && action_name != "click" {
            return Err("Use `click` to toggle a switch or bus keypad key.".into());
        }
        let action = PressAction::parse(action_name)?;
        let bit = a
            .get("bit")
            .filter(|value| !value.is_null())
            .map(|value| integer(value, "`bit`"))
            .transpose()?;
        let bit = if let Some(limit) = toggle_bits.filter(|_| nested) {
            let bit = bit.ok_or("name the switch or key with `bit`")?;
            if !(0..i64::from(limit)).contains(&bit) {
                return Err(format!(
                    "`bit` must be between 0 and {}.",
                    limit.saturating_sub(1)
                ));
            }
            Some(bit as u8)
        } else {
            bit.map(|bit| u8::try_from(bit).map_err(|_| "`bit` is out of range".to_owned()))
                .transpose()?
        };
        let scoped_output = if nested {
            node.positioned_pins()
                .find(|(pin, _)| pin.output)
                .map(|(_, point)| point)
        } else {
            None
        };
        let require_click = || {
            if action == PressAction::Click {
                Ok(())
            } else {
                Err(format!(
                    "Use `click` for component {index} ({}).",
                    kind.name()
                ))
            }
        };
        let did = match kind {
            Kind::Analog(AnalogPart::PushSwitch) => {
                self.root_editable()?;
                if action != PressAction::Release {
                    self.command(Command::AnalogSwitchPressed(index, true));
                }
                if action != PressAction::Press {
                    self.command(Command::AnalogSwitchPressed(index, false));
                }
                "switch"
            }
            Kind::Analog(part) if node.analog.toggle_positions(part) > 0 => {
                self.root_editable()?;
                require_click()?;
                self.command(Command::ToggleAnalogSwitch(index));
                "switch"
            }
            Kind::Clock => {
                if nested && action != PressAction::Click {
                    return Err(format!("Use `click` for component {index} (Clock)."));
                }
                require_click()?;
                if nested && !self.settle() {
                    return Err("The active subcircuit has no current simulation frame.".into());
                }
                let command = self.visible_clock_command(index)?;
                if nested {
                    scoped_output.ok_or("The clock has no output pin.")?;
                }
                self.command(command);
                "clock pulse"
            }
            Kind::DigitKeypad if node.keypad_mode == KeypadMode::Tone => {
                if nested {
                    self.require_instance_sample()?;
                    scoped_output.ok_or("The tone keypad has no output pin.")?;
                }
                self.trigger_tone_key(index, action, bit)?;
                "tone key"
            }
            _ if let Some(limit) = toggle_bits => {
                require_click()?;
                let bit = bit.ok_or("name the switch or key with `bit`")?;
                if bit >= limit {
                    return Err(format!("`bit` must be below {limit}"));
                }
                if nested {
                    self.require_instance_sample()?;
                    scoped_output.ok_or("The control has no output pin.")?;
                }
                self.toggle_visible_bit(index, bit);
                "toggle"
            }
            Kind::Input => {
                if nested {
                    if action != PressAction::Click {
                        return Err("Use `click` to toggle a one-bit input.".into());
                    }
                    if self
                        .module_view()
                        .is_some_and(|view| view.drives_from_parent(index))
                    {
                        return Err(format!(
                            "The parent drives component {index} through its public input."
                        ));
                    }
                } else {
                    require_click()?;
                }
                if node.bits != 1 {
                    return Err("Use `set_inputs` to drive an input wider than one bit.".into());
                }
                if nested {
                    scoped_output.ok_or("The input has no output pin.")?;
                    self.require_instance_sample()?;
                }
                self.toggle_visible_input(index);
                "toggle"
            }
            kind if kind.button() => {
                let hold = node.button.mode == ButtonMode::Hold;
                if nested {
                    self.require_instance_sample()?;
                }
                let instance = self.module_view().map(|view| view.path.clone());
                self.command(Self::button_command(
                    instance.clone(),
                    index,
                    action != PressAction::Release,
                ));
                if action == PressAction::Click && hold {
                    self.settle();
                    self.command(Self::button_command(instance, index, false));
                }
                "button"
            }
            other => {
                if nested {
                    self.root_editable()?;
                }
                return Err(format!(
                    "component {index} is a {}; press works on buttons, clocks, inputs, DIP switches, keypads and analog switches",
                    other.name()
                ));
            }
        };
        let sample_current = self.settle();
        let mut reply = json!({"component": index, "did": did, "action": action_name, "sample_current": sample_current});
        if !sample_current {
            return Ok(reply);
        }
        if let Some(point) = scoped_output {
            reply["value"] = signal_value(self.visible_signal(point));
        } else if self.circuit().analog.is_none() {
            reply["value"] = signal_value(self.signal(index));
        } else if let Some(position) = self
            .sample
            .analog
            .as_ref()
            .and_then(|sample| sample.switches.get(index).copied().flatten())
        {
            reply["position"] = json!(position);
        }
        Ok(reply)
    }

    fn trigger_tone_key(
        &mut self,
        index: usize,
        action: PressAction,
        bit: Option<u8>,
    ) -> Result<(), String> {
        if bit.is_some_and(|key| key >= KEY_BITS) {
            return Err(format!("`bit` must be below {KEY_BITS}"));
        }
        let instance = self.module_view().map(|view| view.path.clone());
        if action != PressAction::Release {
            let bit = bit.ok_or("name the key with `bit`")?;
            self.command(Self::tone_key_command(instance.clone(), index, Some(bit)));
        }
        if action != PressAction::Press {
            // The runtime gives a short tap its minimum tone duration.
            self.command(Self::tone_key_command(instance, index, None));
        }
        Ok(())
    }

    fn keyboard_target(&self, a: &Args, tool: &str) -> Result<(usize, KeyboardMode), String> {
        let circuit = self.visible_circuit();
        let index = node_index(
            a.get("component").ok_or("missing `component`")?,
            circuit.nodes.len(),
        )?;
        let node = &circuit.nodes[index];
        let mode = match node.kind {
            Kind::Terminal if node.terminal.tx => KeyboardMode::Uart,
            Kind::Keyboard => node.terminal.keyboard_mode,
            Kind::Terminal => {
                return Err(format!(
                    "terminal {index} has no transmit pin; set `tx` to true to type into it"
                ));
            }
            other => {
                return Err(format!(
                    "component {index} is a {}; {tool} takes a keyboard or a terminal",
                    other.name()
                ));
            }
        };
        Ok((index, mode))
    }

    fn require_active_keyboard(&mut self) -> Result<(), String> {
        if self.module_view().is_some() {
            self.require_current_sample()?;
            if self.view_scope().is_none() {
                return Err("The active subcircuit instance is not simulated.".into());
            }
        }
        Ok(())
    }

    // Translate N characters in O(N) time and O(1) auxiliary space for physical
    // keyboards, plus the cost of two simulation synchronizations per keystroke.
    // UART text is sent as a single O(N)-byte buffer.
    pub(super) fn tool_type_text(&mut self, a: &Args) -> Reply {
        let (index, mode) = self.keyboard_target(a, "type_text")?;
        let typed = text(a, "text")?.ok_or("missing `text`")?;
        if mode != KeyboardMode::Uart
            && let Some(character) = typed
                .chars()
                .find(|&character| key_for(character).is_none())
        {
            return Err(format!(
                "`{character}` has no key on this keyboard; UART keyboards accept any ASCII text"
            ));
        }
        self.require_active_keyboard()?;
        self.release_keyboard();
        let mut capture = keycapture::Capture::new(index, mode, egui::Rect::EVERYTHING);
        let mut sent = 0;
        if mode == KeyboardMode::Uart {
            let output = capture.handle(
                &[egui::Event::Text(typed.to_owned())],
                egui::Modifiers::NONE,
            );
            sent = output.bytes.len();
            self.send_keys(index, output);
        } else {
            for (key, modifiers) in typed.chars().filter_map(key_for) {
                sent += self.send_keystroke(&mut capture, key, modifiers);
            }
        }
        let sample_current = self.settle();
        Ok(json!({"component": index, "characters": typed.chars().count(), "bytes_sent": sent,
            "sample_current": sample_current}))
    }

    pub(super) fn tool_press_key(&mut self, a: &Args) -> Reply {
        let (index, mode) = self.keyboard_target(a, "press_key")?;
        let name = text(a, "key")?.ok_or("missing `key`")?;
        let key = egui::Key::from_name(name).ok_or_else(|| format!("unknown key `{name}`"))?;
        let flags = a.get("modifiers").and_then(Value::as_object);
        let held = |name| flags.is_some_and(|flags| flag(flags, name));
        let modifiers = egui::Modifiers {
            shift: held("shift"),
            ctrl: held("ctrl"),
            alt: held("alt"),
            mac_cmd: held("super"),
            ..egui::Modifiers::NONE
        };
        if !keycapture::supports_keystroke(mode, key, modifiers) {
            return Err(format!(
                "`{name}` does not send a key event to this keyboard or terminal."
            ));
        }
        self.require_active_keyboard()?;
        self.release_keyboard();
        let mut capture = keycapture::Capture::new(index, mode, egui::Rect::EVERYTHING);
        let sent = self.send_keystroke(&mut capture, key, modifiers);
        Ok(json!({"component": index, "key": key.name(), "bytes_sent": sent}))
    }

    fn send_keystroke(
        &mut self,
        capture: &mut keycapture::Capture,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) -> usize {
        let mut sent = 0;
        for pressed in [true, false] {
            let event = egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            };
            let held = if pressed {
                modifiers
            } else {
                egui::Modifiers::NONE
            };
            let output = capture.handle(&[event], held);
            if !output.bytes.is_empty() || output.matrix.is_some() {
                sent += output.bytes.len();
                self.send_keys(capture.index, output);
                self.settle();
            }
        }
        sent
    }

    fn node_reading(&self, index: usize, scope: usize) -> Value {
        let node = &self.visible_circuit().nodes[index];
        let mut reading = json!({
            "component": index,
            "kind": crate::format::kind_id(node.kind),
            "label": node.label,
        });
        if let Some(sample) = &self.sample.analog {
            if let Some((unit, value)) = sample.part_reading(index, node) {
                reading["reading"] =
                    json!({"value": value, "unit": unit, "text": format_quantity(value, unit)});
            }
            if let Some(current) = sample.measurement(TraceTarget::Current(index)) {
                reading["current_a"] = json!(current);
            }
            if let Some(position) = sample.switches.get(index).copied().flatten() {
                reading["position"] = json!(position);
            }
            reading["pins"] = node
                .positioned_pins()
                .map(|(pin, at)| {
                    json!({
                        "name": node.pin_name(&pin),
                        "at": [at.0, at.1],
                        "voltage": sample.voltage(at),
                    })
                })
                .collect();
        } else {
            let signal = if self.module_view().is_some() {
                let scene = self.visible_scene();
                let signal_at = |at| self.sample.signals.scoped_at(scope, at);
                // The scene caches pin positions. P pins take expected O(P)
                // time and O(P) reply space, using the one resolved instance.
                reading["pins"] = scene
                    .pins(index)
                    .iter()
                    .enumerate()
                    .map(|(slot, (pin, at))| {
                        json!({
                            "pin": slot,
                            "name": node.pin_name(pin),
                            "at": [at.0, at.1],
                            "value": signal_value(signal_at(*at)),
                        })
                    })
                    .collect();
                scene.parts[index].primary_pin.map_or(Signal::Z, signal_at)
            } else {
                self.signal(index)
            };
            reading["value"] = signal_value(signal);
            if matches!(signal, Signal::Bits(_, _)) {
                reading["shown"] = json!(node.format_signal(signal));
            }
        }
        reading
    }

    fn point_reading(&self, at: Point, scope: usize) -> Value {
        let mut reading = json!({"at": [at.0, at.1]});
        if let Some(sample) = &self.sample.analog {
            reading["voltage"] = json!(sample.voltage(at));
            return reading;
        }
        match self.sample.signals.read_net(scope, at) {
            Some(net) => {
                reading["value"] = signal_value(net.signal());
                reading["net"] = json!(net.index);
                let widths: Vec<u8> = net.widths().collect();
                reading["widths"] = json!(widths);
                if let Some(issue) = net.issue() {
                    reading["issue"] = json!(issue);
                }
            }
            None => reading["note"] = json!("No pin or wire carries a signal at this point."),
        }
        reading
    }

    // Validate P probes in O(P) time and auxiliary space. Each wire is indexed directly.
    fn wire_current_probes(&self, a: &Args) -> Result<Vec<(usize, Point)>, String> {
        let Some(value) = a.get("wire_currents").filter(|value| !value.is_null()) else {
            return Ok(Vec::new());
        };
        let probes = value.as_array().ok_or("`wire_currents` must be an array.")?;
        if !probes.is_empty() && self.circuit().analog.is_none() {
            return Err("Wire current is available only in an analog circuit.".into());
        }
        probes
            .iter()
            .map(|probe| {
                let wire_id = probe.get("wire").ok_or("Each wire current needs `wire`.")?;
                let index = node_index(wire_id, self.circuit().wires.len())
                    .map_err(|_| format!("No wire {wire_id} in the circuit."))?;
                let wire = self.circuit().wires[index];
                let at = point(probe.get("at").ok_or("Each wire current needs `at`.")?)?;
                if !wire.contains(at) {
                    return Err(format!("Point [{}, {}] is not on wire {index}.", at.0, at.1));
                }
                Ok((index, at))
            })
            .collect()
    }

    fn signal_probes(&self, a: &Args) -> Result<SignalProbes, String> {
        let components = self.component_indices(a, "components")?;
        let points = a
            .get("points")
            .filter(|value| !value.is_null())
            .map(|value| {
                value
                    .as_array()
                    .ok_or("`points` must be an array.")?
                    .iter()
                    .map(|value| self.endpoint(value))
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?
            .unwrap_or_default();
        let wires = self.wire_current_probes(a)?;
        Ok(SignalProbes {
            components,
            points,
            wires,
        })
    }

    fn probe_readings(&self, probes: SignalProbes) -> Reply {
        if !probes.wires.is_empty() && self.sample.analog.is_none() {
            return Err("The simulation worker has not published the wire currents yet.".into());
        }
        let scope = self
            .view_scope()
            .ok_or("this subcircuit is not simulated")?;
        Ok(self.signal_readings(scope, probes.components, &probes.points, &probes.wires))
    }

    pub(super) fn tool_read_signals(&mut self, a: &Args) -> Reply {
        let probes = self.signal_probes(a)?;
        let temporary_flow = probes.needs_flow(self);
        if temporary_flow {
            self.command(Command::ShowAnalogFlow(true));
        }
        let reply = self
            .require_current_sample()
            .and_then(|()| self.probe_readings(probes));
        if temporary_flow {
            self.command(Command::ShowAnalogFlow(false));
        }
        reply
    }

    fn signal_readings(
        &self,
        scope: usize,
        listed: Option<Vec<usize>>,
        points: &[Point],
        wires: &[(usize, Point)],
    ) -> Value {
        let analog = self.circuit().analog.is_some();
        let nodes = match listed {
            Some(nodes) => nodes,
            None if !points.is_empty() || !wires.is_empty() => Vec::new(),
            None if analog => (0..self.circuit().nodes.len())
                .filter(|&index| {
                    self.sample.analog.as_ref().is_some_and(|sample| {
                        sample
                            .part_reading(index, &self.circuit().nodes[index])
                            .is_some()
                    })
                })
                .collect(),
            None => self.visible_scene().signals.clone(),
        };
        let mut reply = json!({
            "running": self.running,
            "updates": self.sample.updates,
            "components": nodes.iter().map(|&index| self.node_reading(index, scope)).collect::<Vec<_>>(),
        });
        if let Some(view) = self.module_view() {
            reply["subcircuit_path"] = json!(view.path);
        }
        if !points.is_empty() {
            reply["points"] = points
                .iter()
                .map(|&at| self.point_reading(at, scope))
                .collect();
        }
        if let Some(sample) = &self.sample.analog {
            if !wires.is_empty() {
                // The P probes scan F measured flow segments each, in O(P × F)
                // time and O(P) reply space. Each lookup uses constant scratch.
                reply["wire_currents"] = wires.iter().map(|&(index, at)| {
                    let wire = self.circuit().wires[index];
                    let from = wire.0.min(wire.1);
                    let to = wire.0.max(wire.1);
                    let coordinate = if from.0.abs_diff(to.0) >= from.1.abs_diff(to.1) {
                        at.0
                    } else {
                        at.1
                    };
                    json!({"wire": index, "at": [at.0, at.1],
                        "from": [from.0, from.1], "to": [to.0, to.1],
                        "current_a": sample.wire_current(wire, coordinate as f32),
                        "voltage": sample.voltage(wire.0)})
                }).collect();
            }
            reply["time_s"] = json!(sample.time);
            if let Some(error) = sample.error {
                reply["solver_error"] = json!(error);
            }
        } else if self.sample.signals.oscillating {
            reply["oscillating"] = json!(true);
        }
        reply
    }

    pub(super) fn tool_read_display(&mut self, a: &Args) -> Reply {
        self.require_current_sample()?;
        let circuit = self.visible_circuit();
        let index = node_index(
            a.get("component").ok_or("missing `component`")?,
            circuit.nodes.len(),
        )?;
        let node = &circuit.nodes[index];
        let requested_row = a.get("row").filter(|value| !value.is_null());
        if node.kind == Kind::Analog(crate::analog::Part::CrtDisplay) {
            let [width, height] = node.analog.crt_size();
            let mut reply = json!({
                "component": index, "kind": "crt", "width": width, "height": height,
            });
            let row = requested_row.map(|value| node_index(value, height)).transpose()?;
            let Some(frame) = self
                .sample
                .analog
                .as_ref()
                .and_then(|sample| sample.raster(index))
                .filter(|frame| frame.size == [width, height])
            else {
                reply["ready"] = json!(false);
                return Ok(reply);
            };
            reply["ready"] = json!(true);
            if let Some(row) = row {
                reply["row"] = json!(row);
            }
            let pixels = row.map_or(&frame.pixels[..], |row| {
                &frame.pixels[row * width..(row + 1) * width]
            });
            reply["lit_pixels"] = json!(pixels.iter().filter(|&&pixel| pixel != 0).count());
            if flag(a, "colors") && pixels.len() <= 16_384 {
                reply["rgb"] = json!(
                    pixels
                        .iter()
                        .map(|pixel| format!("{pixel:06x}"))
                        .collect::<Vec<_>>()
                );
            } else if flag(a, "colors") {
                reply["note"] = json!("Specify a row to read RGB values from this frame.");
            }
            return Ok(reply);
        }
        let scope = self
            .view_scope()
            .ok_or("this subcircuit is not simulated")?;
        let signals = &self.sample.signals;
        if let Some(terminal) = signals.terminal(scope, index) {
            let screen = &terminal.screen;
            let lines: Vec<String> = screen
                .cells
                .chunks(screen.columns.max(1))
                .map(|row| {
                    row.iter()
                        .map(|cell| match cell.byte {
                            byte @ 0x20..=0x7e => char::from(byte),
                            _ => ' ',
                        })
                        .collect::<String>()
                        .trim_end()
                        .to_owned()
                })
                .collect();
            let used = lines
                .iter()
                .rposition(|line| !line.is_empty())
                .map_or(0, |last| last + 1);
            return Ok(json!({
                "component": index,
                "kind": "terminal",
                "columns": screen.columns,
                "rows": screen.rows,
                "cursor": [screen.column, screen.row],
                "lines": lines[..used],
            }));
        }
        if node.kind == Kind::MatrixDisplay {
            let width = usize::from(node.matrix.width).max(1);
            let height = usize::from(node.matrix.height);
            let row = requested_row
                .map(|value| {
                    node_index(value, height).map_err(|_| format!("row must be in 0..{height}"))
                })
                .transpose()?;
            let mut reply = json!({
                "component": index,
                "kind": "matrix",
                "width": node.matrix.width,
                "height": node.matrix.height,
                "lit_pixels": 0,
            });
            if let Some(row) = row {
                reply["row"] = json!(row);
            }
            let Some(frame) = signals
                .matrix_pixels(scope, index)
                .filter(|frame| frame.len() == width * height)
            else {
                reply["note"] = json!("The display shows no frame yet.");
                return Ok(reply);
            };
            // With W columns and R requested rows, scanning and encoding the
            // pixels take O(W * R) time and up to O(W * R) output space.
            let pixels = row.map_or(frame.as_slice(), |row| {
                &frame[row * width..(row + 1) * width]
            });
            reply["lit_pixels"] = json!(
                pixels.iter().filter(|&&pixel| pixel & 0x00ff_ffff != 0).count()
            );
            if row.is_some() || (width <= 128 && pixels.len() <= 128 * 128) {
                reply["rows"] = pixels
                    .chunks(width)
                    .map(|row| {
                        row.iter()
                            .map(|&pixel| if pixel & 0x00ff_ffff != 0 { '#' } else { '.' })
                            .collect::<String>()
                    })
                    .collect();
            }
            if flag(a, "colors") {
                reply["rgb"] = pixels
                    .iter()
                    .map(|pixel| format!("{:06x}", pixel & 0x00ff_ffff))
                    .collect();
            }
            return Ok(reply);
        }
        if self.module_view().is_some() {
            return Err("Switch to the main tab to read this component.".into());
        }
        let mut reading = self.node_reading(index, scope);
        reading["note"] = json!("This part has no screen; its value is shown instead.");
        Ok(reading)
    }

    pub(super) fn tool_list_issues(&mut self) -> Reply {
        self.require_current_sample()?;
        let mut issues = Vec::new();
        for (index, node) in self.visible_circuit().nodes.iter().enumerate() {
            let problem = if let Some(error) = &node.module_error {
                Some(error.clone())
            } else if node.kind == Kind::Other {
                Some(format!("unsupported part `{}`", node.original_id))
            } else if node.kind == Kind::Subcircuit && !node.module_usable() {
                Some("the subcircuit definition is unusable".into())
            } else if node.kind == Kind::Clock && node.bits != 1 {
                Some("a clock must be one bit wide".into())
            } else if node.library_options_unsupported() {
                Some("the part uses unsupported options".into())
            } else {
                None
            };
            if let Some(problem) = problem {
                issues.push(json!({"component": index, "label": node.label, "issue": problem}));
            }
        }
        if let Some(sample) = &self.sample.analog {
            if let Some(error) = sample.error {
                issues.push(json!({"issue": error}));
            }
            if sample.floating > 0 {
                issues.push(json!({
                    "issue": format!("{} node(s) have no path to ground", sample.floating),
                }));
            }
        } else {
            let signals = &self.sample.signals;
            if let Some(scope) = self.view_scope() {
                let mut seen = std::collections::HashSet::new();
                let mut note = |at: Point| {
                    if let Some(net) = signals.read_net(scope, at)
                        && let Some(issue) = net.issue()
                        && seen.insert(net.index)
                    {
                        issues.push(json!({"at": [at.0, at.1], "issue": issue}));
                    }
                };
                for at in signals.scoped_conflict_points(scope) {
                    note(at);
                }
                for node in &self.visible_circuit().nodes {
                    for (_, at) in node.positioned_pins() {
                        note(at);
                    }
                }
            } else {
                issues.push(json!({"issue": "The active subcircuit instance is not simulated."}));
            }
            if signals.oscillating {
                issues.push(json!({"issue": "The circuit is oscillating."}));
            }
            if signals.hierarchy_truncated {
                issues.push(
                    json!({"issue": "The subcircuit hierarchy is too deep and was cut off."}),
                );
            }
        }
        // Readability findings are listed apart from the electrical problems
        // that `count` covers.
        let circuit = self.visible_circuit();
        let layout: Vec<_> = crate::workbench::lint::lint(circuit)
            .into_iter()
            .map(|finding| {
                json!({
                    "rule": finding.rule.id(),
                    "level": if finding.rule.is_error() { "error" } else { "warning" },
                    "at": [finding.at.0, finding.at.1],
                    "components": finding.components,
                    "wire": finding.wire,
                    "issue": finding.message,
                })
            })
            .collect();
        let metrics = crate::workbench::lint::metrics(circuit);
        Ok(json!({
            "count": issues.len(),
            "issues": issues,
            "layout": layout,
            "layout_metrics": {
                "bends": metrics.bends,
                "crossings": metrics.crossings,
                "wire_length": metrics.wire_length,
            },
        }))
    }
}

/// The key and shift state that types `character` on a US layout.
fn key_for(character: char) -> Option<(egui::Key, egui::Modifiers)> {
    use egui::{Key, Modifiers};
    let key = match character {
        '\n' | '\r' => Key::Enter,
        '\t' => Key::Tab,
        '\u{8}' => Key::Backspace,
        '\u{1b}' => Key::Escape,
        '\u{7f}' => Key::Delete,
        character if character.is_ascii_graphic() || character == ' ' => {
            const SHIFTED: &str = "~!@#$%^&*()_+{}|:\"<>?";
            const BASE: &[u8; SHIFTED.len()] = b"`1234567890-=[]\\;',./";
            if let Some(index) = SHIFTED.find(character) {
                let key = Key::from_name(char::from(BASE[index]).encode_utf8(&mut [0; 4]))?;
                return Some((key, Modifiers::SHIFT));
            }
            let key = Key::from_name(character.encode_utf8(&mut [0; 4]))?;
            let modifiers = if character.is_ascii_uppercase() {
                Modifiers::SHIFT
            } else {
                Modifiers::NONE
            };
            return Some((key, modifiers));
        }
        _ => return None,
    };
    Some((key, Modifiers::NONE))
}

pub(super) fn simulation_values(
    circuit: &crate::circuit::Circuit,
    running: bool,
    kernel: crate::sim::Kernel,
    sample: Option<&crate::runtime::SimulationFrame>,
) -> Value {
    let sample_current = sample.is_some();
    let mut summary = json!({"running": running, "sample_current": sample_current});
    if let Some(settings) = circuit.analog {
        summary["step_ns"] = json!(settings.step_ns);
        summary["integration"] = json!(integration_id(settings.integration));
    } else {
        summary["kernel"] = json!(kernel_id(kernel));
    }
    if let Some(frame) = sample {
        summary["updates"] = json!(frame.updates);
        if let Some(sample) = &frame.analog {
            summary["time_s"] = json!(sample.time);
            summary["solver_error"] = json!(sample.error);
        } else {
            summary["oscillating"] = json!(frame.signals.oscillating);
        }
    }
    summary
}

pub(super) fn step_count(a: &Args) -> Result<usize, String> {
    Ok(index_or(a, "count", 1)?.clamp(1, MAX_STEPS))
}
