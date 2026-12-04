use super::{Args, Env, Reply, flag, index_or, text};
use crate::analog::TraceTarget;
use crate::circuit::topology::ROOT_SCOPE;
use crate::scope::{Capture, Edge, Mode, Persistence, ScopeView, Trigger};
use crate::workbench::{Analysis, Workbench};
use serde_json::{Value, json};
use std::ops::RangeInclusive;
use std::sync::Arc;

impl Workbench {
    pub(super) fn tool_scope_control(&mut self, env: &Env<'_>, a: &Args) -> Reply {
        self.require_scope()?;
        self.sync_scope_trigger();
        if !self.settle() {
            return Err("Timed out waiting for the scope capture.".into());
        }
        let source = a.get("source").filter(|value| !value.is_null());
        if source.is_some() && a.get("channel").is_some_and(|value| !value.is_null()) {
            return Err("Choose either `source` or `channel`.".into());
        }
        let channel = source.map(|source| self.scope_trigger_channel(source)).transpose()?;
        let now = env.scope_time();
        let state = if self.circuit().analog.is_some() {
            let live = self
                .sample
                .analog
                .as_ref()
                .ok_or("The analog scope is unavailable.")?;
            control(a, channel, &mut self.analog_timing_view, live, now)?
        } else {
            control(a, channel, &mut self.timing_view, &self.sample, now)?
        };
        self.sync_scope_trigger();
        Ok(state)
    }

    fn scope_trigger_channel(&self, source: &Value) -> Result<usize, String> {
        let at = self.endpoint(source)?;
        let channel = if let Some(live) = &self.sample.analog {
            let nets = live.voltage_nodes().as_ref();
            nets.contains_key(&at).then(|| {
                live.trace_channels.iter().position(|channel| {
                    channel.as_ref().is_some_and(|channel| {
                        channel.target.same_signal(TraceTarget::Voltage(at), Some(nets))
                    })
                })
            }).flatten()
        } else {
            let scope = self.view_scope().ok_or("The active subcircuit is not simulated.")?;
            let signals = &self.sample.signals;
            let net = signals.scoped_net(scope, at);
            let root = source.get("component").or_else(|| source.get("node"))
                .and_then(|value| value.as_u64())
                .and_then(|index| usize::try_from(index).ok())
                .filter(|_| scope == ROOT_SCOPE);
            let channels = &self.sample.trace_channels;
            let exact = root.and_then(|root| {
                channels.iter().position(|ch| ch.bits == 1 && ch.root_component() == Some(root))
            });
            exact.or_else(|| {
                let net = net?;
                channels.iter().position(|ch| {
                    ch.bits == 1 && (ch.added_net() == Some((scope, net))
                        || ch.root_component().is_some_and(|index| {
                            self.circuit().nodes[index].positioned_pins().any(|(_, point)| {
                                signals.scoped_net(ROOT_SCOPE, point) == Some(net)
                            })
                        }))
                })
            })
        };
        channel.ok_or_else(|| "The source does not have a recorded analog voltage or one-bit digital channel. Add a trace with scope_configure first.".into())
    }

    pub(super) fn require_scope(&self) -> Result<(), String> {
        if self.analysis != Some(Analysis::Timing) {
            return Err(
                "The scope is closed. Open it with scope_configure {\"open\": true}.".into(),
            );
        }
        Ok(())
    }
}

fn number(a: &Args, key: &str, default: f64, range: RangeInclusive<f64>) -> Result<f64, String> {
    match a.get(key).filter(|value| !value.is_null()) {
        None => Ok(default),
        Some(value) => value
            .as_f64()
            .filter(|number| range.contains(number))
            .ok_or_else(|| {
                format!(
                    "`{key}` must be a number from {} to {}",
                    range.start(),
                    range.end()
                )
            }),
    }
}

