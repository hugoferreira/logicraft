//! Tools for model curves, the truth table, the scope, memories, and the instruction trace.
use super::{Args, Env, Reply, flag, index_or, integer, node_index, required_text, signal_value, text};
use crate::analog::{TRACE_CHANNELS, TraceChannel, TraceTarget};
use crate::circuit::{Kind, Node, Point, Signal, mask};
use crate::rom::RomImage;
use crate::runtime::{Command, MAX_ADDED_NET_TRACES, MAX_HISTORY_LENGTH, SimulationFrame};
use crate::scope::{self, Capture, ScopeView};
use crate::workbench::{
    Analysis, Selected, Tool, Workbench, analog_ui::model_curves, analysis::write_truth_csv,
    document::write_export, memory::Memory,
};
use logicraft_trace::decode::{self, Spi};
use logicraft_trace::measurements::{Sampling, measure};
use serde_json::{Value, json};
use std::sync::Arc;
use std::{
    collections::HashSet,
    ops::Range,
    path::{Path, PathBuf},
};

const MAX_TRUTH_ROWS: usize = 4096;
const MAX_SCOPE_ROWS: usize = 4096;
const MAX_MEMORY_WORDS: usize = 4096;
const MAX_TEXT_BYTES: usize = 256 << 10;

fn export_path(a: &Args) -> Result<&Path, String> {
    let path = Path::new(required_text(a, "path")?);
    if !path.is_absolute() {
        return Err("path must be absolute".into());
    }
    Ok(path)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScopeRange {
    Capture,
    Visible,
    Cursors,
}

// Advances acquisition in O(R) time and O(1) scratch for R samples in
// the live and worker frames. The range indexes the frame held by the view.
fn scope_record<T: Capture>(
    view: &mut ScopeView<T>,
    live: &Arc<T>,
    now: f64,
    selection: ScopeRange,
) -> Result<Range<usize>, String> {
    view.update_capture(live, now);
    if view.waiting_for_trigger() {
        return Err("The scope is waiting for a trigger.".into());
    }
    let length = view.frame(live).sample_count();
    match selection {
        ScopeRange::Capture => Ok(view.export_range(length)),
        ScopeRange::Visible => Ok(view.visible_range(length)),
        ScopeRange::Cursors => view.cursor_range(length)
            .ok_or_else(|| "Place cursors A and B before reading their interval.".into()),
    }
}

fn last_samples(a: &Args, record: &Range<usize>, selection: ScopeRange) -> Result<Range<usize>, String> {
    let default = if selection == ScopeRange::Capture { 64 } else { MAX_SCOPE_ROWS };
    let last = index_or(a, "last", default)?.min(MAX_SCOPE_ROWS);
    Ok(record.end.saturating_sub(last).max(record.start)..record.end)
}

impl Workbench {
    pub(super) fn tool_model_curve(&mut self, env: &Env<'_>, a: &Args) -> Reply {
        let show = flag(a, "show");
        if show && env.headless {
            return Err("`show` requires a window-attached session.".into());
        }
        let circuit = self.visible_circuit();
        let index = node_index(
            a.get("component").ok_or("Missing `component`.")?,
            circuit.nodes.len(),
        )?;
        let model = model_curves::model(&circuit.nodes[index])
            .ok_or_else(|| format!("Component {index} has no configurable model curves."))?;
        let plot = text(a, "plot")?;
        let defaults = serde_json::Map::new();
        let conditions = match a.get("conditions") {
            None | Some(Value::Null) => &defaults,
            Some(value) => value.as_object().ok_or("`conditions` must be an object.")?,
        };
        let reference = flag(a, "reference");
        let (preview, mut reply) = model_curves::evaluate(model, plot, conditions, reference)?;
        if show {
            self.change_tool(Tool::Select);
            self.select(Some(Selected::Node(index)));
            self.finder = None;
            self.signals_tab = false;
            self.panels.inspector = true;
            self.model_curve_request = Some(model_curves::DisplayRequest {
                ctx: env.ctx.clone(),
                preview,
                reference,
            });
        }
        reply["component"] = json!(index);
        reply["shown"] = json!(show);
        Ok(reply)
    }

    pub(super) fn tool_truth_table(&mut self, a: &Args) -> Reply {
        let limit = index_or(a, "limit", 256)?.min(MAX_TRUTH_ROWS);
        let table = self.analyze_visible_truth_table()?;
        let cells = |signals: &[Signal]| -> Vec<String> {
            signals.iter().map(|signal| signal.display()).collect()
        };
        if flag(a, "show") {
            self.set_analysis_mode(Some(Analysis::Truth));
        }
        let mut reply = json!({
            "inputs": table.inputs,
            "outputs": table.outputs,
            "row_count": table.rows.len(),
            "rows": table
                .rows
                .iter()
                .take(limit)
                .map(|(inputs, outputs)| json!([cells(inputs), cells(outputs)]))
                .collect::<Vec<_>>(),
        });
        if let Some(view) = self.module_view() {
            reply["subcircuit_path"] = json!(view.path);
        }
        Ok(reply)
    }

    pub(super) fn tool_export_truth_table(&self, a: &Args) -> Reply {
        let path = export_path(a)?;
        let table = self.analyze_visible_truth_table()?;
        write_export(path, |output| write_truth_csv(&table, output))
            .map_err(|error| error.source.to_string())?;
        Ok(json!({"saved": path, "row_count": table.rows.len(), "format": "csv"}))
    }

    fn scope_channels(&self) -> Value {
        if let Some(sample) = &self.sample.analog {
            let frame = self.analog_timing_view.frame(sample);
            return frame
                .trace_channels
                .iter()
                .enumerate()
                .filter_map(|(slot, channel)| {
                    let channel = channel.as_ref()?;
                    Some(json!({
                        "channel": slot,
                        "label": channel.label,
                        "unit": channel.target.unit(),
                    }))
                })
                .collect();
        }
        let frame = self.timing_view.frame(&self.sample);
        frame
            .trace_channels
            .iter()
            .enumerate()
            .map(|(column, channel)| json!({"channel": column, "label": channel.label, "bits": channel.bits}))
            .collect()
    }

    pub(super) fn tool_scope_configure(&mut self, a: &Args) -> Reply {
        let open = a.get("open").and_then(Value::as_bool);
        let clear = flag(a, "clear");
        let entries = a
            .get("add")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let remove: Vec<usize> = a
            .get("remove")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|slot| {
                usize::try_from(integer(slot, "a channel")?)
                    .map_err(|_| "a channel must be a non-negative integer".to_owned())
            })
            .collect::<Result<_, _>>()?;
        let depth = a.get("depth").filter(|value| !value.is_null());
        if self.circuit().analog.is_some() {
            if depth.is_some() {
                return Err("`depth` applies to the digital scope.".into());
            }
            self.configure_analog_scope(open, clear, &remove, entries)?;
        } else {
            if clear {
                return Err(
                    "Digital traces follow the circuit; only analog traces can be cleared.".into(),
                );
            }
            let depth = depth
                .map(|value| {
                    usize::try_from(integer(value, "`depth`")?)
                        .ok()
                        .filter(|depth| (2..=MAX_HISTORY_LENGTH).contains(depth))
                        .ok_or_else(|| format!("depth must be 2 to {MAX_HISTORY_LENGTH}"))
                })
                .transpose()?;
            self.configure_digital_scope(open, remove, entries, depth)?;
        }
        self.sync_scope_trigger();
        let sample_current = self.settle();
        Ok(self.scope_configuration(sample_current))
    }

    fn scope_configuration(&self, sample_current: bool) -> Value {
        json!({
            "open": self.analysis == Some(Analysis::Timing),
            "channels": sample_current.then(|| self.scope_channels()),
            "sample_current": sample_current,
            "note": if self.circuit().analog.is_some() {
                "Analog traces record while the scope is open."
            } else {
                "The digital scope records inputs, outputs and clocks, plus added nets, while it is open."
            },
        })
    }

    fn configure_analog_scope(
        &mut self,
        open: Option<bool>,
        clear: bool,
        remove: &[usize],
        entries: &[Value],
    ) -> Result<(), String> {
        if remove.iter().any(|&slot| slot >= TRACE_CHANNELS) {
            return Err(format!("channels are 0 to {}", TRACE_CHANNELS - 1));
        }
        let mut additions = Vec::new();
        if !entries.is_empty() {
            if !self.settle() {
                return Err("Timed out waiting for the analog scope channels.".into());
            }
            let sample = self
                .sample
                .analog
                .as_ref()
                .ok_or("The analog scope is unavailable.")?;
            let reset = clear || (open == Some(false) && self.analysis == Some(Analysis::Timing));
            let mut targets = if reset {
                [None; TRACE_CHANNELS]
            } else {
                sample
                    .trace_channels
                    .each_ref()
                    .map(|channel| channel.as_ref().map(|channel| channel.target))
            };
            for &slot in remove {
                targets[slot] = None;
            }
            let nets = sample.voltage_nodes().as_ref();
            for entry in entries {
                let entry = entry
                    .as_object()
                    .ok_or("each added trace must be an object")?;
                let (target, default) = self.analog_scope_target(entry)?;
                let label = text(entry, "label")?.map_or(default, str::to_owned);
                let has_voltage = match target {
                    TraceTarget::Voltage(at) => nets.contains_key(&at),
                    TraceTarget::VoltageBetween(at, minus) => {
                        nets.contains_key(&at) && nets.contains_key(&minus)
                    }
                    TraceTarget::Current(_) => true,
                };
                if !has_voltage {
                    return Err("An analog voltage trace must name a pin or wire endpoint.".into());
                }
                if targets
                    .iter()
                    .flatten()
                    .any(|&other| other.same_signal(target, Some(nets)))
                {
                    continue;
                }
                let slot = targets
                    .iter_mut()
                    .find(|slot| slot.is_none())
                    .ok_or_else(|| {
                        format!("The analog scope holds {TRACE_CHANNELS} traces. Remove one first.")
                    })?;
                *slot = Some(target);
                additions.push(TraceChannel { target, label });
            }
        }

        if let Some(open) = open {
            self.set_analysis_mode(open.then_some(Analysis::Timing));
        }
        if clear {
            self.analog_timing_view.channels_changed();
            self.command(Command::ClearAnalogTraces);
        }
        for &slot in remove {
            self.remove_analog_trace(slot);
        }
        if !entries.is_empty() {
            self.set_analysis_mode(Some(Analysis::Timing));
        }
        for channel in additions {
            self.queue_analog_trace(channel);
        }
        Ok(())
    }

    fn analog_scope_target(&self, entry: &Args) -> Result<(TraceTarget, String), String> {
        let field = |name| entry.get(name).filter(|value| !value.is_null());
        if let Some(index) = field("current") {
            if field("at").is_some() || field("minus").is_some() {
                return Err("Choose a component current or a voltage for each trace.".into());
            }
            let index = node_index(index, self.circuit().nodes.len())?;
            let node = &self.circuit().nodes[index];
            let Kind::Analog(part) = node.kind else {
                return Err(format!("component {index} is not an analog part"));
            };
            if part.current_direction().is_none() {
                return Err(format!("{} has no single branch current", part.name()));
            }
            return Ok((
                TraceTarget::Current(index),
                format!("{} current", node.display_label()),
            ));
        }
        let at = self.endpoint(
            field("at").ok_or("each trace needs `at` (a voltage) or `current` (a component)")?,
        )?;
        if let Some(minus) = field("minus") {
            let minus = self.endpoint(minus)?;
            Ok((
                TraceTarget::VoltageBetween(at, minus),
                format!("V({}, {}) − V({}, {})", at.0, at.1, minus.0, minus.1),
            ))
        } else {
            Ok((TraceTarget::Voltage(at), format!("V({}, {})", at.0, at.1)))
        }
    }

    // With T current channels, R removals and A additions, planning takes
    // expected O(T + R log(R + 1) + A) time and O(T + R + A) space,
    // excluding endpoint pin lookups and the work of applying the commands.
    fn configure_digital_scope(
        &mut self,
        open: Option<bool>,
        mut remove: Vec<usize>,
        entries: &[Value],
        depth: Option<usize>,
    ) -> Result<(), String> {
        let mut additions: Vec<(Point, String)> = Vec::new();
        let (instance, prefix) = self.module_view().map_or_else(
            || (Vec::new(), String::new()),
            |view| {
                (
                    view.path.clone(),
                    format!("{} {:?} · ", self.active_view_label(), view.path),
                )
            },
        );
        if !entries.is_empty() || !remove.is_empty() {
            if !self.settle() {
                return Err("Timed out waiting for the scope channels.".into());
            }
            // Descending indices keep naming the same original channels as earlier removals take effect.
            remove.sort_unstable_by(|a, b| b.cmp(a));
            remove.dedup();
            let mut nets: HashSet<_> = self
                .sample
                .trace_channels
                .iter()
                .filter_map(|channel| channel.added_net())
                .collect();
            for &slot in &remove {
                self.validate_digital_trace_removal(slot)?;
                if let Some(net) = self.sample.trace_channels[slot].added_net() {
                    nets.remove(&net);
                }
            }
            let scope = self.view_scope();
            for entry in entries {
                let entry = entry
                    .as_object()
                    .ok_or("each added trace must be an object")?;
                if ["current", "minus"]
                    .iter()
                    .any(|&key| entry.get(key).is_some_and(|field| !field.is_null()))
                {
                    return Err("A digital trace takes a net point in `at`.".into());
                }
                let at = self.endpoint(entry.get("at").ok_or("each trace needs `at`")?)?;
                let label = text(entry, "label")?
                    .map_or_else(|| format!("Net {}, {}", at.0, at.1), str::to_owned);
                let scope = scope.ok_or("this subcircuit is not simulated")?;
                let net = self
                    .sample
                    .signals
                    .scoped_net(scope, at)
                    .ok_or_else(|| format!("No digital net at [{}, {}].", at.0, at.1))?;
                if nets.insert((scope, net)) {
                    if nets.len() > MAX_ADDED_NET_TRACES {
                        return Err(format!(
                            "The digital scope holds {MAX_ADDED_NET_TRACES} added nets. Remove one first."
                        ));
                    }
                    additions.push((at, format!("{prefix}{label}")));
                }
            }
        }

        if let Some(open) = open {
            self.set_analysis_mode(open.then_some(Analysis::Timing));
        }
        for slot in remove {
            self.queue_digital_trace_removal(slot);
        }
        if !entries.is_empty() {
            self.set_analysis_mode(Some(Analysis::Timing));
        }
        if !additions.is_empty() {
            self.timing_view = scope::TimingView::default();
        }
        for (point, label) in additions {
            self.command(Command::TraceNet {
                instance: instance.clone(),
                point,
                label,
            });
        }
        if let Some(depth) = depth {
            self.timing_view.maintain_history_depth(depth);
            self.command(Command::TraceDepth(depth));
        }
        Ok(())
    }

    fn digital_capture(
        &self,
        a: &Args,
        frame: &SimulationFrame,
        record: Range<usize>,
        selection: ScopeRange,
    ) -> Reply {
        let range = last_samples(a, &record, selection)?;
        let first_update = scope::first_update(frame);
        let mut reply = json!({
            "samples": record.len(),
            "capacity": frame.capacity(),
            "channels": self.scope_channels(),
        });
        match text(a, "format")?.unwrap_or("rows") {
            "rows" => {
                reply["rows"] = frame
                    .trace
                    .range(range.clone())
                    .enumerate()
                    .map(|(offset, row)| {
                        let index = range.start + offset;
                        json!({
                            "update": first_update + index as u64,
                            "time_s": frame.trace_times.get(index),
                            "values": row.iter().map(|signal| signal.display()).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
            }
            "measurements" => {
                reply["measurements"] = frame
                    .channels()
                    .filter(|&(channel, _)| {
                        frame.trigger_unit(channel).is_some()
                            && (selection == ScopeRange::Capture || self.timing_view.is_visible(channel))
                    })
                    .map(|(channel, label)| {
                        let stats = measure(
                            range.clone(),
                            Sampling::Digital,
                            |index| frame.event_time(index),
                            |index| frame.trigger_value(index, channel),
                        );
                        json!({
                            "channel": channel,
                            "label": label,
                            "valid_samples": stats.as_ref().map_or(0, |stats| stats.count),
                            "high_fraction": stats.as_ref().and_then(|stats| stats.high_fraction),
                            "frequency_hz": stats.as_ref().and_then(|stats| stats.frequency),
                        })
                    })
                    .collect();
            }
            "csv" | "vcd" => {}
            other => {
                return Err(format!(
                    "format must be rows, measurements, csv or vcd, not `{other}`"
                ));
            }
        }
        if let Some(decoder) = a.get("decode").and_then(Value::as_object) {
            reply["decoded"] = self.decode(decoder, frame, record)?;
        }
        Ok(reply)
    }

    fn decode(&self, a: &Args, frame: &SimulationFrame, record: Range<usize>) -> Reply {
        let channel = |key: &str| -> Result<Option<usize>, String> {
            let Some(value) = a.get(key).filter(|value| !value.is_null()) else {
                return Ok(None);
            };
            usize::try_from(integer(value, &format!("decode.{key}"))?)
                .ok()
                .filter(|&column| frame.trigger_unit(column).is_some())
                .map(Some)
                .ok_or_else(|| format!("decode.{key} must name a one-bit scope channel"))
        };
        let data = channel("data")?.ok_or("decode needs `data`")?;
        let clock = || channel("clock")?.ok_or("this protocol needs `clock`".to_owned());
        let events = match text(a, "protocol")?.unwrap_or_default() {
            "uart" => {
                let baud = u32::try_from(index_or(a, "baud", 9_600)?).unwrap_or(u32::MAX);
                decode::uart(&frame.trace, &frame.trace_times, data, baud)
            }
            "i2c" => decode::i2c(&frame.trace, data, clock()?),
            "spi" => decode::spi(
                &frame.trace,
                Spi {
                    data,
                    clock: clock()?,
                    select: channel("select")?,
                    falling: flag(a, "falling"),
                    lsb_first: flag(a, "lsb_first"),
                },
            ),
            other => {
                return Err(format!(
                    "decode.protocol must be uart, i2c or spi, not `{other}`"
                ));
            }
        };
        let first_update = scope::first_update(frame);
        Ok(events
            .iter()
            .filter(|event| record.contains(&event.first) && record.contains(&event.last))
            .map(|event| {
                json!({
                    "label": event.label,
                    "error": event.error,
                    "first_update": first_update + event.first as u64,
                    "last_update": first_update + event.last as u64,
                    "time_s": frame.trace_times.get(event.first),
                })
            })
            .collect())
    }

    pub(super) fn tool_scope_read(&mut self, env: &Env<'_>, a: &Args) -> Reply {
        self.require_scope()?;
        self.sync_scope_trigger();
        self.require_current_sample()?;
        let format = text(a, "format")?.unwrap_or("rows");
        let selection = match text(a, "range")? {
            None | Some("capture") => ScopeRange::Capture,
            Some("visible") => ScopeRange::Visible,
            Some("cursors") => ScopeRange::Cursors,
            _ => return Err("`range` must be capture, visible or cursors.".into()),
        };
        if selection != ScopeRange::Capture && matches!(format, "csv" | "vcd") {
            return Err("CSV and VCD use the full scope capture. Select rows or measurements to read an interval.".into());
        }
        let path = text(a, "path")?.map(PathBuf::from);
        if path.as_ref().is_some_and(|path| !path.is_absolute()) {
            return Err("path must be absolute".into());
        }
        let analog = self.sample.analog.clone();
        let now = env.scope_time();
        let mut reply = if let Some(sample) = &analog {
            let record = scope_record(&mut self.analog_timing_view, sample, now, selection)?;
            let frame = self.analog_timing_view.frame(sample);
            let range = last_samples(a, &record, selection)?;
            let slots: Vec<usize> = frame.channels().map(|(slot, _)| slot).collect();
            let mut reply = json!({
                "samples": record.len(),
                "capacity": frame.capacity(),
                "channels": self.scope_channels(),
            });
            match format {
                "rows" => {
                    reply["rows"] = frame
                        .trace
                        .range(range)
                        .map(|row| {
                            json!({
                                "time_s": row.time,
                                "values": slots.iter().map(|&slot| row.values[slot]).collect::<Vec<_>>(),
                            })
                        })
                        .collect();
                }
                "measurements" => {
                    reply["measurements"] = frame
                        .channels()
                        .filter(|&(slot, _)| {
                            selection == ScopeRange::Capture || self.analog_timing_view.is_visible(slot)
                        })
                        .map(|(slot, label)| {
                            let stats = measure(
                                range.clone(),
                                Sampling::Analog,
                                |index| frame.event_time(index),
                                |index| frame.trigger_value(index, slot),
                            );
                            let mut value = json!({
                                "channel": slot,
                                "label": label,
                                "unit": frame.trigger_unit(slot),
                            });
                            if let Some(stats) = stats {
                                value["valid_samples"] = json!(stats.count);
                                value["min"] = json!(stats.min);
                                value["max"] = json!(stats.max);
                                value["mean"] = json!(stats.mean);
                                value["rms"] = json!(stats.rms);
                                value["peak_to_peak"] = json!(stats.max - stats.min);
                                value["frequency_hz"] = json!(stats.frequency);
                            }
                            value
                        })
                        .collect();
                }
                "csv" => {}
                "vcd" => return Err("VCD export applies to the digital scope.".into()),
                other => {
                    return Err(format!(
                        "format must be rows, measurements or csv, not `{other}`"
                    ));
                }
            }
            reply
        } else {
            let record = scope_record(&mut self.timing_view, &self.sample, now, selection)?;
            let frame = self.timing_view.frame(&self.sample);
            self.digital_capture(a, frame, record, selection)?
        };
        if matches!(format, "csv" | "vcd") {
            use std::io::{BufWriter, Write};

            // Encoding takes O(R * C + B) time for R samples, C channels and B output bytes.
            // The destination adds O(1) file buffering or O(min(B, MAX_TEXT_BYTES)) inline
            // storage to the scratch space used by the existing scope encoders.
            let export = |output: &mut dyn Write| {
                if format == "vcd" {
                    let frame = self.timing_view.frame(&self.sample);
                    let range = self.timing_view.export_range(frame.trace.len());
                    scope::write_vcd(output, frame, range)
                } else if analog.is_some() {
                    self.write_analog_scope_csv(output)
                } else {
                    self.write_analysis_csv(Analysis::Timing, output)
                }
            };
            match path {
                Some(path) => {
                    let mut bytes = 0;
                    crate::atomic_file::write_with(
                        &path,
                        crate::atomic_file::Publish::Replace,
                        |file| {
                            let mut output = BufWriter::new(file);
                            export(&mut output)?;
                            output.flush()?;
                            let staged = output.get_ref();
                            bytes = staged.metadata()?.len();
                            staged.sync_all()
                        },
                    )
                    .map_err(|error| error.source.to_string())?;
                    reply["saved"] = json!(path.display().to_string());
                    reply["bytes"] = json!(bytes);
                }
                None => {
                    let mut output = InlineScopeExport::default();
                    export(&mut output).map_err(|error| error.to_string())?;
                    if output.total > MAX_TEXT_BYTES {
                        return Err(format!(
                            "The export is {} bytes. Pass `path` to write it to a file.",
                            output.total
                        ));
                    }
                    reply[format] = json!(String::from_utf8_lossy(&output.bytes));
                }
            }
        }
        Ok(reply)
    }

    fn memory_node(&self, a: &Args) -> Result<usize, String> {
        let circuit = self.visible_circuit();
        let index = node_index(
            a.get("component").ok_or("missing `component`")?,
            circuit.nodes.len(),
        )?;
        let kind = circuit.nodes[index].kind;
        if !(kind.read_only_memory() || kind.writable_memory() || kind.register_view()) {
            return Err(format!(
                "component {index} is a {}; it has no memory to browse",
                kind.name()
            ));
        }
        Ok(index)
    }

    fn memory_view<'a>(&'a self, index: usize, node: &'a Node) -> Memory<'a> {
        let words = self
            .view_scope()
            .and_then(|scope| self.sample.signals.register_words(scope, index));
        Memory::new(node, words)
    }

    pub(super) fn tool_memory_read(&mut self, a: &Args) -> Reply {
        self.require_current_sample()?;
        let index = self.memory_node(a)?;
        let node = &self.visible_circuit().nodes[index];
        let memory = self.memory_view(index, node);
        let length = memory.len();
        let start = index_or(a, "start", 0)?;
        let count = index_or(a, "count", 64)?.min(MAX_MEMORY_WORDS);
        if start >= length {
            return Err(format!("start must be below {length}"));
        }
        let end = (start + count).min(length);
        let digits = usize::from(node.bits.div_ceil(4)).max(1);
        Ok(json!({
            "component": index,
            "kind": crate::format::kind_id(node.kind),
            "word_bits": node.bits,
            "length": length,
            "start": start,
            "last_write": memory.last_write(),
            "words": (start..end)
                .map(|address| match memory.read(address) {
                    Signal::Bits(value, _) => json!(format!("{value:0digits$X}")),
                    other => signal_value(other)["state"].clone(),
                })
                .collect::<Vec<_>>(),
        }))
    }

    pub(super) fn tool_export_memory(&mut self, a: &Args) -> Reply {
        let path = export_path(a)?;
        let index = self.memory_node(a)?;
        let start = index_or(a, "start", 0)?;
        let count = index_or(a, "count", 0)?;
        if count == 0 {
            return Err("count must be at least 1".into());
        }
        if !self.settle() {
            return Err("The simulation worker has not published the current memory yet.".into());
        }
        let node = &self.visible_circuit().nodes[index];
        let memory = self.memory_view(index, node);
        let end = start
            .checked_add(count)
            .filter(|&end| end <= memory.len())
            .ok_or_else(|| format!("The range must fit within {} words.", memory.len()))?;
        write_export(path, |output| memory.export(output, start..end))
            .map_err(|error| error.source.to_string())?;
        Ok(json!({"saved": path, "component": index, "start": start, "count": count,
            "word_bits": node.bits, "format": if node.bits == 8 { "binary" } else { "hex" }}))
    }

    pub(super) fn tool_memory_write(&mut self, a: &Args) -> Reply {
        let index = self.memory_node(a)?;
        let node = &self.visible_circuit().nodes[index];
        let kind = node.kind;
        let startup = flag(a, "startup");
        let persistent = kind.read_only_memory() || startup;
        if persistent {
            self.root_editable()?;
        }
        if !(kind.read_only_memory() || kind.writable_memory()) {
            return Err("This memory cannot be written from outside the circuit.".into());
        }
        let start = u32::try_from(index_or(a, "start", 0)?).map_err(|_| "start is too large")?;
        let length = 1u32 << node.address_bits;
        let remaining = length
            .checked_sub(start)
            .filter(|&count| count != 0)
            .ok_or("The data exceeds memory at this address.")?;
        let image = match (a.get("words"), text(a, "file")?) {
            (Some(Value::String(words)), None) => RomImage::from_text(words)?,
            (Some(Value::Array(words)), None) => {
                if words.len() > remaining as usize {
                    return Err("The data exceeds memory at this address.".into());
                }
                let mut image = RomImage::default();
                for word in words {
                    let value = match word {
                        Value::String(text) => u64::from_str_radix(
                            crate::numeric::hex_digits(text).unwrap_or(text),
                            16,
                        )
                        .map_err(|_| format!("`{text}` is not a hexadecimal word")),
                        other => other
                            .as_u64()
                            .ok_or_else(|| format!("{other} is not a word")),
                    }?;
                    image.push(1, value)?;
                }
                image
            }
            (None, Some(file)) => {
                if node.bits != 8 {
                    return Err("A binary file fills a memory with 8-bit words.".into());
                }
                crate::workbench::memory::import_binary(file.as_ref(), remaining as usize)?
            }
            _ => {
                return Err(
                    "give `words` (hexadecimal text or an array) or `file` (a binary file)".into(),
                );
            }
        };
        if image.is_empty() || !image.fits(start, length, mask(node.bits)) {
            return Err("The data is empty, too wide, or exceeds memory at this address.".into());
        }
        let written = image.len();
        if persistent {
            let mut draft = node.clone();
            let stored = if kind.read_only_memory() {
                &mut draft.rom
            } else {
                &mut draft.ram_image
            };
            let patched = stored
                .as_deref()
                .cloned()
                .unwrap_or_default()
                .patched(start, &image)?;
            *stored = Some(Arc::new(patched));
            self.edit_node(index, draft);
            self.property = None;
        } else {
            if !self.settle() {
                return Err("Timed out waiting for the active memory.".into());
            }
            self.patch_live_memory(index, start, image)?;
        }
        let sample_current = self.settle();
        Ok(json!({
            "component": index,
            "start": start,
            "sample_current": sample_current,
            "words_written": written,
            "stored_in": if kind.read_only_memory() {
                "the ROM contents (an undoable edit)"
            } else if startup {
                "the startup data (an undoable edit)"
            } else {
                "the running memory (lost when the simulation restarts)"
            },
        }))
    }

    pub(super) fn tool_cpu_trace(&mut self, a: &Args) -> Reply {
        if flag(a, "stop") {
            self.instruction_window = None;
            self.command(Command::TraceCpu(None));
            return Ok(json!({"tracing": false, "sample_current": self.settle()}));
        }
        let last = index_or(a, "last", 32)?.min(MAX_SCOPE_ROWS);
        if let Some(value) = a.get("component").filter(|value| !value.is_null()) {
            let circuit = self.visible_circuit();
            let index = node_index(value, circuit.nodes.len())?;
            let node = circuit.nodes[index].clone();
            if node.kind != Kind::Mos6502 {
                return Err(format!(
                    "component {index} is a {}; the instruction trace follows a 6502",
                    node.kind.name()
                ));
            }
            self.trace_instructions(index, &node);
            if !self.settle() {
                return Ok(json!({"tracing": true, "sample_current": false}));
            }
        } else {
            self.require_current_sample()?;
        }
        let Some(rows) = &self.sample.instructions else {
            return Err("No processor is traced. Pass `component` to start a trace.".into());
        };
        Ok(json!({
            "tracing": true,
            "sample_current": true,
            "recorded": rows.len(),
            "instructions": rows
                .iter()
                .skip(rows.len().saturating_sub(last))
                .map(|row| {
                    json!({
                        "address": format!("{:04X}", row.address),
                        "bytes": row
                            .bytes()
                            .iter()
                            .map(|byte| format!("{byte:02X}"))
                            .collect::<Vec<_>>()
                            .join(" "),
                        "instruction": row.disassemble(),
                    })
                })
                .collect::<Vec<_>>(),
            "note": "Instructions are recorded while the simulation advances.",
        }))
    }
}

/// Counts every byte so an oversized inline request can report its exact file size.
#[derive(Default)]
struct InlineScopeExport {
    bytes: Vec<u8>,
    total: usize,
}

impl std::io::Write for InlineScopeExport {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let keep = data.len().min(MAX_TEXT_BYTES - self.bytes.len());
        self.bytes.extend_from_slice(&data[..keep]);
        self.total = self.total.saturating_add(data.len());
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod export_tests {
    use super::{InlineScopeExport, MAX_TEXT_BYTES};
    use std::io::Write as _;

    #[test]
    fn oversized_inline_exports_count_all_bytes_and_retain_only_the_prefix() {
        let mut output = InlineScopeExport::default();
        for _ in 0..MAX_TEXT_BYTES / 4096 {
            output.write_all(&[b'a'; 4096]).unwrap();
        }
        assert_eq!(output.total, MAX_TEXT_BYTES);
        assert_eq!(output.bytes.len(), MAX_TEXT_BYTES);
        output.write_all(b"discarded output").unwrap();
        assert_eq!(output.total, MAX_TEXT_BYTES + b"discarded output".len());
        assert_eq!(output.bytes.len(), MAX_TEXT_BYTES);
        assert!(output.bytes.iter().all(|byte| *byte == b'a'));
    }
}
