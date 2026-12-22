//! The in-tree mutator over the byte targets.

use std::path::Path;

use fuzz::fuzz::{MutationRun, mutation_run};
use harness::sim::{CiMode, FileSystem, Platform, RealFileSystem, Seed, ci_mode, wall_time_clause_runs};

const CORPUS_PATHS: &[&str] = &["examples/hello/main.nl"];
const MUTATION_SEED: Seed = Seed(0x6d75_7461);
const INPUT_NS_MAX: u64 = 1_000_000_000;
const INPUT_NS_LIMIT: u64 = 10_000_000_000;

#[test]
fn r378_mutator_million_inputs_never_panic() {
    let platform = Platform::real();
    let inputs = match ci_mode(platform.environment.as_ref()) {
        CiMode::Sample => 100_000,
        CiMode::Full => 1_000_000,
        CiMode::Nightly => 10_000_000,
    };
    let files = RealFileSystem::new();
    let corpus = CORPUS_PATHS.iter().map(|path| files.read(Path::new(path)).expect("the corpus reads")).collect();
    let report = mutation_run(
        fuzz::targets::lex,
        &MutationRun { seed: MUTATION_SEED, inputs, corpus, input_ns_limit: INPUT_NS_LIMIT },
        platform.clock.as_ref(),
    );
    assert_eq!(report.inputs, inputs);
    let messages: Vec<&str> = report.findings.iter().map(|finding| finding.message.as_str()).collect();
    assert!(messages.is_empty(), "the lex target panicked: {messages:?}");
    if wall_time_clause_runs("r378_mutator_million_inputs_never_panic", &platform) {
        assert!(report.slowest_ns < INPUT_NS_MAX, "one input took {} ns", report.slowest_ns);
    }
}
