//! The executors, `jobs::batch_run`, `jobs::map`, `jobs::watched_run` and `jobs::deep_stack_run` of
//! `crates/harness/src/jobs.rs`.

use std::any::Any;
use std::cell::RefCell;
use std::hint::black_box;
use std::panic::{AssertUnwindSafe, catch_unwind, panic_any};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex, Once};
use std::thread::ThreadId;

use harness::crash::{NotSupported, PanicRecord, not_supported};
use harness::jobs::{
    BatchItems, Claims, Executor, Mapped, SimulatedExecutor, Spawner, THREAD_COUNT_MAX, ThreadExecutor, WatchedPanic,
    batch_run, context_hook_set, deep_stack_run, lock, map, watched_run,
};
#[cfg(shuttle)]
use harness::jobs::{ShuttleFailure, ShuttleScenario, shuttle_explore};
use harness::memory;
use harness::sim::{
    Clock, Faults, Platform, Random, RealClock, Seed, SeededTest, SimulatedClock, panic_message, seeded_run,
};

const MAP_ITEM_COUNT: u64 = 1000;
const MAP_PANIC_EVERY: u64 = 5;

fn executors() -> Vec<(String, Box<dyn Executor>)> {
    let mut executors: Vec<(String, Box<dyn Executor>)> = [1, 2, 8]
        .into_iter()
        .map(|threads| (format!("{threads} threads"), Box::new(ThreadExecutor::new(threads)) as Box<dyn Executor>))
        .collect();
    for seed in 0..4 {
        executors.push((format!("schedule seed {seed}"), Box::new(SimulatedExecutor::new(Seed(seed)))));
    }
    executors
}

fn square(item: u64) -> u64 {
    item.wrapping_mul(item) ^ 0x5bd1_e995
}

#[test]
fn map_returns_results_in_item_order_at_1_2_and_8_threads() {
    let expected: Vec<Result<u64, PanicRecord>> = (0..MAP_ITEM_COUNT).map(|item| Ok(square(item))).collect();
    for (name, executor) in executors() {
        let results = map(executor.as_ref(), (0..MAP_ITEM_COUNT).collect(), Arc::new(square));
        assert_eq!(results, expected, "{name}");
    }
}

#[test]
fn map_gives_200_job_crashes_for_200_panicking_jobs_of_1000() {
    let work = Arc::new(|item: u64| {
        if item.is_multiple_of(MAP_PANIC_EVERY) {
            panic!("job {item} panics");
        }
        square(item)
    });
    for (name, executor) in executors() {
        let results = map(executor.as_ref(), (0..MAP_ITEM_COUNT).collect(), work.clone());
        assert_eq!(results.len(), MAP_ITEM_COUNT as usize);
        let crashes = results.iter().filter(|result| result.is_err()).count();
        assert_eq!(crashes, 200, "{name}");
        for (item, result) in (0..MAP_ITEM_COUNT).zip(&results) {
            if item.is_multiple_of(MAP_PANIC_EVERY) {
                let message = result.as_ref().err().map(|record| record.message.as_str());
                assert_eq!(message, Some(format!("job {item} panics").as_str()), "{name}");
            } else {
                assert_eq!(result, &Ok(square(item)), "{name}");
            }
        }
    }
}

/// Two jobs reaching different phases: the map ends with the first in item order, whichever ran first.
#[test]
fn map_ends_with_the_first_not_supported_in_item_order() {
    let phase_of = |executor: &dyn Executor| {
        let outcome = catch_unwind(AssertUnwindSafe(|| map(executor, vec!["P2", "P3"], Arc::new(reach_phase))));
        outcome.err().and_then(|payload| payload.downcast_ref::<NotSupported>().copied())
    };
    for seed in 0..50 {
        let phase = phase_of(&SimulatedExecutor::new(Seed(seed)));
        assert_eq!(phase, Some(NotSupported("P2")), "schedule seed {seed}");
    }
    assert_eq!(phase_of(&ThreadExecutor::new(4)), Some(NotSupported("P2")));
}

fn reach_phase(phase: &'static str) {
    not_supported(phase)
}

#[test]
fn map_of_no_items_is_empty() {
    for (name, executor) in executors() {
        assert!(map(executor.as_ref(), Vec::<u64>::new(), Arc::new(square)).is_empty(), "{name}");
    }
}

/// `work` over each item of a batch whose workers have no state.
fn batch_of<Output, Work>(executor: &dyn Executor, items: BatchItems<()>, work: Work) -> Mapped<Output>
where
    Output: Send + 'static,
    Work: Fn(u32) -> Output + Send + Sync + 'static,
{
    batch_run(executor, items, move |(): (), claims: &mut Claims<'_, Output>| {
        while let Some(range) = claims.next_range() {
            for index in range {
                claims.item(index, || work(index));
            }
        }
    })
}

/// `executors` and one of 32 threads, as many as a build takes on a large machine.
fn batch_executors() -> Vec<(String, Box<dyn Executor>)> {
    let mut executors = executors();
    executors.push(("32 threads".into(), Box::new(ThreadExecutor::new(32))));
    executors
}

#[test]
fn batch_outputs_stand_in_item_order_at_each_count_and_grain() {
    for (name, executor) in batch_executors() {
        for grain in [1, 7, 64, u32::MAX] {
            for count in [0, 1, 63, 64, 65, 1000] {
                let outputs: Vec<u64> =
                    batch_of(executor.as_ref(), BatchItems::stateless(count, grain), |index| square(index.into()))
                        .outputs_or_resume()
                        .collect();
                let expected: Vec<u64> = (0..count).map(|index| square(index.into())).collect();
                assert_eq!(outputs, expected, "{name}, {count} items by {grain}");
            }
        }
    }
}

#[test]
fn batch_gives_200_panics_of_1000_items_at_each_grain() {
    for (name, executor) in batch_executors() {
        for grain in [1, 7, 64] {
            let mapped = batch_of(executor.as_ref(), BatchItems::stateless(1000, grain), |index| {
                assert!(index % 5 != 0, "item {index} panics");
                index
            });
            let first = catch_unwind(AssertUnwindSafe(|| {
                drop(
                    batch_of(executor.as_ref(), BatchItems::stateless(1000, grain), |index| {
                        assert!(index < 9, "{index}")
                    })
                    .outputs_or_resume(),
                );
            }));
            let first = first.expect_err("the first panic is raised before an output is read");
            assert_eq!(panic_message(first.as_ref()), Some("9"), "{name} by {grain}");
            let indexes: Vec<u32> = mapped.panics().iter().map(|panic| panic.index).collect();
            assert_eq!(indexes, (0..1000).step_by(5).collect::<Vec<_>>(), "{name} by {grain}");
            for (index, result) in (0..1000).zip(mapped.results()) {
                match result {
                    Ok(output) => {
                        assert_eq!(output, index, "{name} by {grain}");
                        assert_ne!(index % 5, 0, "{name} by {grain}: {index} panics");
                    }
                    Err(record) => assert_eq!(record.message, format!("item {index} panics"), "{name} by {grain}"),
                }
            }
        }
    }
}

