use super::{Args, Env, Reply, flag, integer, text};
use crate::scope::{AxisMode, Capture, ScopeView};
use crate::workbench::Workbench;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;

impl Workbench {
    pub(super) fn tool_scope_view(&mut self, env: &Env<'_>, a: &Args) -> Reply {
        self.require_scope()?;
        let floating = a.get("floating").and_then(Value::as_bool);
        if floating.is_some() && env.headless {
            return Err("`floating` requires a window-attached session.".into());
        }
        self.sync_scope_trigger();
        if !self.settle() {
            return Err("Timed out waiting for the scope capture.".into());
        }
        let now = env.scope_time();
        let mut state = if self.circuit().analog.is_some() {
            let live = self
                .sample
                .analog
                .as_ref()
                .ok_or("The analog scope is unavailable.")?;
            navigate(a, &mut self.analog_timing_view, live, now)?
        } else {
            navigate(a, &mut self.timing_view, &self.sample, now)?
        };
        if let Some(floating) = floating {
            self.set_scope_floating(env.ctx, floating);
        }
        state["floating"] = json!(!env.headless && self.scope_floating);
        Ok(state)
    }
}

fn optional_integer(a: &Args, key: &str) -> Result<Option<i64>, String> {
    a.get(key)
        .filter(|value| !value.is_null())
        .map(|value| integer(value, &format!("`{key}`")))
        .transpose()
}

fn cursor_index(a: &Args, key: &str, length: usize) -> Result<Option<usize>, String> {
    optional_integer(a, key)?
        .map(|index| {
            usize::try_from(index)
                .ok()
                .filter(|&sample| sample < length)
                .ok_or_else(|| {
                    format!("`{key}` must name a sample in the current {length}-sample frame.")
                })
        })
        .transpose()
}

fn visible_channels(
    a: &Args,
    available: &HashSet<usize>,
) -> Result<Option<HashSet<usize>>, String> {
    let Some(list) = a.get("visible_channels").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    list.as_array()
        .ok_or("`visible_channels` must be an array of channel IDs.")?
        .iter()
        .map(|value| {
            usize::try_from(integer(value, "a scope channel")?)
                .ok()
                .filter(|index| available.contains(index))
                .ok_or_else(|| format!("There is no scope channel {value}."))
        })
        .collect::<Result<_, _>>()
        .map(Some)
}

// For R samples in the live and worker frames, C recorded channels and L
// requested channel IDs, acquisition and navigation take O(R + C + L)
// expected time and O(C) scratch space.
fn navigate<T: Capture>(a: &Args, view: &mut ScopeView<T>, live: &Arc<T>, now: f64) -> Reply {
    let zoom = text(a, "zoom")?;
    if !matches!(zoom, None | Some("in" | "out" | "fit")) {
        return Err("`zoom` must be in, out or fit.".into());
    }
    let pan = optional_integer(a, "pan")?
        .map(isize::try_from)
        .transpose()
        .map_err(|_| "`pan` is out of range.")?;
    let axis = match text(a, "axis")? {
        None => None,
        Some(_) if !T::SUPPORTS_VCD => return Err("`axis` applies to the digital scope.".into()),
        Some("auto") => Some(AxisMode::Auto),
        Some("time") => Some(AxisMode::Time),
        Some("updates") => Some(AxisMode::Updates),
        _ => return Err("`axis` must be auto, time or updates.".into()),
    };
    view.update_capture(live, now);
    let frame = Arc::clone(view.frame(live));
    let length = frame.sample_count();
    let channels = frame.channels().map(|(channel, _)| channel).collect();
    let visible = visible_channels(a, &channels)?;
    let cursors = [
        cursor_index(a, "cursor_a", length)?,
        cursor_index(a, "cursor_b", length)?,
    ];
    if view.waiting_for_trigger()
        && (zoom.is_some() || pan.is_some() || cursors.iter().any(Option::is_some))
    {
        return Err("The scope is waiting for a trigger.".into());
    }

    match zoom {
        Some("in") => view.zoom(length, true),
        Some("out") => view.zoom(length, false),
        Some("fit") => view.fit_capture(length),
        _ => {}
    }
    if let Some(pan) = pan {
        view.move_window(&frame, pan);
    }
    if let Some(visible) = visible {
        for channel in channels {
            view.set_signal_visibility(channel, visible.contains(&channel));
        }
    }
    if flag(a, "clear_cursors") {
        view.clear_markers();
    }
    for (marker, sample) in cursors.into_iter().enumerate() {
        if let Some(sample) = sample {
            view.place_marker(&frame, marker, sample);
        }
    }
    if let Some(axis) = axis {
        view.set_digital_axis(axis);
    }
    let range = view.visible_range(length);
    let [cursor_a, cursor_b] = view.markers();
    let shown: Vec<_> = frame
        .channels()
        .filter_map(|(channel, _)| view.is_visible(channel).then_some(channel))
        .collect();
    let axis = match view.digital_axis() {
        AxisMode::Auto => "auto",
        AxisMode::Time => "time",
        AxisMode::Updates => "updates",
    };
    Ok(json!({
        "frame_samples": length,
        "visible": {"start": range.start, "end": range.end},
        "cursor_a": cursor_a,
        "cursor_b": cursor_b,
        "visible_channels": shown,
        "axis": T::SUPPORTS_VCD.then_some(axis),
        "frozen": view.is_frozen(),
    }))
}
