//! The `divan` benches of every row's input, reporting time and lines per second, or items per second for an
//! infrastructure row, each timing only the part its input's preparation leaves. `-wall` instead times each input's
//! fastest of a few runs and prints `wall <input> <ns>` per input, and behind it the bytes of an input
//! whose row is budgeted per byte, which `cargo xtask bench` reports beside the
//! instruction counts. `parse_corpus` parses one generated corpus through `jobs::map` at 1 and 8 threads, and `-speedup`
//! prints the fastest run at each of that and of the other `SPEEDUPS` as `speedup <input> <ns at 1> <ns at 8>`, whose
//! ratio `cargo xtask bench --check` gates as `speedup_8`, COMPILER_SPEC, Interned ids and arenas. `batch_items` and
//! `map_items` give what `jobs::batch_run` and `jobs::map` add to an item that does nothing and to one of about a
//! microsecond.

mod inputs;

use std::sync::{Arc, LazyLock};

use divan::Bencher;
use divan::counter::ItemsCount;
use frontend::diagnostic::FileId;
use frontend::syntax::{self, SyntaxTree};
use fuzz::generate::{Corpus, CorpusFile};
use harness::NotSupported;
use harness::crash::PanicRecord;
use harness::jobs::{self, Claims, ThreadExecutor, batch_run, batch_worker_count};
use harness::sim::{Clock, Console, Environment, RealClock, RealConsole, RealEnvironment, Seed};

const WALL_FLAG: &str = "-wall";
const WALL_RUNS: usize = 3;
const SPEEDUP_FLAG: &str = "-speedup";
const SPEEDUP_THREADS: usize = 8;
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

const ITEM_COUNT: u32 = 10_000;
const ITEM_GRAIN: u32 = 64;
/// The steps of `item_work` that take about a microsecond on the reference machine.
const ITEM_MICROSECOND_STEPS: u64 = 1_300;
/// Threads and `item_work`'s steps.
const ITEM_RUNS: [(usize, u64); 6] =
    [(1, 0), (8, 0), (32, 0), (1, ITEM_MICROSECOND_STEPS), (8, ITEM_MICROSECOND_STEPS), (32, ITEM_MICROSECOND_STEPS)];

fn item_work(index: u32, steps: u64) -> u64 {
    (0..steps).fold(u64::from(index), |value, step| divan::black_box(value.wrapping_mul(0x5851_f42d_4c95_7f2d) ^ step))
}

#[divan::bench(args = ITEM_RUNS)]
fn batch_items(bencher: Bencher, (threads, steps): (usize, u64)) {
    let executor = ThreadExecutor::new(threads);
    bencher.counter(ItemsCount::new(ITEM_COUNT)).bench_local(|| {
        let states = vec![(); batch_worker_count(&executor, ITEM_COUNT, ITEM_GRAIN)];
        batch_run(&executor, states, ITEM_COUNT, ITEM_GRAIN, move |(): (), claims: &mut Claims<'_, u64>| {
            while let Some(range) = claims.next_range() {
                for index in range {
                    claims.item(index, || item_work(index, steps));
                }
            }
        })
    });
}

#[divan::bench(args = ITEM_RUNS)]
fn map_items(bencher: Bencher, (threads, steps): (usize, u64)) {
    let executor = ThreadExecutor::new(threads);
    bencher.counter(ItemsCount::new(ITEM_COUNT)).bench_local(|| {
        jobs::map(&executor, (0..ITEM_COUNT).collect(), Arc::new(move |index: u32| item_work(index, steps)))
    });
}

/// An input whose `speedup_8` a row holds: `prepare` leaves the part that is timed.
struct Speedup {
    input: &'static str,
    runs: usize,
    prepare: fn(&Arc<ThreadExecutor>) -> inputs::Measured,
}

/// The second lowering runs on the calling thread alone and takes no executor, so its ratio is 1 until it is handed the
/// one it was prepared with.
const SPEEDUPS: &[Speedup] = &[
    Speedup { input: "parse", runs: 15, prepare: parse_prepare },
    Speedup { input: "check", runs: 5, prepare: bodies_prepare },
    Speedup { input: "lower_hash", runs: 5, prepare: lower_hash_prepare },
    Speedup { input: "lower", runs: 5, prepare: lower_prepare },
];

fn parse_prepare(executor: &Arc<ThreadExecutor>) -> inputs::Measured {
    LazyLock::force(&CORPUS);
    let executor = Arc::clone(executor);
    Box::new(move || Box::new(corpus_parse(&executor)))
}

/// The bodies of the program `benches/board_program.rs` writes.
fn bodies_prepare(executor: &Arc<ThreadExecutor>) -> inputs::Measured {
    let mut loaded = inputs::board_load(executor, inputs::BOARD_FILES);
    let executor = Arc::clone(executor);
    Box::new(move || {
        inputs::board_check(&mut loaded, executor.as_ref());
        Box::new(loaded)
    })
}

fn lower_hash_prepare(executor: &Arc<ThreadExecutor>) -> inputs::Measured {
    let mut loaded = inputs::board_load(executor, inputs::BOARD_FILES);
    inputs::board_check(&mut loaded, executor.as_ref());
    let executor = Arc::clone(executor);
    Box::new(move || {
        inputs::board_hash(&mut loaded, executor.as_ref());
        Box::new(loaded)
    })
}

fn lower_prepare(executor: &Arc<ThreadExecutor>) -> inputs::Measured {
    let mut loaded = inputs::board_load(executor, inputs::BOARD_FILES);
    inputs::board_check(&mut loaded, executor.as_ref());
    inputs::board_hash(&mut loaded, executor.as_ref());
    Box::new(move || Box::new((inputs::board_lower(&loaded), loaded)))
}

/// Each input's fastest of its runs at one thread and at `SPEEDUP_THREADS`, after one of each to warm up, the two
/// taking turns so a drift of the machine's clock meets both.
fn speedup_print() {
    let clock = RealClock::new();
    let executors = [ThreadExecutor::new(1), ThreadExecutor::new(SPEEDUP_THREADS)].map(Arc::new);
    let mut text = String::new();
    for speedup in SPEEDUPS {
        let mut fastest = [u64::MAX; 2];
        for run in 0..=speedup.runs {
            for (executor, fastest) in executors.iter().zip(&mut fastest) {
                let measured = (speedup.prepare)(executor);
                let start = clock.now_ns();
                let kept = measured();
                let elapsed = clock.now_ns() - start;
                drop(kept);
                if run > 0 {
                    *fastest = elapsed.min(*fastest);
                }
            }
        }
        text.push_str(&format!("speedup {} {} {}\n", speedup.input, fastest[0], fastest[1]));
    }
    RealConsole::new().output_write(text.as_bytes());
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