#[test]
fn batch_ends_with_the_first_not_supported_in_item_order() {
    for (name, executor) in batch_executors() {
        for grain in [1, 7, 64] {
            let outcome = catch_unwind(AssertUnwindSafe(|| {
                batch_of(executor.as_ref(), BatchItems::stateless(500, grain), |index| match index {
                    100 => panic!("item 100 panics"),
                    137 => not_supported("P2"),
                    200.. => not_supported("P3"),
                    _ => {}
                })
            }));
            let phase = outcome.err().and_then(|payload| payload.downcast_ref::<NotSupported>().copied());
            assert_eq!(phase, Some(NotSupported("P2")), "{name} by {grain}");
        }
    }
}

/// A worker's state that counts the live ones and the items it ran.
struct CountedState {
    alive: Arc<AtomicUsize>,
    items: u32,
}

impl CountedState {
    fn new(alive: &Arc<AtomicUsize>) -> Self {
        alive.fetch_add(1, Ordering::SeqCst);
        Self { alive: alive.clone(), items: 0 }
    }
}

impl Drop for CountedState {
    fn drop(&mut self) {
        self.alive.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Whatever the caller does next, an edit of the database among them, waits for no worker: at the batch's return no state
/// is alive and nobody holds what the work held, with fewer ranges than workers and with more.
#[test]
fn batch_drops_every_state_and_its_work_before_it_returns() {
    for threads in [1, 2, 8, 32] {
        let executor = ThreadExecutor::new(threads);
        let alive = Arc::new(AtomicUsize::new(0));
        let held = Arc::new(());
        for round in 0..200 {
            let count = 1 + round % 40;
            let states = (0..threads).map(|_| CountedState::new(&alive)).collect();
            let held_by_work = held.clone();
            batch_run(&executor, BatchItems { states, count, grain: 1 }, move |mut state: CountedState, claims| {
                while let Some(range) = claims.next_range() {
                    for index in range {
                        claims.item(index, || {
                            black_box(&held_by_work);
                            state.items += 1;
                            assert!(index != 3, "item 3 panics");
                        });
                    }
                }
            });
            assert_eq!(alive.load(Ordering::SeqCst), 0, "{threads} threads, round {round}");
            assert_eq!(Arc::strong_count(&held), 1, "{threads} threads, round {round}");
        }
    }
}

/// A panic outside every item, here as a worker makes its state, reaches the caller once the other workers left, takes
/// every state along and leaves the pool working, even when no worker is left to claim the items.
#[test]
fn batch_raises_a_panic_outside_its_items_and_drops_every_state() {
    for (name, executor) in batch_executors() {
        for panicking in [1, usize::MAX] {
            let alive = Arc::new(AtomicUsize::new(0));
            let states = (0..executor.thread_count()).map(|_| CountedState::new(&alive)).collect();
            let joined = AtomicUsize::new(0);
            let outcome = catch_unwind(AssertUnwindSafe(|| {
                batch_run(
                    executor.as_ref(),
                    BatchItems { states, count: 100, grain: 1 },
                    move |_state: CountedState, claims| {
                        assert!(joined.fetch_add(1, Ordering::SeqCst) >= panicking, "the state cannot be made");
                        while let Some(range) = claims.next_range() {
                            claims.item(range.start, || {});
                        }
                    },
                )
            }));
            let payload = outcome.err().unwrap_or_else(|| panic!("{name}: the panic reaches the caller"));
            assert_eq!(panic_message(payload.as_ref()), Some("the state cannot be made"), "{name}");
            assert_eq!(alive.load(Ordering::SeqCst), 0, "{name}");
            assert_eq!(
                batch_of(executor.as_ref(), BatchItems::stateless(100, 1), |_| ()).outputs_or_resume().count(),
                100,
                "{name}"
            );
        }
    }
}

/// How long a batch of a few empty items may take on a loaded machine before it counts as hung.
const BATCH_LIMIT_NS: u64 = 60_000_000_000;

/// Runs `work` on a thread of its own and fails when it panics or hangs, whose threads are left behind.
#[track_caller]
fn batch_ends<Work>(case: &str, work: Work)
where
    Work: Fn() + Send + Sync + 'static,
{
    let watched = watched_run(Arc::new(move |_| work()), 0, 1, &RealClock::new(), BATCH_LIMIT_NS).unwrap();
    assert_eq!(watched.hang, None, "{case}: the batch hangs");
    assert!(watched.panics.is_empty(), "{case}: {:?}", watched.panics);
}

/// The message of the panic that ends a batch of two ranges whose work never claims one.
fn unclaimed_batch_message(executor: &dyn Executor, work_panics: bool) -> Option<String> {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        batch_run(executor, BatchItems::stateless(2, 1), move |(): (), _claims: &mut Claims<'_, ()>| {
            assert!(!work_panics, "the state cannot be made");
        })
    }));
    let payload = outcome.err()?;
    panic_message(payload.as_ref()).map(str::to_owned)
}

/// The start of what `unclaimed_batch_message` gives.
fn unclaimed_batch_start(work_panics: bool) -> &'static str {
    match work_panics {
        true => "the state cannot be made",
        false => "item 0 of a batch ran a number of times other than once",
    }
}

/// Every worker is inside a batch of its own whose work left by a panic or returned early, so none is free to claim what
/// it left.
#[test]
fn batches_of_workers_that_all_wait_end_when_their_work_claims_nothing() {
    for work_panics in [true, false] {
        batch_ends(&format!("the work panics: {work_panics}"), move || {
            let executor = Arc::new(ThreadExecutor::new(2));
            let (inner, both_started) = (executor.clone(), Barrier::new(2));
            let messages = batch_of(executor.as_ref(), BatchItems::stateless(2, 1), move |_| {
                both_started.wait();
                unclaimed_batch_message(inner.as_ref(), work_panics)
            });
            for message in messages.outputs_or_resume() {
                let message = message.expect("the batch ends with a panic");
                assert!(message.starts_with(unclaimed_batch_start(work_panics)), "{message}");
            }
        });
    }
}

