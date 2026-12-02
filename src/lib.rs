//! Logicraft desktop application and entry points for workspace benchmarks.

pub mod analog;
pub mod mcp;
pub mod test_vectors;
pub use render::{scene, snapshot};
pub use storage::sdcard;
pub mod workbench;

mod render;
mod scope;
mod storage;
mod widgets;

pub use logicraft_circuit::{bus, chips, circuit, displays, examples, package, rom, subcircuit};
pub use logicraft_digital::{matrix, sim};
pub use logicraft_formats::{format, import};
pub use logicraft_runtime::{audio, keypad, peripherals, runtime, terminal};

use logicraft_circuit::numeric;
use logicraft_formats::{atomic_file, bounded_file};