fn trigger_settings<T: Capture>(
    a: &Args,
    live: &T,
    source_channel: Option<usize>,
    mut trigger: Trigger,
) -> Result<Trigger, String> {
    let previous = trigger;
    trigger.mode = match text(a, "mode")? {
        None => trigger.mode,
        Some("live") => Mode::Live,
        Some("auto") => Mode::Auto,
        Some("normal") => Mode::Normal,
        Some("single") => Mode::Single,
        _ => return Err("`mode` must be live, auto, normal or single.".into()),
    };
    trigger.edge = match text(a, "edge")? {
        None => trigger.edge,
        Some("rising") => Edge::Rising,
        Some("falling") => Edge::Falling,
        Some("either") => Edge::Either,
        _ => return Err("`edge` must be rising, falling or either.".into()),
    };
    let rearm = flag(a, "rearm");
    if rearm && trigger.mode != Mode::Single {
        return Err("`rearm` requires single trigger mode.".into());
    }
    let explicit_channel = source_channel.is_some() || a.get("channel").is_some_and(|value| !value.is_null());
    let channel = source_channel.unwrap_or(index_or(a, "channel", trigger.channel)?);
    if explicit_channel && live.trigger_unit(channel).is_none() {
        return Err(format!(
            "Channel {channel} cannot trigger. Choose a recorded analog or one-bit digital channel."
        ));
    }
    trigger.set_channel(channel);
    if live.trigger_unit(channel).is_none()
        && trigger.mode != Mode::Live
        && (trigger.mode != previous.mode || rearm)
    {
        let (first, _) = live
            .channels()
            .find(|(index, _)| live.trigger_unit(*index).is_some())
            .ok_or("Add a recorded analog or one-bit digital channel before arming the trigger.")?;
        trigger.set_channel(first);
    }
    if T::SUPPORTS_VCD
        && ["level", "hysteresis"]
            .iter()
            .any(|&key| a.get(key).is_some_and(|v| !v.is_null()))
    {
        return Err("`level` and `hysteresis` apply to the analog scope.".into());
    }
    trigger.level = number(a, "level", trigger.level, -f64::MAX..=f64::MAX)?;
    trigger.hysteresis = number(a, "hysteresis", trigger.hysteresis, 0.0..=1e6)?;
    trigger.holdoff_ms = number(a, "holdoff_ms", trigger.holdoff_ms, 0.0..=60_000.0)?;
    trigger.pretrigger = index_or(a, "pretrigger", trigger.pretrigger)?;
    if trigger.pretrigger > 90 {
        return Err("`pretrigger` must be 0 to 90 percent.".into());
    }
    trigger.samples = index_or(a, "samples", trigger.samples)?;
    let capacity = live.capacity();
    if trigger.samples != 0 && !(2..=capacity).contains(&trigger.samples) {
        return Err(format!(
            "`samples` must be 0 for automatic or 2 to {capacity}."
        ));
    }
    Ok(trigger)
}

// For R samples across the live and worker frames and C channels, capture
// acquisition and the optional trigger-source lookup take O(R + C) time
// and O(1) scratch space.
fn control<T: Capture>(
    a: &Args, source_channel: Option<usize>, view: &mut ScopeView<T>, live: &Arc<T>, now: f64,
) -> Reply {
    let previous = view.trigger();
    let trigger = trigger_settings(a, live.as_ref(), source_channel, previous)?;
    let rearm = flag(a, "rearm");
    let frozen = a.get("frozen").and_then(Value::as_bool);
    let persistence = match text(a, "persistence")? {
        None => view.persistence(),
        Some("off") => Persistence::Off,
        Some("fade") => Persistence::Fade,
        Some("hold") => Persistence::Hold,
        _ => return Err("`persistence` must be off, fade or hold.".into()),
    };
    let frame = if trigger != previous || rearm {
        live
    } else {
        view.frame(live)
    };
    if frozen == Some(true) && frame.sample_count() == 0 {
        return Err("There are no samples to freeze. Advance the simulation first.".into());
    }

    view.set_trigger(live.as_ref(), trigger, rearm);
    view.set_persistence(persistence, flag(a, "clear_persistence"));
    // Resume before looking for new samples. Freeze after the current frame
    // has been acquired, just like the toolbar's Freeze button.
    if frozen == Some(false) {
        view.set_frozen(live, false);
    }
    view.update_capture(live, now);
    if frozen == Some(true) {
        view.set_frozen(live, true);
    }
    let range = view.export_range(view.frame(live).sample_count());
    Ok(json!({
        "frozen": view.is_frozen(),
        "waiting_for_trigger": view.waiting_for_trigger(),
        "trigger_sample": view.trigger_index().map(|index| index - range.start),
        "persistence": match persistence {
            Persistence::Off => "off",
            Persistence::Fade => "fade",
            Persistence::Hold => "hold",
        },
        "past_sweeps": view.past_sweeps(now).count(),
        "trigger": {
            "mode": trigger.mode.label().to_ascii_lowercase(),
            "channel": trigger.channel,
            "edge": match trigger.edge {
                Edge::Rising => "rising",
                Edge::Falling => "falling",
                Edge::Either => "either",
            },
            "level": (!T::SUPPORTS_VCD).then_some(trigger.level),
            "hysteresis": (!T::SUPPORTS_VCD).then_some(trigger.hysteresis),
            "samples": trigger.samples,
            "pretrigger": trigger.pretrigger,
            "holdoff_ms": trigger.holdoff_ms,
        },
    }))
}