/// One worker waits in a nested run for the job that another took from it, whose batch leaves its ranges unclaimed.
#[test]
fn batch_of_a_stolen_job_ends_when_its_work_claims_nothing() {
    for work_panics in [true, false] {
        batch_ends(&format!("the work panics: {work_panics}"), move || {
            let executor = Arc::new(ThreadExecutor::new(2));
            let message = Arc::new(Mutex::new(None));
            let (inner, found) = (executor.clone(), message.clone());
            executor.run(Box::new(move |_: &Spawner| {
                let waiting_thread = std::thread::current().id();
                let both_started = Arc::new(Barrier::new(2));
                let batch_executor = inner.clone();
                inner.run(Box::new(move |spawner: &Spawner| {
                    for _ in 0..2 {
                        let (executor, found, both_started) =
                            (batch_executor.clone(), found.clone(), both_started.clone());
                        spawner.spawn(Box::new(move |_: &Spawner| {
                            both_started.wait();
                            if std::thread::current().id() != waiting_thread {
                                *found.lock().unwrap() = unclaimed_batch_message(executor.as_ref(), work_panics);
                            }
                        }));
                    }
                }));
            }));
            let message = message.lock().unwrap().take().expect("the stolen job's batch ends with a panic");
            assert!(message.starts_with(unclaimed_batch_start(work_panics)), "{message}");
        });
    }
}

/// Work that leaves an item out is a mistake of the caller, never an output missing in silence.
#[test]
fn batch_that_skips_an_item_panics() {
    for (name, executor) in batch_executors() {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            batch_run(executor.as_ref(), BatchItems::stateless(100, 10), |(): (), claims| {
                while let Some(range) = claims.next_range() {
                    for index in range.filter(|index| *index != 55) {
                        claims.item(index, || {});
                    }
                }
            })
        }));
        let payload = outcome.err().unwrap_or_else(|| panic!("{name}: the skipped item is a panic"));
        let message = panic_message(payload.as_ref()).unwrap_or_default();
        assert!(message.starts_with("item 55 of a batch ran a number of times other than once"), "{name}: {message}");
    }
}

/// Items that wait for each other, one per thread, end only when every worker joins, which a lost wake would prevent.
#[test]
fn batch_wakes_a_worker_for_each_range() {
    for ranges in [2u32, 8, 32] {
        let threads = ranges as usize;
        let executor = ThreadExecutor::new(threads);
        for round in 0..200 {
            // Every other round leaves the workers time to fall asleep.
            if round % 2 == 0 {
                std::thread::yield_now();
            }
            let barrier = Barrier::new(threads);
            batch_of(&executor, BatchItems::stateless(ranges, 1), move |_| {
                barrier.wait();
            });
        }
    }
}

#[test]
fn batch_of_one_range_runs_on_the_calling_thread_and_a_map_of_one_item_on_a_worker() {
    let executor = ThreadExecutor::new(4);
    let threads_of = |count, grain| -> Vec<ThreadId> {
        batch_of(&executor, BatchItems::stateless(count, grain), |_| std::thread::current().id())
            .outputs_or_resume()
            .collect()
    };
    let here = std::thread::current().id();
    assert_eq!(threads_of(64, 64), [here; 64]);
    assert!(!threads_of(65, 64).contains(&here), "a caller outside the pool works in no larger batch");
    let mapped = map(&executor, vec![()], Arc::new(|()| std::thread::current().id()));
    assert_ne!(mapped, [Ok(here)]);
}

/// Batches inside the items of a batch and inside spawned jobs, every one ending, a worker's state meeting no second item
/// while one runs.
#[test]
fn nested_batches_finish_at_2_to_8_threads() {
    for threads in 2..=8 {
        let executor = Arc::new(ThreadExecutor::new(threads));
        for round in 0..100 {
            let inner = executor.clone();
            let mapped = batch_run(
                executor.as_ref(),
                BatchItems { states: (0..threads).map(|_| AtomicBool::new(false)).collect(), count: 12, grain: 1 },
                move |is_busy: AtomicBool, claims| {
                    while let Some(range) = claims.next_range() {
                        claims.item(range.start, || {
                            assert!(!is_busy.swap(true, Ordering::SeqCst), "the state runs one item at a time");
                            let sum =
                                batch_of(inner.as_ref(), BatchItems::stateless(40, 3), |index| square(index.into()))
                                    .outputs_or_resume()
                                    .fold(0, u64::wrapping_add);
                            is_busy.store(false, Ordering::SeqCst);
                            sum
                        });
                    }
                },
            );
            let expected = (0..40).map(square).fold(0, u64::wrapping_add);
            assert!(mapped.outputs_or_resume().all(|sum| sum == expected), "{threads} threads, round {round}");
            let total = Arc::new(AtomicU64::new(0));
            let (spawned_total, spawned_executor) = (total.clone(), executor.clone());
            executor.run(Box::new(move |spawner: &Spawner| {
                for index in 0..6 {
                    let (total, executor) = (spawned_total.clone(), spawned_executor.clone());
                    let job = move |_: &Spawner| {
                        let outputs =
                            batch_of(executor.as_ref(), BatchItems::stateless(20, 2), |_| 1).outputs_or_resume();
                        total.fetch_add(outputs.sum(), Ordering::SeqCst);
                    };
                    match index % 2 {
                        0 => spawner.spawn(Box::new(job)),
                        _ => spawner.spawn_background(Box::new(job)),
                    }
                }
            }));
            assert_eq!(total.load(Ordering::SeqCst), 120, "{threads} threads, round {round}");
        }
    }
}

/// The order a seed runs a batch's items in, nested ones among them, and the clock behind it are those of a root job that
/// spawns a job per item, so a recorded seed replays however its phase runs.
#[test]
fn simulated_batch_draws_as_one_job_per_item_does() {
    const ITEMS: u32 = 40;
    /// Runs items as one batch or as one job each and keeps the order they ran in, an inner item beside the outer one.
    #[derive(Clone)]
    struct Recorder {
        executor: Arc<SimulatedExecutor>,
        is_batch: bool,
        order: Arc<Mutex<Vec<(u32, u32)>>>,
    }
    impl Recorder {
        /// Records the item, and for every eighth runs four more inside it.
        fn item_run(&self, index: u32) {
            lock(&self.order).push((index, u32::MAX));
            if index.is_multiple_of(8) {
                let order = self.order.clone();
                self.items_run(4, move |inner| lock(&order).push((index, inner)));
            }
        }

        fn items_run<Work>(&self, count: u32, work: Work)
        where
            Work: Fn(u32) + Send + Sync + 'static,
        {
            if self.is_batch {
                batch_of(self.executor.as_ref(), BatchItems::stateless(count, 1), work);
                return;
            }
            let work = Arc::new(work);
            self.executor.run(Box::new(move |spawner: &Spawner| {
                for index in 0..count {
                    let work = work.clone();
                    spawner.spawn(Box::new(move |_: &Spawner| work(index)));
                }
            }));
        }
    }
    for seed in 0..50 {
        let run = |is_batch: bool| {
            let clock = Arc::new(SimulatedClock::new());
            let executor = Arc::new(SimulatedExecutor::with_clock(Seed(seed), clock.clone()));
            let recorder = Recorder { executor, is_batch, order: Arc::default() };
            for count in [0, 1, ITEMS] {
                let inner = recorder.clone();
                recorder.items_run(count, move |index| inner.item_run(index));
            }
            let order = lock(&recorder.order).clone();
            (order, clock.now_ns())
        };
        assert_eq!(run(true), run(false), "seed {seed}");
    }
}

