//! Document operations and live simulation without a presentation backend.

mod document;
mod history;

pub use document::{DefinitionRevision, Document};
pub use history::EditEffects;

use logicraft_circuit::circuit::{Circuit, Node, Signal};
use logicraft_formats::{format, format::CircuitDocument as _, import};
use logicraft_runtime::runtime::{Command, Runtime, SimulationFrame};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct Session {
    document: Document,
    runtime: Runtime,
}

impl Session {
    pub fn spawn(circuit: Circuit, audio: bool, on_frame: impl Fn() + Send + 'static) -> Self {
        Self {
            runtime: Runtime::spawn(circuit.clone(), audio, on_frame),
            document: Document::new(circuit),
        }
    }

    #[cfg(any(test, feature = "manual"))]
    pub fn manual(circuit: Circuit) -> Self {
        Self {
            runtime: Runtime::manual(circuit.clone()),
            document: Document::new(circuit),
        }
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn circuit(&self) -> &Circuit {
        self.document.circuit()
    }

    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    pub fn send(&mut self, command: Command) {
        self.runtime.send(command);
    }

    #[cfg(feature = "manual")]
    pub fn runtime_mut(&mut self) -> &mut Runtime {
        &mut self.runtime
    }

    pub fn set_audio_capture(&mut self, enabled: bool) {
        self.runtime.set_audio_capture(enabled);
    }

    pub fn native_document(&self) -> String {
        format::encode_with_links(self.circuit())
    }

    pub fn open(&mut self, path: &Path) -> Result<(import::Format, import::Report), String> {
        let opened = import::open(path)?;
        self.load(opened.circuit);
        Ok((opened.format, opened.report))
    }

    pub fn load(&mut self, circuit: Circuit) -> Circuit {
        let original = self.document.load(circuit);
        self.replace_runtime_circuit(false);
        original
    }

    pub fn mark_saved(&mut self) {
        self.document.mark_saved();
    }

    pub fn record_definition_revisions(
        &mut self,
        revisions: impl IntoIterator<Item = DefinitionRevision>,
    ) {
        self.document.record_definition_revisions(revisions);
    }

    pub fn clear_definition_revisions(&mut self) {
        self.document.clear_definition_revisions();
    }

    pub fn edit(
        &mut self,
        change: impl FnOnce(&mut Circuit),
        appended_at: Option<&mut usize>,
        revisions: Vec<DefinitionRevision>,
    ) -> Option<EditEffects> {
        let effects = self.document.edit(change, appended_at, revisions)?;
        self.replace_runtime_circuit(true);
        Some(effects)
    }

    /// The existing preview token covers serialized content and worker revision.
    pub fn preview_revision(&self) -> String {
        let mut hash = DefaultHasher::new();
        self.runtime.revision().hash(&mut hash);
        self.circuit().to_json().hash(&mut hash);
        format!("{:016x}", hash.finish())
    }

    pub fn apply_draft(
        &mut self,
        expected: Option<&str>,
        draft: Circuit,
    ) -> Result<Option<EditEffects>, &'static str> {
        if expected.is_some_and(|revision| revision != self.preview_revision()) {
            return Err("The circuit revision has changed. Preview the edit again.");
        }
        Ok(self.edit(|circuit| *circuit = draft, None, Vec::new()))
    }

    pub fn step_history(&mut self, redo: bool, editing_definition: bool) -> Option<EditEffects> {
        let effects = self.document.step(redo, editing_definition)?;
        self.replace_runtime_circuit(false);
        Some(effects)
    }

    pub fn replace_rectangle(&mut self, index: usize, replacement: Node) {
        self.send(Command::UpdateRectangle(
            index,
            Box::new(replacement.clone()),
        ));
        self.document.replace_rectangle(index, replacement);
    }

    pub fn set_inputs(&mut self, writes: &[(usize, Signal)], update: impl FnMut(usize, u64)) {
        self.document.remember_inputs(writes, update);
        for &(index, value) in writes {
            self.send(Command::SetInput(index, value));
        }
    }

    pub fn step(&mut self) {
        self.send(Command::Step);
    }

    /// Wait for the worker to process the queued commands, bounded by timeout.
    pub fn current_frame(&self, timeout: Duration) -> Option<Arc<SimulationFrame>> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(frame) = self.runtime.sample()
                && self.runtime.is_current(&frame)
            {
                return Some(frame);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn replace_runtime_circuit(&mut self, preserve: bool) {
        self.send(Command::Replace {
            circuit: self.circuit().clone(),
            preserve,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::Session;
    use logicraft_circuit::circuit::{Circuit, GRID, Point, Signal};
    use logicraft_runtime::runtime::Command;
    use logicraft_schematic::arrange::{Arrangement, plan};
    use std::time::Duration;

    #[test]
    fn a_headless_session_opens_plans_steps_and_undoes_a_checked_edit() {
        let mut session = Session::manual(Circuit::default());
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../evals/references/fix-half-adder.logicraft");
        session.open(&fixture).unwrap();
        session.send(Command::Run(false));
        let original = session.native_document();
        let revision = session.preview_revision();
        let draft = plan(
            session.circuit(),
            &[vec![4]],
            Arrangement::Move(Point(GRID, 0)),
        )
        .unwrap_or_else(|error| panic!("{}", error.message));
        assert!(
            session
                .apply_draft(Some(&revision), draft.circuit)
                .unwrap()
                .is_some()
        );
        let edited = session.native_document();
        assert_ne!(edited, original);
        let saved_revision = session.document().revision();
        assert!(
            session
                .apply_draft(Some(&revision), Circuit::default())
                .is_err()
        );
        assert_eq!(session.document().revision(), saved_revision);
        assert_eq!(session.document().undo_len(), 1);

        session.set_inputs(
            &[(0, Signal::Bits(1, 1)), (1, Signal::Bits(0, 1))],
            |_, _| {},
        );
        session.step();
        let sample = session.current_frame(Duration::ZERO).unwrap();
        assert_eq!(
            sample.signals.at(session.circuit().nodes[4].pos),
            Signal::Bits(1, 1)
        );

        session.step_history(false, false).unwrap();
        assert_eq!(session.native_document(), original);
        session.step_history(true, false).unwrap();
        assert_eq!(session.native_document(), edited);
    }
}
