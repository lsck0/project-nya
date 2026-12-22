//! The in-tree seeded byte mutator over a corpus, run by `cargo test` on stable for a fixed count.

use harness::not_supported;
use harness::sim::{Clock, Seed};

pub struct MutationRun {
    pub seed: Seed,
    pub inputs: u64,
    pub corpus: Vec<Vec<u8>>,
    /// An input running longer is a hang: a finding, and the run goes on.
    pub input_ns_limit: u64,
}

/// An input whose run panicked or hung, with the panic's message or the hang's duration.
pub struct Finding {
    pub input: Vec<u8>,
    pub message: String,
}

pub struct MutationReport {
    pub inputs: u64,
    pub findings: Vec<Finding>,
    /// The longest one input took, by `clock`.
    pub slowest_ns: u64,
}

/// Runs `target` over `run.inputs` mutations of the corpus, catching each panic, and each input past
/// `run.input_ns_limit` by `clock`, as a finding.
pub fn mutation_run(_target: fn(&[u8]), _run: &MutationRun, _clock: &dyn Clock) -> MutationReport {
    not_supported("P0")
}