/// Random counts, grains, numbers of states and items that panic: every executor gives the outputs and panics of a plain
/// loop, each state serving one worker and living no longer than the batch.
#[test]
fn batch_matches_a_plain_loop() {
    let executors = batch_executors();
    let test = SeededTest { target: "harness", name: "batch_matches_a_plain_loop", seeds_full: 200 };
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let count = u32::try_from(random.below(300)).unwrap();
        let grain = 1 + u32::try_from(random.below(80)).unwrap();
        let state_count = 1 + random.below(40);
        let panicking: Arc<Vec<bool>> = Arc::new((0..count).map(|_| random.happens(100)).collect());
        for (name, executor) in &executors {
            let alive = Arc::new(AtomicUsize::new(0));
            let states = (0..state_count).map(|_| CountedState::new(&alive)).collect();
            let panics_at = panicking.clone();
            let mapped = batch_run(
                executor.as_ref(),
                BatchItems { states, count, grain },
                move |mut state: CountedState, claims| {
                    while let Some(range) = claims.next_range() {
                        for index in range {
                            claims.item(index, || {
                                state.items += 1;
                                assert!(!panics_at[index as usize], "item {index} panics");
                                square(index.into())
                            });
                        }
                    }
                },
            );
            if alive.load(Ordering::SeqCst) != 0 {
                return Err(format!("{name}: a state outlives its batch"));
            }
            let results: Vec<Result<u64, String>> =
                mapped.results().map(|result| result.map_err(|record| record.message)).collect();
            let expected: Vec<Result<u64, String>> = (0..count)
                .map(|index| match panicking[index as usize] {
                    true => Err(format!("item {index} panics")),
                    false => Ok(square(index.into())),
                })
                .collect();
            if results != expected {
                return Err(format!("{name}: {count} items by {grain} differ from the loop"));
            }
        }
        Ok(())
    });
}

/// Single spawns onto a pool whose workers fall asleep between them: a lost wake hangs the run.
#[test]
fn single_jobs_wake_a_sleeping_pool_every_time() {
    let executor = ThreadExecutor::new(4);
    let count = Arc::new(AtomicUsize::new(0));
    for _ in 0..2_000 {
        let counted = count.clone();
        executor.run(Box::new(move |_: &Spawner| {
            counted.fetch_add(1, Ordering::Relaxed);
        }));
    }
    assert_eq!(count.load(Ordering::Relaxed), 2_000);
}

/// A binary tree of spawns `depth` deep, counting the jobs that ran.
fn spawn_tree(spawner: &Spawner, depth: u32, count: Arc<AtomicUsize>) {
    count.fetch_add(1, Ordering::Relaxed);
    if depth == 0 {
        return;
    }
    for _ in 0..2 {
        let count = count.clone();
        spawner.spawn(Box::new(move |spawner: &Spawner| spawn_tree(spawner, depth - 1, count)));
    }
}

#[test]
fn run_waits_for_every_transitively_spawned_job() {
    for (name, executor) in executors() {
        let count = Arc::new(AtomicUsize::new(0));
        let root_count = count.clone();
        executor.run(Box::new(move |spawner: &Spawner| spawn_tree(spawner, 10, root_count)));
        assert_eq!(count.load(Ordering::Relaxed), (1 << 11) - 1, "{name}");
    }
}

#[test]
fn run_reraises_a_job_panic_after_the_other_jobs_finish() {
    for (name, executor) in executors() {
        let count = Arc::new(AtomicUsize::new(0));
        let root_count = count.clone();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            executor.run(Box::new(move |spawner: &Spawner| {
                for index in 0..100 {
                    let count = root_count.clone();
                    spawner.spawn(Box::new(move |_: &Spawner| {
                        assert!(index != 37, "job 37 panics");
                        count.fetch_add(1, Ordering::Relaxed);
                    }));
                }
            }));
        }));
        assert!(outcome.is_err(), "{name}: the panic reaches the caller");
        assert_eq!(count.load(Ordering::Relaxed), 99, "{name}: the other jobs ran");
    }
}

/// `spawn_background`'s jobs run once no other job is ready, those of a job that runs meanwhile among them; a run a
/// job waits for ends though only its own jobs could end it.
#[test]
fn background_jobs_run_after_the_others() {
    let order = |executor: &dyn Executor| {
        let order = Arc::new(Mutex::new(Vec::new()));
        let recorded = order.clone();
        executor.run(Box::new(move |spawner: &Spawner| {
            for index in 0..8 {
                let order = recorded.clone();
                spawner.spawn_background(Box::new(move |_: &Spawner| order.lock().unwrap().push((1, index))));
            }
            for index in 0..8 {
                let order = recorded.clone();
                spawner.spawn(Box::new(move |spawner: &Spawner| {
                    let spawned = order.clone();
                    spawner.spawn(Box::new(move |_: &Spawner| spawned.lock().unwrap().push((0, index + 8))));
                    order.lock().unwrap().push((0, index));
                }));
            }
        }));
        let order = order.lock().unwrap().clone();
        assert_eq!(order.len(), 24, "run returned after every job");
        order
    };
    for seed in 0..100 {
        let order = order(&SimulatedExecutor::new(Seed(seed)));
        assert!(order.is_sorted_by_key(|&(priority, _)| priority), "seed {seed}: {order:?}");
    }
    assert!(order(&ThreadExecutor::new(1)).is_sorted_by_key(|&(priority, _)| priority));
    for threads in [2, 8] {
        order(&ThreadExecutor::new(threads));
        let executor = Arc::new(ThreadExecutor::new(threads));
        let count = Arc::new(AtomicUsize::new(0));
        let (inner, total) = (executor.clone(), count.clone());
        executor.run(Box::new(move |spawner: &Spawner| {
            for _ in 0..32 {
                let (inner, total) = (inner.clone(), total.clone());
                spawner.spawn_background(Box::new(move |_: &Spawner| {
                    inner.run(Box::new(move |spawner: &Spawner| {
                        for _ in 0..4 {
                            let total = total.clone();
                            spawner.spawn_background(Box::new(move |_: &Spawner| {
                                total.fetch_add(1, Ordering::SeqCst);
                            }));
                        }
                    }));
                }));
            }
        }));
        assert_eq!(count.load(Ordering::SeqCst), 128, "{threads} threads");
    }
}

