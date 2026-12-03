//! Plan a complete schematic from positioned parts and a typed terminal graph.

mod placement;
mod search;
mod wiring;

use logicraft_circuit::circuit::{Circuit, GRID};

pub use placement::{Gaps, LayoutPart};
pub use search::{Blocked, Draft, Review};

#[derive(Clone, Copy)]
pub enum PinChoice {
    Fixed(usize),
    Interchangeable,
}

pub struct TerminalIntent {
    pub component: usize,
    pub pin: PinChoice,
}

pub struct NetIntent {
    pub id: String,
    pub pins: Vec<TerminalIntent>,
}

/// Place and route an authored digital circuit. The caller owns its document
/// revision, persistence, and whether a resulting draft is applied.
pub fn plan(
    circuit: Circuit,
    layout: &[LayoutPart],
    components: &[&str],
    nets: &[NetIntent],
    gaps: Gaps,
    fallback_gap: i32,
) -> Result<Draft, String> {
    if circuit.analog.is_some() {
        return Err("Author is available for digital schematics.".into());
    }
    if !(1..=1024).contains(&circuit.nodes.len()) {
        return Err("Provide 1 to 1024 named components.".into());
    }
    if layout.len() != circuit.nodes.len() || components.len() != circuit.nodes.len() {
        return Err("Every component needs a name and layout entry.".into());
    }
    if layout
        .iter()
        .any(|part| part.column.is_some_and(|i| i > 4096) || part.row.is_some_and(|i| i > 4096))
    {
        return Err("Row and column must be integers from 0 to 4096.".into());
    }
    if [gaps.column, gaps.row, fallback_gap]
        .into_iter()
        .any(|gap| !(GRID..=256 * GRID).contains(&gap))
    {
        return Err("Spacing must be 1 to 256 grid steps.".into());
    }
    let graph = wiring::NetGraph::new(&circuit, components, nets)?;
    search::build(circuit, layout, &graph, gaps, fallback_gap)
}
