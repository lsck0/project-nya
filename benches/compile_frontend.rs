//! The `divan` benches of every row's input, reporting time and lines per second, or items per second for an
//! infrastructure row, each timing only the part its input's preparation leaves. `-wall` instead times each input's
//! fastest of a few runs and prints `wall <input> <ns>` per input, and behind it the bytes of an input
//! whose row is budgeted per byte, which `cargo xtask bench` reports beside the
//! instruction counts. `parse_corpus` parses one generated corpus through `jobs::map` at 1 and 8 threads, and `-speedup`
//! prints its fastest run at each as `speedup parse <ns at 1> <ns at 8>`, whose ratio `cargo xtask bench --check` gates
//! as `speedup_8`, COMPILER_SPEC, Interned ids and arenas.

mod inputs;

use std::sync::{Arc, LazyLock};

use divan::Bencher;
use divan::counter::ItemsCount;
use frontend::diagnostic::FileId;
use frontend::syntax::{self, SyntaxTree};
use fuzz::generate::{Corpus, CorpusFile};
use harness::NotSupported;
use harness::crash::PanicRecord;
use harness::jobs::{self, ThreadExecutor};
use harness::sim::{Clock, Console, Environment, RealClock, RealConsole, RealEnvironment, Seed};

const WALL_FLAG: &str = "-wall";
const WALL_RUNS: usize = 3;
const SPEEDUP_FLAG: &str = "-speedup";
const SPEEDUP_THREADS: usize = 8;
const SPEEDUP_RUNS: usize = 15;
const CORPUS_LINES: u64 = 100_000;
const CORPUS_SEED: Seed = Seed(1);

/// The files `nya develop corpus -lines 100000 -seed 1` writes, generated once and outside every time, each parsing
/// without a diagnostic.
static CORPUS: LazyLock<Arc<Vec<CorpusFile>>> = LazyLock::new(|| {
    let files: Vec<CorpusFile> = Corpus::new(CORPUS_LINES, CORPUS_SEED).collect();
    for file in &files {
        let tree = syntax::parse(&file.source, FileId(0), &file.stem);
        assert!(tree.diagnostics.is_empty(), "{}.nl reports {:?}", file.stem, tree.diagnostics);
    }
    Arc::new(files)
});

#[divan::bench(args = inputs::INPUTS.iter().map(|input| input.name))]
fn input(bencher: Bencher, name: &str) {
    let Some(input) = inputs::INPUTS.iter().find(|input| input.name == name) else {
        panic!("{name} is no input of benches/inputs.rs");
    };
    bencher
        .counter(ItemsCount::new(input.items))
        .with_inputs(|| inputs::measured(input))
        .bench_values(|measured| measured());
}

/// Parses every file of the corpus, one job per file, and returns the trees, which the caller drops outside the time.
fn corpus_parse(executor: &ThreadExecutor) -> Vec<Result<SyntaxTree, PanicRecord>> {
    let corpus = CORPUS.clone();
    let indexes: Vec<u32> = (0..corpus.len() as u32).collect();
    let parse = move |index: u32| {
        let file = &corpus[index as usize];
        syntax::parse(&file.source, FileId(index), &file.stem)
    };
    jobs::map(executor, indexes, Arc::new(parse))
}

#[divan::bench(args = [1, SPEEDUP_THREADS])]
fn parse_corpus(bencher: Bencher, threads: usize) {
    LazyLock::force(&CORPUS);
    let executor = ThreadExecutor::new(threads);
    bencher.counter(ItemsCount::new(CORPUS_LINES)).bench_local(|| corpus_parse(&executor));
}

/// The corpus's fastest parse of `SPEEDUP_RUNS` at one thread and at `SPEEDUP_THREADS`, after one of each to warm up,
/// the two taking turns so a drift of the machine's clock meets both.
fn speedup_print() {
    LazyLock::force(&CORPUS);
    let clock = RealClock::new();
    let executors = [ThreadExecutor::new(1), ThreadExecutor::new(SPEEDUP_THREADS)];
    let mut fastest = [u64::MAX; 2];
    for run in 0..=SPEEDUP_RUNS {
        for (executor, fastest) in executors.iter().zip(&mut fastest) {
            let start = clock.now_ns();
            let trees = corpus_parse(executor);
            let elapsed = clock.now_ns() - start;
            drop(trees);
            if run > 0 {
                *fastest = elapsed.min(*fastest);
            }
        }
    }
    RealConsole::new().output_write(format!("speedup parse {} {}\n", fastest[0], fastest[1]).as_bytes());
}

/// Each input's fastest run of `WALL_RUNS`, after one to warm up; `open <row> <phase>` for one whose first run reaches
/// `harness::not_supported`.
fn wall_print() {
    let clock = RealClock::new();
    let mut text = String::new();
    for input in inputs::INPUTS {
        if let Err(payload) = std::panic::catch_unwind(input.run) {
            match payload.downcast_ref::<NotSupported>() {
                Some(NotSupported(phase)) => text.push_str(&format!("open {} {phase}\n", input.name)),
                None => std::panic::resume_unwind(payload),
            }
            continue;
        }
        let fastest = (0..WALL_RUNS)
            .map(|_| {
                let measured = inputs::measured(input);
                let start = clock.now_ns();
                let kept = measured();
                let elapsed = clock.now_ns() - start;
                drop(kept);
                elapsed
            })
            .min()
            .unwrap_or_default();
        let bytes = inputs::bytes_read(input).map_or_else(String::new, |bytes| format!(" {bytes}"));
        text.push_str(&format!("wall {} {fastest}{bytes}\n", input.name));
    }
    RealConsole::new().output_write(text.as_bytes());
}

fn main() {
    let arguments = RealEnvironment::new().arguments().unwrap_or_default();
    if arguments.iter().any(|argument| argument == WALL_FLAG) {
        wall_print();
    } else if arguments.iter().any(|argument| argument == SPEEDUP_FLAG) {
        speedup_print();
    } else {
        divan::main();
    }
}