#[test]
fn run_nested_inside_a_job_finishes() {
    let executor = Arc::new(ThreadExecutor::new(2));
    let results = Arc::new(Mutex::new(Vec::new()));
    let inner_executor = executor.clone();
    let inner_results = results.clone();
    executor.run(Box::new(move |spawner: &Spawner| {
        for _ in 0..4 {
            let executor = inner_executor.clone();
            let results = inner_results.clone();
            spawner.spawn(Box::new(move |_: &Spawner| {
                let squares = map(executor.as_ref(), (0..50).collect(), Arc::new(square));
                results.lock().expect("no job panics holding the results").push(squares.len());
            }));
        }
    }));
    assert_eq!(*results.lock().expect("the results lock"), [50; 4]);
}

#[test]
fn nested_maps_finish_many_times_at_2_to_8_threads() {
    for threads in 2..=8 {
        let executor = Arc::new(ThreadExecutor::new(threads));
        for round in 0..200 {
            let inner_executor = executor.clone();
            let work = Arc::new(move |item: u64| {
                let inner =
                    map(inner_executor.as_ref(), (0..4).map(|offset| item + offset).collect(), Arc::new(square));
                inner.into_iter().filter_map(Result::ok).fold(0, u64::wrapping_add)
            });
            let results = map(executor.as_ref(), (0..8).collect(), work);
            assert_eq!(results.len(), 8, "{threads} threads, round {round}");
            assert!(results.iter().all(Result::is_ok), "{threads} threads, round {round}");
        }
    }
}

/// The context the hook test carries from each spawning thread to its jobs, and the count of its guards dropped.
#[derive(Clone)]
struct Probe {
    value: u64,
    guards_dropped: Arc<AtomicUsize>,
}

thread_local! {
    static PROBE: RefCell<Option<Probe>> = const { RefCell::new(None) };
}

struct ProbeGuard {
    previous: Option<Probe>,
}

