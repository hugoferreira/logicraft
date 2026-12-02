//! Runs imported Digital test-case vectors from the command line.
//!
//! Loads any circuit file the importer accepts, runs the test vectors it
//! carries on each requested kernel, and prints one line per test case and
//! kernel. Exits 0 when every case passes, 1 when any case fails.

use crate::import;
use crate::sim::Kernel;
use crate::sim::vectors::{self, VectorOutcome};
use std::path::Path;

/// The kernels a `--test-vectors` run covers unless `--kernel` narrows it.
pub const ALL_KERNELS: [Kernel; 3] = [Kernel::FullScan, Kernel::Dirty, Kernel::Planned];

/// Parses a `--kernel` name: `full-scan`, `changed-signals` or
/// `combinational-plan`, with the MCP ids accepted as well.
pub fn parse_kernel(name: &str) -> Result<Kernel, String> {
    match name {
        "full-scan" | "fullScan" => Ok(Kernel::FullScan),
        "changed-signals" | "changedSignals" => Ok(Kernel::Dirty),
        "combinational-plan" | "combinationalPlan" => Ok(Kernel::Planned),
        _ => Err(format!(
            "kernel must be full-scan, changed-signals or combinational-plan, not `{name}`"
        )),
    }
}

/// Loads `path`, runs its test vectors on `kernels`, and prints the report.
/// Returns whether every case passed on every kernel.
pub fn run(path: &Path, kernels: &[Kernel]) -> Result<bool, String> {
    let circuit = import::load(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut passed = true;
    for &kernel in kernels {
        let cases = vectors::run_test_cases(&circuit, kernel)?;
        for case in cases {
            match case.outcome {
                VectorOutcome::Passed { steps } => {
                    println!("[{}] {}: PASS ({} steps)", kernel.name(), case.label, steps);
                }
                VectorOutcome::Failed(failure) => {
                    passed = false;
                    println!(
                        "[{}] {}: FAIL step {}: pin {} expected {}, got {}",
                        kernel.name(),
                        case.label,
                        failure.step,
                        failure.pin,
                        failure.expected.display(),
                        failure.actual.display()
                    );
                }
            }
        }
    }
    Ok(passed)
}
