//! Root MCP operations that can run before any presentation is attached.
use super::edit::{history_reply, replacement_circuit, replacement_reply};
use super::simulate::{simulation_values, step_count};
use super::{
    Args, Reply, SETTLE_TIMEOUT, confirm_dirty, get_circuit, index_or, json_result, required_text,
};
use crate::examples::Example;
use crate::import::Format;
use crate::runtime::DEFAULT_DIGITAL_KERNEL;
use crate::workbench::{Workbench, document::file_title};
use eframe::egui::Context;
use logicraft_session::Session;
use serde_json::{Map, Value, json};
use solidcraft_mcp_server::text_result;
use std::path::PathBuf;

pub(crate) struct HeadlessSession {
    session: Session,
    title: String,
    path: Option<PathBuf>,
    notice: Option<String>,
    import_report: Option<(&'static str, Vec<String>)>,
    running: bool,
    clear_selection: bool,
    opened_document: bool,
}

impl HeadlessSession {
    pub(crate) fn new(file: Option<PathBuf>) -> Self {
        let example = Example::HalfAdder;
        let mut headless = Self {
            session: Session::spawn(example.circuit(), false, || {}),
            title: example.title().into(),
            path: None,
            notice: None,
            import_report: None,
            running: true,
            clear_selection: false,
            opened_document: false,
        };
        if let Some(path) = file
            && let Err(message) = headless.open(path)
        {
            headless.notice = Some(format!("Could not open circuit. {message}"));
        }
        headless
    }

    fn open(&mut self, path: PathBuf) -> Result<Format, String> {
        let (format, report) = self.session.open(&path)?;
        self.title = file_title(&path);
        self.path = (format == Format::Native).then_some(path);
        self.opened_document = true;
        self.clear_selection = true;
        let lines = report.lines();
        self.import_report =
            (format != Format::Native && !lines.is_empty()).then_some((format.name(), lines));
        let unsupported = self.session.circuit().unsupported();
        self.notice = if format != Format::Native {
            Some(format!(
                "Imported from {}. Save to keep it as a Logicraft circuit.",
                format.name()
            ))
        } else {
            (unsupported > 0).then(|| {
                format!("{unsupported} unsupported part(s) or settings. Results may be incomplete.")
            })
        };
        Ok(format)
    }

    pub(crate) fn document(&self) -> String {
        self.session.native_document()
    }

    pub(crate) fn present(self, ctx: &Context) -> Workbench {
        let mut editor = Workbench::with_session(ctx, None, None, self.session);
        editor.title = self.title;
        editor.path = self.path;
        editor.notice = self.notice;
        editor.import_report = self.import_report;
        editor.running = self.running;
        if self.opened_document {
            editor.example = None;
        }
        if self.clear_selection {
            editor.select(None);
        }
        editor
    }

    pub(crate) fn call(
        &mut self,
        name: &str,
        value: &Value,
        structured_only: bool,
    ) -> Option<Value> {
        let empty = Map::new();
        let a = value.as_object().unwrap_or(&empty);
        let result = match name {
            "get_circuit" => get_circuit(self.session.circuit(), None, a),
            "open_circuit" => self.open_tool(a),
            "replace_circuit" => self.replace_tool(a),
            "undo" | "redo" => self.history_tool(a, name == "redo"),
            "step"
                if ["clock", "edge", "observe"]
                    .iter()
                    .all(|key| a.get(*key).is_none_or(Value::is_null)) =>
            {
                self.step_tool(a)
            }
            _ => return None,
        };
        Some(match result {
            Ok(reply) => json_result(name, reply, structured_only),
            Err(error) => text_result(error, true),
        })
    }

    fn open_tool(&mut self, a: &Args) -> Reply {
        confirm_dirty(self.session.document().dirty(), &self.title, a)?;
        let path = PathBuf::from(required_text(a, "path")?);
        let format = self.open(path)?;
        let circuit = self.session.circuit();
        let report = self
            .import_report
            .as_ref()
            .map(|(_, lines)| lines.as_slice())
            .unwrap_or_default();
        Ok(json!({
            "title": self.title,
            "format": format.name(),
            "domain": if circuit.analog.is_some() { "analog" } else { "digital" },
            "components": circuit.nodes.len(),
            "wires": circuit.wires.len(),
            "sample_current": self.session.current_frame(SETTLE_TIMEOUT).is_some(),
            "import_report": report,
            "notice": self.notice,
        }))
    }

    fn replace_tool(&mut self, a: &Args) -> Reply {
        let replacement = replacement_circuit(a, self.path.as_deref(), self.session.circuit())?;
        self.session.apply_draft(None, replacement)?;
        self.session.current_frame(SETTLE_TIMEOUT);
        self.clear_selection = true;
        Ok(replacement_reply(self.session.circuit()))
    }

    fn history_tool(&mut self, a: &Args, redo: bool) -> Reply {
        let steps = index_or(a, "steps", 1)?.clamp(1, 100);
        let done = (0..steps)
            .take_while(|_| self.session.step_history(redo, false).is_some())
            .count();
        self.clear_selection |= done != 0;
        self.session.current_frame(SETTLE_TIMEOUT);
        Ok(history_reply(self.session.document(), done))
    }

    fn step_tool(&mut self, a: &Args) -> Reply {
        let count = step_count(a)?;
        self.running = false;
        for _ in 0..count {
            self.session.step();
        }
        let frame = self.session.current_frame(SETTLE_TIMEOUT);
        let mut result = simulation_values(
            self.session.circuit(),
            false,
            DEFAULT_DIGITAL_KERNEL,
            frame.as_deref(),
        );
        result["steps"] = json!(count);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::{Context, HeadlessSession, json};
    use logicraft_test_support::TestFiles;

    #[test]
    fn import_report_survives_attaching_a_presentation() {
        let files = TestFiles::default();
        let path = files.write(
            "diac.txt",
            "$ 1 5.0E-6 10 50 5.0\n203 0 0 64 0 0 500 1e8 30 0.01\n",
        );
        let mut session = HeadlessSession::new(None);
        let args = json!({"path": path});
        let reply = session.open_tool(args.as_object().unwrap()).unwrap();
        let lines = reply["import_report"].as_array().unwrap();
        assert_eq!(lines.len(), 1);

        let editor = session.present(&Context::default());
        let (format, report) = editor.import_report.unwrap();
        assert_eq!(format, "CircuitJS1");
        assert_eq!(json!(report), reply["import_report"]);
    }
}