impl Drop for ProbeGuard {
    fn drop(&mut self) {
        if let Some(installed) = PROBE.replace(self.previous.take()) {
            installed.guards_dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn probe_capture() -> Box<dyn Any + Send> {
    Box::new(PROBE.with_borrow(Clone::clone))
}

fn probe_install(context: Box<dyn Any + Send>) -> Box<dyn Any> {
    let probe = context.downcast::<Option<Probe>>().map_or(None, |probe| *probe);
    Box::new(ProbeGuard { previous: PROBE.replace(probe) })
}

/// Adds the hook for the process, once for every test that uses it.
fn probe_hook_register() {
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| context_hook_set(probe_capture, probe_install));
}

fn probe_value() -> Option<u64> {
    PROBE.with_borrow(|probe| probe.as_ref().map(|probe| probe.value))
}

/// Asserts the job sees `expected`, its spawner's value, then spawns two children under values of their own.
fn probe_tree(spawner: &Spawner, depth: u32, expected: u64, jobs: Arc<AtomicUsize>) {
    assert_eq!(probe_value(), Some(expected), "a job sees its spawner's context");
    jobs.fetch_add(1, Ordering::Relaxed);
    if depth == 0 {
        return;
    }
    for child in 0..2 {
        let value = expected * 2 + child;
        PROBE.with_borrow_mut(|probe| {
            if let Some(probe) = probe {
                probe.value = value;
            }
        });
        let jobs = jobs.clone();
        spawner.spawn(Box::new(move |spawner: &Spawner| probe_tree(spawner, depth - 1, value, jobs)));
    }
}

#[test]
fn context_hook_carries_the_spawners_context_to_every_job() {
    probe_hook_register();
    for (name, executor) in executors() {
        let guards_dropped = Arc::new(AtomicUsize::new(0));
        let jobs = Arc::new(AtomicUsize::new(0));
        PROBE.set(Some(Probe { value: 1, guards_dropped: guards_dropped.clone() }));
        let root_jobs = jobs.clone();
        executor.run(Box::new(move |spawner: &Spawner| probe_tree(spawner, 6, 1, root_jobs)));
        assert_eq!(probe_value(), Some(1), "{name}: the calling thread's context is restored");
        PROBE.set(None);
        let job_count = (1 << 7) - 1;
        assert_eq!(jobs.load(Ordering::Relaxed), job_count, "{name}");
        assert_eq!(guards_dropped.load(Ordering::Relaxed), job_count, "{name}: each job's guard is dropped");
    }
}

#[test]
fn a_job_works_in_its_spawners_memory_and_in_a_lane_of_its_worker() {
    for (name, executor) in executors() {
        let platform = Platform::simulated(Seed(1), Faults::NONE);
        let _entered = memory::current_replace(Some(&platform.memory));
        let worker_max =
            if name.ends_with("threads") && executor.thread_count() > 1 { executor.thread_count() } else { 0 };
        let spans = map(
            executor.as_ref(),
            (1..=64).collect(),
            Arc::new(|units: u32| (memory::current().take(units), memory::worker_index())),
        );
        assert_eq!(platform.memory.counts().units_taken, (1..=64).sum::<u32>(), "{name}: every span is the platform's");
        for span in &spans {
            let worker = span.as_ref().expect("no job panics").1 as usize;
            assert_eq!(worker.clamp(worker_max.min(1), worker_max), worker, "{name}");
        }
        drop(spans);
        assert_eq!(platform.memory.counts().units_taken, 0, "{name}");
    }
    assert_eq!(memory::worker_index(), 0, "this thread is no worker");
}

/// What `run` raises for a `job` on a pool, `panic_on_a_pool`.
fn job_panic_on_a_pool<Work>(job: Work) -> Option<String>
where
    Work: Fn() + Send + Sync + Copy + 'static,
{
    panic_on_a_pool(move |executor| executor.run(Box::new(move |_| job())))
}

/// What `run` raises on a pool of two threads in a memory entered, which must end within ten seconds. The pool then runs
/// jobs in that memory as before.
fn panic_on_a_pool<Work>(run: Work) -> Option<String>
where
    Work: Fn(&ThreadExecutor) + Send + Sync + 'static,
{
    const JOB_LIMIT_NS: u64 = 10_000_000_000;
    let raised = Arc::new(Mutex::new(None));
    let kept = raised.clone();
    let work = move |_: usize| {
        let platform = Platform::simulated(Seed(1), Faults::NONE);
        let _entered = memory::current_replace(Some(&platform.memory));
        let executor = ThreadExecutor::new(2);
        let ended = catch_unwind(AssertUnwindSafe(|| run(&executor)));
        let message = |payload: Box<dyn Any + Send>| payload.downcast::<PanicRecord>().map(|record| record.message);
        *kept.lock().unwrap() = ended.err().map(|payload| message(payload).expect("a job's panic is a record"));
        let taken = map(&executor, vec![1; 64], Arc::new(|units: u32| memory::current().take(units)));
        assert!(taken.iter().all(Result::is_ok));
        assert_eq!(platform.memory.counts().units_taken, 64, "each job works in the memory entered");
    };
    let watched = watched_run(Arc::new(work), 0, 1, &RealClock::new(), JOB_LIMIT_NS).unwrap();
    assert_eq!((watched.hang, watched.panics), (None, Vec::new()));
    raised.lock().unwrap().take()
}

/// Two guards of a job that drop in the order they were made, the wrong one.
struct GuardsHeld {
    _first: Option<memory::CurrentGuard>,
    _second: Option<memory::CurrentGuard>,
}

impl GuardsHeld {
    fn two_memories_entered() -> Self {
        let [first, second] = [0, 1].map(|seed| Platform::simulated(Seed(seed), Faults::NONE).memory);
        Self { _first: memory::current_replace(Some(&first)), _second: memory::current_replace(Some(&second)) }
    }
}

const GUARD_REFUSED: &str = "the memory entered last is left first";

#[test]
fn a_job_that_leaves_memories_out_of_order_is_reported_and_its_pool_goes_on() {
    assert_eq!(job_panic_on_a_pool(|| drop(GuardsHeld::two_memories_entered())).as_deref(), Some(GUARD_REFUSED));
}

#[test]
fn a_job_that_unwinds_through_memories_held_out_of_order_reports_its_own_panic_alone() {
    let caught = || {
        let unwound = catch_unwind(|| {
            let _held = GuardsHeld::two_memories_entered();
            panic!("its own");
        });
        assert!(unwound.is_err());
    };
    assert_eq!(job_panic_on_a_pool(caught), None, "the job caught it");
    let raised = || {
        let _held = GuardsHeld::two_memories_entered();
        panic!("its own");
    };
    assert_eq!(job_panic_on_a_pool(raised).as_deref(), Some("its own"));
}

#[test]
fn a_job_that_never_leaves_a_memory_is_reported_and_its_pool_goes_on() {
    assert_eq!(
        job_panic_on_a_pool(|| std::mem::forget(GuardsHeld::two_memories_entered())).as_deref(),
        Some(GUARD_REFUSED)
    );
}

/// A payload that panics once more where it is dropped, after the job.
#[test]
fn a_job_whose_payload_panics_is_reported_and_its_pool_goes_on() {
    struct Payload;
    impl Drop for Payload {
        fn drop(&mut self) {
            panic!("the payload's own");
        }
    }
    let raised = job_panic_on_a_pool(|| panic_any(Payload));
    assert_eq!(raised.as_deref(), Some("a panic without a message"));
}

/// A guard of a batch's context refuses what an item left behind after the item has ended, on each worker that ran one.
#[test]
fn a_batch_whose_items_never_leave_a_memory_is_reported_and_its_pool_goes_on() {
    let raised = panic_on_a_pool(|executor| {
        batch_of(executor, BatchItems::stateless(64, 1), |_| std::mem::forget(GuardsHeld::two_memories_entered()));
    });
    assert_eq!(raised.as_deref(), Some(GUARD_REFUSED));
}

#[test]
fn a_batch_whose_item_leaves_memories_out_of_order_reports_that_item_alone() {
    let raised = panic_on_a_pool(|executor| {
        let mapped = batch_of(executor, BatchItems::stateless(64, 1), |index| {
            if index == 7 {
                drop(GuardsHeld::two_memories_entered());
            }
        });
        for (index, result) in mapped.results().enumerate() {
            assert_eq!(result.err().map(|record| record.message).as_deref(), (index == 7).then_some(GUARD_REFUSED));
        }
    });
    assert_eq!(raised, None);
}

/// The panic of the work comes first, and the guard's after it is dropped.
#[test]
fn a_batch_whose_work_panics_with_a_memory_left_open_reports_its_own_panic() {
    let raised = panic_on_a_pool(|executor| {
        batch_run(executor, BatchItems::stateless(64, 1), |(): (), _: &mut Claims<'_, ()>| {
            std::mem::forget(GuardsHeld::two_memories_entered());
            panic!("its own");
        });
    });
    assert_eq!(raised.as_deref(), Some("its own"));
}

/// A batch installs its caller's context once per worker that joins, and every guard is gone when it returns.
#[test]
fn context_hook_carries_the_callers_context_to_every_worker_of_a_batch() {
    probe_hook_register();
    for threads in [2, 8, 32] {
        let executor = ThreadExecutor::new(threads);
        let guards_dropped = Arc::new(AtomicUsize::new(0));
        PROBE.set(Some(Probe { value: 5, guards_dropped: guards_dropped.clone() }));
        let values = batch_of(&executor, BatchItems::stateless(1000, 1), |_| probe_value());
        PROBE.set(None);
        assert!(values.outputs_or_resume().all(|value| value == Some(5)), "{threads} threads");
        let dropped = guards_dropped.load(Ordering::Relaxed);
        assert!((1..=threads).contains(&dropped), "{threads} threads: {dropped} guards");
    }
}

/// 192 frames of 64 KB each, 12 MB in all, past the 8 MB of a default thread stack.
fn recurse_deep(depth: u32) -> u64 {
    let frame = black_box([depth as u8; 64 * 1024]);
    if depth == 0 {
        return u64::from(frame[0]);
    }
    recurse_deep(depth - 1) + u64::from(black_box(&frame)[1])
}

#[test]
fn worker_stack_holds_a_recursion_past_8_megabytes() {
    let executor = ThreadExecutor::new(2);
    let results = map(&executor, vec![192u32], Arc::new(recurse_deep));
    assert_eq!(results, [Ok((1..=192).sum::<u64>())]);
}

#[test]
fn simulated_executor_orders_vary_by_seed_and_replay() {
    let order_of = |seed: u64| {
        let order = Arc::new(Mutex::new(Vec::new()));
        let root_order = order.clone();
        SimulatedExecutor::new(Seed(seed)).run(Box::new(move |spawner: &Spawner| {
            for index in 0..20 {
                let order = root_order.clone();
                spawner.spawn(Box::new(move |_: &Spawner| order.lock().expect("the order locks").push(index)));
            }
        }));
        order.lock().expect("the order locks").clone()
    };
    assert_eq!(order_of(1), order_of(1));
    assert_ne!(order_of(1), order_of(2));
    let mut sorted = order_of(3);
    sorted.sort_unstable();
    assert_eq!(sorted, (0..20).collect::<Vec<_>>());
}

#[test]
fn thread_executor_reports_its_thread_count() {
    assert_eq!(ThreadExecutor::new(1).thread_count(), 1);
    assert_eq!(ThreadExecutor::new(0).thread_count(), 1);
    assert_eq!(ThreadExecutor::new(4).thread_count(), 4);
    assert_eq!(SimulatedExecutor::new(Seed(0)).thread_count(), 1);
}

#[test]
fn thread_executor_refuses_more_threads_than_a_session_records() {
    for count in [THREAD_COUNT_MAX + 1, usize::MAX] {
        let error = ThreadExecutor::try_new(count).err().expect("the count is refused");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "{count} threads");
        assert!(error.to_string().contains(&THREAD_COUNT_MAX.to_string()), "{error}");
    }
}

