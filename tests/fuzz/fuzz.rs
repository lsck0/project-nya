//! The in-tree mutator over the byte targets.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use fuzz::fuzz::{MutationReport, MutationRun, mutation_run};
use harness::sim::{
    Clock, FileSystem, Platform, RealClock, RealFileSystem, Seed, SimulatedClock, ci_budget, wall_time_clause_runs,
};

const CORPUS_PATHS: &[&str] = &["examples/hello/main.nl"];
const MUTATION_SEED: Seed = Seed(0x6d75_7461);
const INPUT_NS_MAX: u64 = 1_000_000_000;
const INPUT_NS_LIMIT: u64 = 10_000_000_000;

#[test]
fn r378_mutator_million_inputs_never_panic() {
    let platform = Platform::real();
    let inputs = ci_budget(1_000_000, platform.environment.as_ref());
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
static HANG_CLOCK: SteppingClock = SteppingClock { now: SimulatedClock::new(), stepping: AtomicBool::new(false) };
/// One 20th of the limit, so the watchdog claims the hang within some twenty looks.
const HANG_CLOCK_STEP_NS: u64 = 1_000_000;

/// Where the clock stops: past the hang's claim, and less than a limit past it, so the calls after the hang stay under
/// the limit however late the scheduler lets the next one stop the clock.
const HANG_CLOCK_END_NS: u64 = 2 * HANG_LIMIT_NS;

/// A clock moving on by `HANG_CLOCK_STEP_NS` at each reading, up to `HANG_CLOCK_END_NS`, while the hung call is the last
/// that started, so the watchdog's looks alone pass its time, and standing still for every other call.
struct SteppingClock {
    now: SimulatedClock,
    stepping: AtomicBool,
}

impl Clock for SteppingClock {
    fn now_ns(&self) -> u64 {
        if self.stepping.load(Ordering::Acquire) && self.now.now_ns() < HANG_CLOCK_END_NS {
            self.now.advance(HANG_CLOCK_STEP_NS);
        }
        self.now.now_ns()
    }
}

/// Blocks at its tenth call until the test opens the gate.
fn target_hangs_at_tenth_call(_input: &[u8]) {
    let hangs = HANG_CALLS.fetch_add(1, Ordering::AcqRel) == 9;
    HANG_CLOCK.stepping.store(hangs, Ordering::Release);
    if hangs {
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
    let message = &report.findings[0].message;
    assert!(message.starts_with("the input ran ") && message.ends_with("past the limit of 20000000 ns"), "{message}");
    assert!(report.slowest_ns <= HANG_LIMIT_NS, "a finished input took {} ns", report.slowest_ns);
    assert_eq!(HANG_CALLS.load(Ordering::Acquire), 100);
}
