//! The in-tree mutator over the byte targets.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use fuzz::fuzz::{MutationReport, MutationRun, mutation_run};
use harness::sim::{
    CiMode, FileSystem, Platform, RealClock, RealFileSystem, Seed, SimulatedClock, ci_mode, wall_time_clause_runs,
};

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

const SMALL_CORPUS: &[&[u8]] = &[b"scope main;\n\nconst main := fn() {};\n", b"let x := \"text\";"];

fn small_run(inputs: u64, input_ns_limit: u64) -> MutationRun {
    MutationRun {
        seed: Seed(42),
        inputs,
        corpus: SMALL_CORPUS.iter().map(|entry| entry.to_vec()).collect(),
        input_ns_limit,
    }
}

fn target_panics_on_comment(input: &[u8]) {
    assert!(!input.windows(2).any(|window| window == b"//"), "the input holds a comment");
}

#[test]
fn mutation_run_reports_each_panic_as_finding_with_its_input() {
    let report = mutation_run(target_panics_on_comment, &small_run(2000, INPUT_NS_LIMIT), &RealClock::new());
    assert_eq!(report.inputs, 2000);
    assert!(!report.findings.is_empty());
    for finding in &report.findings {
        assert!(finding.input.windows(2).any(|window| window == b"//"));
        assert_eq!(finding.message, "the input holds a comment");
    }
}

#[test]
fn mutation_run_gives_same_findings_for_same_seed() {
    let first = mutation_run(target_panics_on_comment, &small_run(1000, INPUT_NS_LIMIT), &RealClock::new());
    let second = mutation_run(target_panics_on_comment, &small_run(1000, INPUT_NS_LIMIT), &RealClock::new());
    let inputs =
        |report: &MutationReport| report.findings.iter().map(|finding| finding.input.clone()).collect::<Vec<_>>();
    assert_eq!(inputs(&first), inputs(&second));
}

const HANG_LIMIT_NS: u64 = 20_000_000;
static HANG_GATE: Mutex<()> = Mutex::new(());
static HANG_CALLS: AtomicU64 = AtomicU64::new(0);
static HANG_CLOCK: SimulatedClock = SimulatedClock::new();

/// Jumps the clock past the limit at its tenth call, then blocks until the test opens the gate.
fn target_hangs_at_tenth_call(_input: &[u8]) {
    if HANG_CALLS.fetch_add(1, Ordering::AcqRel) == 9 {
        HANG_CLOCK.advance(HANG_LIMIT_NS + 1);
        drop(HANG_GATE.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

#[test]
fn mutation_run_reports_hang_and_runs_every_other_input() {
    let gate = HANG_GATE.lock().unwrap_or_else(PoisonError::into_inner);
    let report = mutation_run(target_hangs_at_tenth_call, &small_run(100, HANG_LIMIT_NS), &HANG_CLOCK);
    drop(gate);
    assert_eq!(report.inputs, 100);
    assert_eq!(report.findings.len(), 1);
    assert_eq!(report.findings[0].message, "the input ran 20000001 ns, past the limit of 20000000 ns");
    assert_eq!(HANG_CALLS.load(Ordering::Acquire), 100);
    assert!(report.slowest_ns <= HANG_LIMIT_NS + 1);
}