const WATCHED_CALL_COUNT: usize = 1000;
const WATCHED_LIMIT_NS: u64 = 10_000_000_000;

#[test]
fn watched_run_calls_each_index_once_in_order() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let recorded = calls.clone();
    let work = Arc::new(move |index: usize| recorded.lock().unwrap().push(index));
    let watched = watched_run(work, 10, WATCHED_CALL_COUNT, &RealClock::new(), WATCHED_LIMIT_NS).unwrap();
    assert_eq!(*calls.lock().unwrap(), (10..WATCHED_CALL_COUNT).collect::<Vec<_>>());
    assert!(watched.panics.is_empty());
    assert_eq!(watched.hang, None);
}

#[test]
fn watched_run_catches_each_panic_with_its_index_and_goes_on() {
    let finished = Arc::new(AtomicUsize::new(0));
    let counted = finished.clone();
    let work = Arc::new(move |index: usize| {
        assert!(index % 100 != 7, "index {index} panics");
        counted.fetch_add(1, Ordering::AcqRel);
    });
    let watched = watched_run(work, 0, WATCHED_CALL_COUNT, &RealClock::new(), WATCHED_LIMIT_NS).unwrap();
    let expected: Vec<WatchedPanic> = (0..WATCHED_CALL_COUNT)
        .filter(|index| index % 100 == 7)
        .map(|index| WatchedPanic { index, message: format!("index {index} panics") })
        .collect();
    assert_eq!(watched.panics, expected);
    assert_eq!(finished.load(Ordering::Acquire), WATCHED_CALL_COUNT - expected.len());
}

/// A clock standing still until the hung call starts it, then moving on by `step_ns` at each reading, so the
/// watchdog's looks alone pass its time.
struct SteppingClock {
    now: SimulatedClock,
    stepping: AtomicBool,
    step_ns: u64,
}

impl Clock for SteppingClock {
    fn now_ns(&self) -> u64 {
        if self.stepping.load(Ordering::Acquire) {
            self.now.advance(self.step_ns);
        }
        self.now.now_ns()
    }
}

#[test]
fn watched_run_ends_at_hang_and_abandons_its_thread() {
    let limit_ns = 20_000_000;
    let gate = Arc::new(Mutex::new(()));
    let held = gate.lock().unwrap();
    let blocked = gate.clone();
    let clock =
        Arc::new(SteppingClock { now: SimulatedClock::new(), stepping: AtomicBool::new(false), step_ns: 1_000_000 });
    let started = clock.clone();
    let work = Arc::new(move |index: usize| {
        if index == 5 {
            started.stepping.store(true, Ordering::Release);
            drop(blocked.lock());
        }
    });
    let watched = watched_run(work, 0, 10, clock.as_ref(), limit_ns).unwrap();
    drop(held);
    let hang = watched.hang.expect("the blocked call is a hang");
    assert_eq!(hang.index, 5);
    assert!((limit_ns + 1..limit_ns * 2).contains(&hang.ns), "claimed within the limit: {} ns", hang.ns);
    assert!(watched.slowest_ns <= limit_ns, "a finished call took {} ns", watched.slowest_ns);
}

/// A clock whose first readings stand for a watchdog that stalled: at reading `STALL_READING` call 0 has just ended and
/// two limits have passed, and from then on it stands still but for one nanosecond a reading.
struct StalledClock {
    readings: AtomicU64,
    call_started: Arc<AtomicUsize>,
    call_released: Arc<AtomicBool>,
    stall_ns: u64,
}

impl Clock for StalledClock {
    fn now_ns(&self) -> u64 {
        let reading = self.readings.fetch_add(1, Ordering::AcqRel);
        if reading == STALL_READING {
            self.call_released.store(true, Ordering::Release);
            while self.call_started.load(Ordering::Acquire) < 2 {
                std::hint::spin_loop();
            }
        }
        if reading < STALL_READING { reading } else { self.stall_ns + reading }
    }
}

/// The reading the stall ends at, counted from 0, past the watchdog's first look.
const STALL_READING: u64 = 4;
const STALLED_LOOKS: u64 = 20;

#[test]
fn watched_run_stalled_past_the_limit_claims_no_call_that_barely_ran() {
    let limit_ns = 1_000_000;
    let call_started = Arc::new(AtomicUsize::new(0));
    let call_released = Arc::new(AtomicBool::new(false));
    let clock = Arc::new(StalledClock {
        readings: AtomicU64::new(0),
        call_started: call_started.clone(),
        call_released: call_released.clone(),
        stall_ns: limit_ns * 2,
    });
    let looks = clock.clone();
    let work = Arc::new(move |index: usize| {
        call_started.fetch_add(1, Ordering::AcqRel);
        while index == 0 && !call_released.load(Ordering::Acquire) {
            std::hint::spin_loop();
        }
        while index == 1 && looks.readings.load(Ordering::Acquire) < STALL_READING + STALLED_LOOKS {
            std::hint::spin_loop();
        }
    });
    let watched = watched_run(work, 0, 2, clock.as_ref(), limit_ns).unwrap();
    assert_eq!(watched.hang, None, "the second call ran {STALLED_LOOKS} ns by the clock");
}

/// A clock whose readings stand for a watchdog that got the processor late: each returns once the first call has ended,
/// or after a tenth of a second when no call runs yet.
struct LateClock {
    now: SimulatedClock,
    call_ended: AtomicBool,
}

impl Clock for LateClock {
    fn now_ns(&self) -> u64 {
        let real = RealClock::new();
        while !self.call_ended.load(Ordering::Acquire) && real.now_ns() < 100_000_000 {
            std::hint::spin_loop();
        }
        self.now.now_ns()
    }
}

#[test]
fn watched_run_counts_a_first_call_that_ends_before_the_watchdog_looks() {
    let call_ns = 1_000;
    let clock = Arc::new(LateClock { now: SimulatedClock::new(), call_ended: AtomicBool::new(false) });
    let called = clock.clone();
    let work = Arc::new(move |_: usize| {
        called.now.advance(call_ns);
        called.call_ended.store(true, Ordering::Release);
    });
    let watched = watched_run(work, 0, 1, clock.as_ref(), 1_000_000).unwrap();
    assert_eq!(watched.slowest_ns, call_ns, "the call took all the time the clock passed");
}

/// A panic's payload whose drop, after its call has returned, starts the clock and holds the runner there until the
/// watchdog has read it `RETURNED_READINGS` times, or for a second when the watchdog stops looking.
struct HoldingPayload(Arc<SteppingClock>);

const RETURNED_READINGS: u64 = 8;

