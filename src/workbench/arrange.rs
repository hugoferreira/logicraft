//! Workbench commit and selection updates for planned arrangements.
use super::Workbench;
use logicraft_schematic::arrange::{self, ArrangeError, ArrangementDraft};
pub(super) use logicraft_schematic::arrange::{Arrangement, Axis, attach_tunnels};

impl Workbench {
    pub(super) fn plan_arrangement(
        &self,
        groups: &[Vec<usize>],
        arrangement: Arrangement,
    ) -> Result<ArrangementDraft, ArrangeError> {
        arrange::plan(self.circuit(), groups, arrangement)
    }

    pub(super) fn apply_arrangement(&mut self, draft: ArrangementDraft, revision: Option<&str>) -> Result<(), &'static str> {
        if draft.changed != 0 {
            self.apply_document_draft(draft.circuit, revision)?;
            // The edit may rebuild the wire vector. Retain component selection.
            let mut selection = self.selection();
            selection.wires.clear();
            self.select_region(selection);
        }
        Ok(())
    }
}
