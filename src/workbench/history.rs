//! Undo and redo for circuit edits.
use crate::circuit::{Circuit, CircuitEdit, EditPositions};
use std::collections::VecDeque;
use std::rc::Rc;

use super::document_state::DefinitionRevision;

const UNDO_LIMIT: usize = 100;

struct Entry {
    edit: CircuitEdit,
    revisions: Option<Rc<[DefinitionRevision]>>,
}

pub(super) struct Step {
    pub positions: EditPositions,
    pub wires_changed: bool,
    pub revisions: Option<Rc<[DefinitionRevision]>>,
}

#[derive(Default)]
pub(super) struct History {
    undo: VecDeque<Entry>,
    redo: VecDeque<Entry>,
}

impl History {
    pub(super) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    #[cfg(test)]
    pub(super) fn undo_len(&self) -> usize {
        self.undo.len()
    }

    pub(super) fn record(
        &mut self,
        edit: CircuitEdit,
        revisions: Vec<DefinitionRevision>,
    ) -> Option<Rc<[DefinitionRevision]>> {
        if self.undo.len() == UNDO_LIMIT {
            self.undo.pop_front();
        }
        let revisions: Option<Rc<[_]>> = (!revisions.is_empty()).then(|| Rc::from(revisions));
        self.undo.push_back(Entry {
            edit,
            revisions: revisions.clone(),
        });
        self.redo.clear();
        revisions
    }

    pub(super) fn step(&mut self, circuit: &mut Circuit, redo: bool) -> Option<Step> {
        let (source, destination) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Entry { edit, revisions } = source.pop_back()?;
        let inverse = edit.apply(circuit);
        let positions = inverse.node_positions(circuit.nodes.len());
        let wires_changed = inverse.changes_wires();
        destination.push_back(Entry {
            edit: inverse,
            revisions: revisions.clone(),
        });
        Some(Step {
            positions,
            wires_changed,
            revisions,
        })
    }
}