impl Drop for HoldingPayload {
    fn drop(&mut self) {
        let clock = &self.0;
        let real = RealClock::new();
        clock.stepping.store(true, Ordering::Release);
        while clock.now.now_ns() < RETURNED_READINGS * clock.step_ns && real.now_ns() < 1_000_000_000 {
            std::hint::spin_loop();
        }
    }
}

#[test]
fn watched_run_stalled_after_its_last_call_claims_no_call_past_the_end() {
    let limit_ns = 1_000_000;
    let clock =
        Arc::new(SteppingClock { now: SimulatedClock::new(), stepping: AtomicBool::new(false), step_ns: limit_ns * 2 });
    let held = clock.clone();
    let work = Arc::new(move |_: usize| std::panic::panic_any(HoldingPayload(held.clone())));
    let watched = watched_run(work, 0, 1, clock.as_ref(), limit_ns).unwrap();
    assert_eq!(watched.hang, None, "the run has one call, index 0, and it returned");
    assert_eq!(watched.panics.len(), 1);
}

/// Every call jumps the clock past the limit and returns at once, so the watchdog's claim races each return.
#[test]
fn watched_run_runs_each_index_once_when_hang_races_return() {
    let limit_ns = 1000;
    let clock = Arc::new(SimulatedClock::new());
    let calls: Arc<Vec<AtomicUsize>> = Arc::new((0..WATCHED_CALL_COUNT).map(|_| AtomicUsize::new(0)).collect());
    let counted = calls.clone();
    let advanced = clock.clone();
    let work = Arc::new(move |index: usize| {
        advanced.advance(limit_ns + 1);
        counted[index].fetch_add(1, Ordering::AcqRel);
    });
    let mut hangs = Vec::new();
    let mut first = 0;
    loop {
        let watched = watched_run(work.clone(), first, WATCHED_CALL_COUNT, clock.as_ref(), limit_ns).unwrap();
        let Some(hang) = watched.hang else { break };
        hangs.push(hang.index);
        first = hang.index + 1;
    }
    assert!(hangs.windows(2).all(|pair| pair[0] < pair[1]));
    for (index, count) in calls.iter().enumerate() {
        assert_eq!(count.load(Ordering::Acquire), 1, "index {index} ran a number of times other than once");
    }
}

#[test]
fn watched_run_raises_not_supported_on_caller() {
    let work = Arc::new(|index: usize| {
        if index == 3 {
            not_supported("P4");
        }
    });
    let payload = catch_unwind(AssertUnwindSafe(|| watched_run(work, 0, 10, &RealClock::new(), WATCHED_LIMIT_NS)));
    let phase = payload.err().and_then(|payload| payload.downcast_ref::<NotSupported>().copied());
    assert_eq!(phase, Some(NotSupported("P4")));
}

#[cfg(shuttle)]
const SHUTTLE_SEED: Seed = Seed(0x0073_6875_7474_6c65);
/// The schedules of one exploration: a planted early-done bug was found after 29 random schedules, COMPILER_SPEC,
/// Deterministic simulation with seeds and faults.
#[cfg(shuttle)]
const SHUTTLE_SCHEDULES: u32 = 300;
#[cfg(shuttle)]
const SHUTTLE_THREADS: usize = 2;
#[cfg(shuttle)]
const SHUTTLE_JOB_COUNT: usize = 8;
#[cfg(shuttle)]
const ORDER_MESSAGE: &str = "the jobs finished in spawn order";

/// Spawns `SHUTTLE_JOB_COUNT` jobs adding their index and checks that `run` returned only after every one.
#[cfg(shuttle)]
fn shuttle_sum(executor: &dyn Executor) {
    let total = Arc::new(AtomicUsize::new(0));
    let root_total = total.clone();
    executor.run(Box::new(move |spawner: &Spawner| {
        for index in 0..SHUTTLE_JOB_COUNT {
            let total = root_total.clone();
            spawner.spawn(Box::new(move |_: &Spawner| {
                total.fetch_add(index, Ordering::SeqCst);
            }));
        }
    }));
    let expected = SHUTTLE_JOB_COUNT * (SHUTTLE_JOB_COUNT - 1) / 2;
    assert_eq!(total.load(Ordering::SeqCst), expected, "run returned after every job");
}

/// Two jobs recording themselves, wrongly expecting the order they were spawned in: a bug only some interleavings of
/// two workers show.
#[cfg(shuttle)]
fn shuttle_order(executor: &dyn Executor) {
    let order = Arc::new(Mutex::new(Vec::new()));
    let root_order = order.clone();
    executor.run(Box::new(move |spawner: &Spawner| {
        for index in 0..2 {
            let order = root_order.clone();
            spawner.spawn(Box::new(move |_: &Spawner| {
                order.lock().expect("no job panics holding the order").push(index);
            }));
        }
    }));
    let order = order.lock().expect("no job panics holding the order").clone();
    assert_eq!(order, [0, 1], "{ORDER_MESSAGE}");
}

/// Exists only under `--cfg shuttle`, which `./ci full`'s shuttle step builds with, as the facade it explores does.
#[cfg(shuttle)]
#[test]
fn r015_shuttle_explores_the_pool_and_replays_a_failing_schedule_from_its_seed() {
    let sum: ShuttleScenario = Arc::new(shuttle_sum);
    assert_eq!(
        shuttle_explore(SHUTTLE_SEED, SHUTTLE_SCHEDULES, SHUTTLE_THREADS, sum),
        Ok(SHUTTLE_SCHEDULES),
        "every schedule of the pool's protocol runs every job before run returns"
    );
    let order: ShuttleScenario = Arc::new(shuttle_order);
    let failure: ShuttleFailure = shuttle_explore(SHUTTLE_SEED, SHUTTLE_SCHEDULES, SHUTTLE_THREADS, order.clone())
        .expect_err("some interleaving of two workers finishes the second job first");
    assert!(failure.message.contains(ORDER_MESSAGE), "the scenario's own assertion failed: {failure:?}");
    let replay = shuttle_explore(Seed(failure.seed), 1, SHUTTLE_THREADS, order)
        .expect_err("the failure's seed replays its schedule");
    assert_eq!(replay, ShuttleFailure { seed: failure.seed, schedule: 0, message: failure.message.clone() });
}

/// A process's main work has a worker's stack, gives its answer and passes its panic on.
#[test]
fn deep_stack_run_holds_what_a_first_thread_does_not() {
    /// Nests `depth` calls of at least 4 KiB each.
    fn nested(depth: usize) -> usize {
        let block = black_box([depth; 512]);
        if depth == 0 { 0 } else { nested(depth - 1) + block[0] / depth }
    }
    const CALLS: usize = 4 * 1024;
    assert_eq!(deep_stack_run(|| nested(CALLS)), CALLS);
    let panicked = catch_unwind(AssertUnwindSafe(|| deep_stack_run(|| panic!("the work ends"))));
    let payload = panicked.expect_err("the panic goes on in the caller");
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"the work ends"));
}
