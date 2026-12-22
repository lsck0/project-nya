//! The executors and `jobs::map` of `crates/harness/src/jobs.rs`.

use std::any::Any;
use std::cell::RefCell;
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once};

use harness::jobs::{Executor, JobCrash, SimulatedExecutor, Spawner, ThreadExecutor, context_hook_set, map};
use harness::sim::Seed;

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
    let expected: Vec<Result<u64, JobCrash>> = (0..MAP_ITEM_COUNT).map(|item| Ok(square(item))).collect();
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
                assert_eq!(result, &Err(JobCrash { message: format!("job {item} panics") }), "{name}");
            } else {
                assert_eq!(result, &Ok(square(item)), "{name}");
            }
        }
    }
}

#[test]
fn map_of_no_items_is_empty() {
    for (name, executor) in executors() {
        assert!(map(executor.as_ref(), Vec::<u64>::new(), Arc::new(square)).is_empty(), "{name}");
    }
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
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| context_hook_set(probe_capture, probe_install));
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
