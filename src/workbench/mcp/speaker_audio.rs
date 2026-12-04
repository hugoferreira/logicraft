//! Recent speaker audio in the same WAV format as the desktop Inspector.
use super::{Args, Env, Reply, required_text};
use crate::workbench::{Workbench, document::write_export};
use serde_json::{Value, json};
use std::path::Path;

impl Workbench {
    pub(super) fn tool_set_audio_capture(&mut self, env: &Env<'_>, a: &Args) -> Reply {
        if !env.headless {
            return Err(
                "The desktop captures recent speaker audio during playback. Use export_audio."
                    .into(),
            );
        }
        let enabled = a
            .get("enabled")
            .and_then(Value::as_bool)
            .ok_or("enabled must be a boolean")?;
        self.session.set_audio_capture(enabled);
        if !self.settle() {
            return Err(
                "The simulation worker has not applied the audio capture change yet.".into(),
            );
        }
        Ok(json!({"enabled": enabled}))
    }

    pub(super) fn tool_export_audio(&self, a: &Args) -> Reply {
        let path = Path::new(required_text(a, "path")?);
        if !path.is_absolute() {
            return Err("path must be absolute".into());
        }
        let wav = self.session.runtime().audio_monitor().recent_wav().ok_or(
            "No recent speaker audio is available. Run a circuit with a speaker. In a session without a window, enable set_audio_capture first.",
        )?;
        write_export(path, |file| file.write_all(&wav))
            .map_err(|error| error.source.to_string())?;
        Ok(json!({"saved": path, "bytes": wav.len(), "format": "wav"}))
    }
}
