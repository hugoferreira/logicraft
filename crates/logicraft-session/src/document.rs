//! Editable circuit, saved state, and transactions independent of the views.
use crate::history::{EditEffects, History};
use logicraft_circuit::circuit::{Circuit, CircuitEdit, Kind, Node, Signal};
use logicraft_circuit::subcircuit::Module;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Weak;

pub type DefinitionRevision = (Weak<Module>, Weak<Module>);

pub struct Document {
    circuit: Circuit,
    saved: Circuit,
    dirty: Cell<Option<bool>>,
    revision: u64,
    history: History,
    definition_revisions: Vec<DefinitionRevision>,
}

impl Document {
    pub(super) fn new(circuit: Circuit) -> Self {
        Self {
            saved: circuit.clone(),
            circuit,
            dirty: Cell::new(Some(false)),
            revision: 0,
            history: History::default(),
            definition_revisions: Vec::new(),
        }
    }

    pub fn circuit(&self) -> &Circuit {
        &self.circuit
    }

    /// Advances on changes, history transitions, and document replacement.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn load(&mut self, circuit: Circuit) -> Circuit {
        let old = std::mem::replace(&mut self.circuit, circuit);
        self.revision = self.revision.wrapping_add(1);
        self.history = History::default();
        self.mark_saved();
        self.definition_revisions.clear();
        old
    }

    pub(super) fn mark_saved(&mut self) {
        self.saved = self.circuit.clone();
        self.dirty.set(Some(false));
    }

    pub fn dirty(&self) -> bool {
        if let Some(dirty) = self.dirty.get() {
            return dirty;
        }
        let dirty = self.circuit != self.saved;
        self.dirty.set(Some(dirty));
        dirty
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn undo_len(&self) -> usize {
        self.history.undo_len()
    }

    pub fn definition_revisions(&self) -> &[DefinitionRevision] {
        &self.definition_revisions
    }

    pub(super) fn record_definition_revisions(
        &mut self,
        revisions: impl IntoIterator<Item = DefinitionRevision>,
    ) {
        self.definition_revisions.extend(revisions);
    }

    pub(super) fn clear_definition_revisions(&mut self) {
        self.definition_revisions.clear();
    }

    /// Apply one edit and normalize contacts before computing the inverse.
    pub(super) fn edit(
        &mut self,
        change: impl FnOnce(&mut Circuit),
        appended_at: Option<&mut usize>,
        revisions: Vec<DefinitionRevision>,
    ) -> Option<EditEffects> {
        let previous = self.circuit.clone();
        change(&mut self.circuit);
        self.circuit
            .join_new_contacts_tracking(&previous, appended_at);
        let edit = CircuitEdit::between(previous, &self.circuit)?;
        let positions = edit.node_positions(self.circuit.nodes.len());
        let wires_changed = edit.changes_wires();
        let revisions = self.history.record(edit, revisions);
        self.changed();
        Some(EditEffects {
            positions,
            wires_changed,
            revisions,
        })
    }

    pub(super) fn step(&mut self, redo: bool, editing_definition: bool) -> Option<EditEffects> {
        let effects = self.history.step(&mut self.circuit, redo)?;
        if editing_definition && let Some(revisions) = &effects.revisions {
            self.record_definition_revisions(revisions.iter().map(|(before, after)| {
                if redo {
                    (before.clone(), after.clone())
                } else {
                    (after.clone(), before.clone())
                }
            }));
        }
        self.changed();
        Some(effects)
    }

    /// Rectangles have no pins. Their update can avoid contact normalization.
    pub(super) fn replace_rectangle(&mut self, index: usize, replacement: Node) {
        debug_assert_eq!(self.circuit.nodes[index].kind, Kind::Rectangle);
        debug_assert_eq!(replacement.kind, Kind::Rectangle);
        let previous = std::mem::replace(&mut self.circuit.nodes[index], replacement);
        self.history
            .record(CircuitEdit::node(index, previous), Vec::new());
        self.changed();
    }

    /// Apply persisted DIP changes. For W writes to B remembered banks, takes
    /// expected O(W) time and O(B) scratch, excluding the caller's updates.
    pub(super) fn remember_inputs(
        &mut self,
        writes: &[(usize, Signal)],
        mut update: impl FnMut(usize, u64),
    ) {
        let mut previous = HashMap::new();
        for &(index, signal) in writes {
            let node = &mut self.circuit.nodes[index];
            if node.kind == Kind::DipSwitch
                && node.remember_dip
                && let Signal::Bits(value, _) = signal
                && value != node.initial
            {
                previous.entry(index).or_insert(node.initial);
                node.initial = value;
                update(index, value);
            }
        }
        let changed: Vec<_> = previous
            .into_iter()
            .filter(|&(index, initial)| self.circuit.nodes[index].initial != initial)
            .collect();
        if !changed.is_empty() {
            self.history
                .record(CircuitEdit::initial_values(changed), Vec::new());
            self.changed();
        }
    }

    fn changed(&mut self) {
        self.dirty.set(None);
        self.revision = self.revision.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::Document;
    use logicraft_circuit::circuit::{Circuit, Point};

    #[test]
    fn no_op_save_undo_redo_and_load_keep_document_state_in_sync() {
        let circuit = Circuit::half_adder();
        let mut doc = Document::new(circuit.clone());
        assert!(doc.edit(|_| {}, None, Vec::new()).is_none());
        assert_eq!(doc.revision, 0);
        assert!(!doc.can_undo());

        let change = doc.edit(
            |circuit| circuit.nodes[0].pos = Point(-20, 0),
            None,
            Vec::new(),
        );
        assert!(change.is_some());
        assert!(doc.dirty() && doc.can_undo());
        assert_eq!(doc.revision, 1);
        doc.mark_saved();
        assert!(!doc.dirty());
        assert_eq!(doc.revision, 1);

        doc.step(false, false).unwrap();
        assert_eq!(doc.circuit(), &circuit);
        assert!(doc.dirty() && doc.can_redo());
        assert_eq!(doc.revision, 2);
        doc.step(true, false).unwrap();
        assert!(!doc.dirty());
        assert_eq!(doc.revision, 3);

        doc.load(circuit);
        assert_eq!(doc.revision, 4);
        assert!(!doc.dirty() && !doc.can_undo() && !doc.can_redo());
    }
}
