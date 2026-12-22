//! Every thread the compiler runs, COMPILER_SPEC, Parallelism: one `Executor` trait, `ThreadExecutor` on a persistent
//! work-stealing pool over `crossbeam-deque`, and `SimulatedExecutor`, one OS thread with a seeded ready queue; and
//! `watched_run`, a watchdog over a run of calls on a thread of its own, which the fuzz mutator's hang check needs.
//!
//! A job carries the context of the thread that spawned it: its `JobContext`, the trace session, entered on the
//! thread that runs the job, and every context of a hook `context_hook_set` registers, a `capture` called on the
//! spawning thread at each spawn and an `install` called on the running thread just before the job runs, whose
//! returned guard is dropped once the job has finished. Hooks run in registration order after the `JobContext` is
//! entered, and their guards drop in reverse, before it is left.

#![allow(clippy::disallowed_methods, clippy::disallowed_types, clippy::disallowed_macros)]

use std::any::Any;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_deque::{Injector, Steal, Stealer, Worker};

use crate::crash::NotSupported;
use crate::sim::{Clock, Random, Seed, panic_message};

/// A job; it may spawn more through the `Spawner` it is given, and its run waits for all of them.
pub type Job = Box<dyn FnOnce(&Spawner) + Send>;

/// Worker threads' stacks: a 10 000-deep query chain overflows 8 MB.
pub const WORKER_STACK_BYTES: usize = 64 << 20;

pub(crate) fn lock<Value>(mutex: &Mutex<Value>) -> MutexGuard<'_, Value> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------------------------------------------- context hook

/// The spawning thread's context, captured at a spawn.
pub type ContextCapture = fn() -> Box<dyn Any + Send>;
/// Installs a captured context on the running thread; the guard it returns restores the thread when dropped.
pub type ContextInstall = fn(Box<dyn Any + Send>) -> Box<dyn Any>;

static CONTEXT_HOOKS: RwLock<Vec<(ContextCapture, ContextInstall)>> = RwLock::new(Vec::new());

/// Adds a job context hook for the rest of the process; each kind of context registers once, at its setup.
pub fn context_hook_set(capture: ContextCapture, install: ContextInstall) {
    CONTEXT_HOOKS.write().unwrap_or_else(PoisonError::into_inner).push((capture, install));
}

fn context_capture() -> Vec<Box<dyn Any + Send>> {
    CONTEXT_HOOKS.read().unwrap_or_else(PoisonError::into_inner).iter().map(|(capture, _)| capture()).collect()
}

/// Installs each captured context through its hook; the guards come back in reverse, so dropping them restores the
/// thread in the reverse order of installing.
fn context_install(contexts: Vec<Box<dyn Any + Send>>) -> Vec<Box<dyn Any>> {
    if contexts.is_empty() {
        return Vec::new();
    }
    let hooks = CONTEXT_HOOKS.read().unwrap_or_else(PoisonError::into_inner);
    let mut guards: Vec<Box<dyn Any>> =
        hooks.iter().zip(contexts).map(|((_, install), context)| install(context)).collect();
    drop(hooks);
    guards.reverse();
    guards
}

// ------------------------------------------------------------------------------------------------------------ runs

/// One `Executor::run`: its jobs still pending and the first panic among them.
struct Run {
    pending: AtomicUsize,
    finished: Mutex<bool>,
    finished_signal: Condvar,
    panic_first: Mutex<Option<Box<dyn Any + Send>>>,
}

impl Run {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            pending: AtomicUsize::new(1),
            finished: Mutex::new(false),
            finished_signal: Condvar::new(),
            panic_first: Mutex::new(None),
        })
    }

    fn panic_record(&self, payload: Box<dyn Any + Send>) {
        lock(&self.panic_first).get_or_insert(payload);
    }

    /// Counts one job done; true when it was the run's last.
    fn job_finish(&self) -> bool {
        if self.pending.fetch_sub(1, Ordering::AcqRel) != 1 {
            return false;
        }
        *lock(&self.finished) = true;
        self.finished_signal.notify_all();
        true
    }

    fn is_finished(&self) -> bool {
        self.pending.load(Ordering::Acquire) == 0
    }

    fn wait(&self) {
        let mut finished = lock(&self.finished);
        while !*finished {
            finished = self.finished_signal.wait(finished).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Re-raises the first job panic on the caller of `run`, once every other job has finished.
    fn panic_resume(&self) {
        if let Some(payload) = lock(&self.panic_first).take() {
            resume_unwind(payload);
        }
    }
}

/// A job with the context of its spawn and the run it belongs to.
struct Task {
    job: Job,
    job_context: JobContext,
    context: Vec<Box<dyn Any + Send>>,
    run: Arc<Run>,
}

impl Task {
    fn new(job: Job, run: Arc<Run>) -> Self {
        Self { job, job_context: JobContext::capture(), context: context_capture(), run }
    }

    /// Runs the job under its context, catching its panic into the run; true when it finished the run.
    fn execute(self, target: SpawnTarget) -> bool {
        let Task { job, job_context, context, run } = self;
        let job_context_guard = job_context.enter();
        let guard = context_install(context);
        let spawner = Spawner { target, run: run.clone() };
        let result = catch_unwind(AssertUnwindSafe(|| job(&spawner)));
        drop(spawner);
        drop(guard);
        drop(job_context_guard);
        if let Err(payload) = result {
            run.panic_record(payload);
        }
        run.job_finish()
    }
}

#[derive(Clone)]
enum SpawnTarget {
    Pool(Arc<Pool>),
    Local(Arc<Mutex<VecDeque<Task>>>),
}

/// The handle a running job spawns further jobs through.
pub struct Spawner {
    target: SpawnTarget,
    run: Arc<Run>,
}

impl Spawner {
    pub fn spawn(&self, job: Job) {
        self.run.pending.fetch_add(1, Ordering::AcqRel);
        let task = Task::new(job, self.run.clone());
        match &self.target {
            SpawnTarget::Pool(pool) => pool.push(task),
            SpawnTarget::Local(queue) => lock(queue).push_back(task),
        }
    }
}

pub trait Executor: Send + Sync {
    /// Runs `root` and every job spawned from it, transitively, and returns once all have finished. A job's panic is
    /// caught at the job and goes through the crash funnel; the other jobs run on.
    fn run(&self, root: Job);
    fn thread_count(&self) -> usize;
}

/// What a job carries from the thread that spawned it: the executor captures it at `spawn` and enters it on the
/// thread running the job, so the job records into the spawner's trace session.
#[derive(Clone)]
pub struct JobContext {
    trace: crate::trace::Inherited,
}

impl JobContext {
    /// The calling thread's context: the trace session it records into.
    pub fn capture() -> Self {
        Self { trace: crate::trace::inherited_capture() }
    }

    /// Makes the calling thread run under this context until the guard drops.
    pub fn enter(&self) -> JobContextGuard {
        JobContextGuard { _trace: crate::trace::inherited_enter(&self.trace) }
    }
}

/// Restores, when dropped, the context the thread ran under before `enter`.
pub struct JobContextGuard {
    _trace: crate::trace::InheritedGuard,
}

/// A job that panicked: the panic's message.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct JobCrash {
    pub message: String,
}

/// Runs `root` and its jobs on the calling thread, `pick` choosing the next among the ready ones.
fn run_local(root: Job, mut pick: impl FnMut(usize) -> usize) {
    let run = Run::new();
    let queue = Arc::new(Mutex::new(VecDeque::new()));
    lock(&queue).push_back(Task::new(root, run.clone()));
    loop {
        let task = {
            let mut ready = lock(&queue);
            let count = ready.len();
            if count == 0 {
                break;
            }
            ready.remove(pick(count))
        };
        if let Some(task) = task {
            task.execute(SpawnTarget::Local(queue.clone()));
        }
    }
    run.panic_resume();
}

// ------------------------------------------------------------------------------------------------------------ pool

/// The pool's shared half: the injector, every worker's stealer and the sleep signal.
struct Pool {
    injector: Injector<Task>,
    stealers: Vec<Stealer<Task>>,
    /// Bumped at each push and each run's end, so a worker that found nothing sleeps only while nothing changed.
    epoch: Mutex<u64>,
    wake: Condvar,
    shutdown: AtomicBool,
}

struct WorkerLocal {
    pool: Arc<Pool>,
    deque: Worker<Task>,
}

thread_local! {
    static WORKER: RefCell<Option<WorkerLocal>> = const { RefCell::new(None) };
}

impl Pool {
    /// Pushes onto the calling worker's own deque when it is one of this pool's, else onto the injector.
    fn push(self: &Arc<Self>, task: Task) {
        let task = WORKER.with_borrow(|local| match local {
            Some(local) if Arc::ptr_eq(&local.pool, self) => {
                local.deque.push(task);
                None
            }
            _ => Some(task),
        });
        if let Some(task) = task {
            self.injector.push(task);
        }
        self.wake_one();
    }

    fn wake_one(&self) {
        *lock(&self.epoch) += 1;
        self.wake.notify_one();
    }

    fn wake_all(&self) {
        *lock(&self.epoch) += 1;
        self.wake.notify_all();
    }

    fn epoch(&self) -> u64 {
        *lock(&self.epoch)
    }

    /// Sleeps until the epoch moves past `seen` or the pool shuts down.
    fn sleep(&self, seen: u64) {
        let mut epoch = lock(&self.epoch);
        while *epoch == seen && !self.shutdown.load(Ordering::Acquire) {
            epoch = self.wake.wait(epoch).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// The next task for the worker owning `deque`: its own first, then the injector's, then another worker's.
    fn task_find(&self, deque: &Worker<Task>) -> Option<Task> {
        if let Some(task) = deque.pop() {
            return Some(task);
        }
        loop {
            let mut retry = false;
            match self.injector.steal_batch_and_pop(deque) {
                Steal::Success(task) => return Some(task),
                Steal::Retry => retry = true,
                Steal::Empty => {}
            }
            for stealer in &self.stealers {
                match stealer.steal() {
                    Steal::Success(task) => return Some(task),
                    Steal::Retry => retry = true,
                    Steal::Empty => {}
                }
            }
            if !retry {
                return None;
            }
        }
    }

    /// Runs tasks on the calling worker until `done` holds; the worker loop and a run nested inside a job. The epoch is
    /// read before `done`, so a run that finishes between the two moves the epoch and the sleep returns at once.
    fn work_until(self: &Arc<Self>, done: impl Fn() -> bool) {
        loop {
            let seen = self.epoch();
            if done() {
                break;
            }
            let task = WORKER.with_borrow(|local| local.as_ref().and_then(|local| self.task_find(&local.deque)));
            match task {
                Some(task) => {
                    if task.execute(SpawnTarget::Pool(self.clone())) {
                        self.wake_all();
                    }
                }
                None => self.sleep(seen),
            }
        }
    }

    fn is_own_worker(self: &Arc<Self>) -> bool {
        WORKER.with_borrow(|local| local.as_ref().is_some_and(|local| Arc::ptr_eq(&local.pool, self)))
    }
}

/// A persistent work-stealing pool; with one thread it runs every job on the calling thread.
pub struct ThreadExecutor {
    thread_count: usize,
    pool: Option<Arc<Pool>>,
    workers: Vec<JoinHandle<()>>,
}

impl ThreadExecutor {
    /// A pool of `thread_count` workers with 64 MB stacks; 1 runs every job on the calling thread, and 0 counts as 1.
    /// Panics when the OS refuses a worker thread, which `try_new` returns instead.
    pub fn new(thread_count: usize) -> Self {
        match Self::try_new(thread_count) {
            Ok(executor) => executor,
            Err(error) => panic!("the executor's worker threads cannot start: {error}"),
        }
    }

    /// `new`, with the OS's refusal of a worker thread as its error.
    pub fn try_new(thread_count: usize) -> io::Result<Self> {
        let thread_count = thread_count.max(1);
        if thread_count == 1 {
            return Ok(Self { thread_count, pool: None, workers: Vec::new() });
        }
        let deques: Vec<Worker<Task>> = (0..thread_count).map(|_| Worker::new_lifo()).collect();
        let pool = Arc::new(Pool {
            injector: Injector::new(),
            stealers: deques.iter().map(Worker::stealer).collect(),
            epoch: Mutex::new(0),
            wake: Condvar::new(),
            shutdown: AtomicBool::new(false),
        });
        let mut executor = Self { thread_count, pool: Some(pool.clone()), workers: Vec::new() };
        for (index, deque) in deques.into_iter().enumerate() {
            let pool = pool.clone();
            let worker = std::thread::Builder::new()
                .name(format!("nya-worker-{index}"))
                .stack_size(WORKER_STACK_BYTES)
                .spawn(move || worker_main(pool, deque))?;
            executor.workers.push(worker);
        }
        Ok(executor)
    }
}

fn worker_main(pool: Arc<Pool>, deque: Worker<Task>) {
    WORKER.set(Some(WorkerLocal { pool: pool.clone(), deque }));
    pool.work_until(|| pool.shutdown.load(Ordering::Acquire));
    WORKER.set(None);
}

impl Executor for ThreadExecutor {
    fn run(&self, root: Job) {
        let Some(pool) = &self.pool else {
            run_local(root, |_| 0);
            return;
        };
        let run = Run::new();
        pool.push(Task::new(root, run.clone()));
        if pool.is_own_worker() {
            pool.work_until(|| run.is_finished());
        } else {
            run.wait();
        }
        run.panic_resume();
    }

    fn thread_count(&self) -> usize {
        self.thread_count
    }
}

impl Drop for ThreadExecutor {
    fn drop(&mut self) {
        if let Some(pool) = &self.pool {
            pool.shutdown.store(true, Ordering::Release);
            pool.wake_all();
        }
        for worker in self.workers.drain(..) {
            let _ended = worker.join();
        }
    }
}

// ------------------------------------------------------------------------------------------------------- simulated

pub struct SimulatedExecutor {
    random: Mutex<Random>,
}

impl SimulatedExecutor {
    /// Runs every job on the calling thread, the next job drawn from the ready queue by `seed`.
    pub fn new(seed: Seed) -> Self {
        Self { random: Mutex::new(Random::from_seed(seed)) }
    }
}

impl Executor for SimulatedExecutor {
    fn run(&self, root: Job) {
        run_local(root, |count| lock(&self.random).below(count as u64) as usize);
    }

    fn thread_count(&self) -> usize {
        1
    }
}

// -------------------------------------------------------------------------------------------------------- watchdog

/// The watchdog's longest wait between two looks, and the share of the limit it waits at most: it looks 16 times per
/// limit, so a hang is reported within a 16th of the limit past it, and a fast run wakes it once a millisecond at most.
const WATCH_WAIT_MAX: Duration = Duration::from_millis(1);
const WATCH_LOOKS_PER_LIMIT: u64 = 16;

/// The value of `WatchedShared::finished` once the watchdog has claimed the running call as hung.
const WATCHED_ABANDONED: usize = usize::MAX;

/// A call of `watched_run` that panicked: its index and the panic's message.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WatchedPanic {
    pub index: usize,
    pub message: String,
}

/// The call that ran past the limit and ended a `watched_run`: its index and how long it had run by the clock.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WatchedHang {
    pub index: usize,
    pub ns: u64,
}

pub struct Watched {
    pub panics: Vec<WatchedPanic>,
    pub hang: Option<WatchedHang>,
    /// The longest one call took by the clock, an upper bound: calls finishing between two looks count as one.
    pub slowest_ns: u64,
}

/// What the runner thread of one `watched_run` shares with its watchdog.
struct WatchedShared {
    /// The index after the last call that returned, or `WATCHED_ABANDONED`. Runner and watchdog each move it by one
    /// compare-exchange from the index of the running call, so a call either returned or was claimed as hung, never
    /// both: a claimed call's result is dropped and its runner stops.
    finished: AtomicUsize,
    done: AtomicBool,
    panics: Mutex<Vec<WatchedPanic>>,
    not_supported: Mutex<Option<Box<dyn Any + Send>>>,
}

/// Runs `work(index)` for each index of `first..end` in order on a thread of its own, while the calling thread watches
/// each call by `clock`. A panic is caught at its call and the run goes on; a call running past `limit_ns` ends the run
/// as its hang, its thread abandoned, and the caller goes on from the next index with another `watched_run`. A call
/// reaching `harness::not_supported` ends the run with that panic on the caller. The error is the OS refusing the
/// thread.
pub fn watched_run<Work>(
    work: Arc<Work>,
    first: usize,
    end: usize,
    clock: &dyn Clock,
    limit_ns: u64,
) -> io::Result<Watched>
where
    Work: Fn(usize) + Send + Sync + 'static,
{
    let shared = Arc::new(WatchedShared {
        finished: AtomicUsize::new(first),
        done: AtomicBool::new(false),
        panics: Mutex::new(Vec::new()),
        not_supported: Mutex::new(None),
    });
    let runner_shared = shared.clone();
    let watchdog = std::thread::current();
    let runner =
        std::thread::Builder::new().name("nya-watched".to_owned()).stack_size(WORKER_STACK_BYTES).spawn(move || {
            watched_runner(work.as_ref(), &runner_shared, first, end);
            watchdog.unpark();
        })?;
    let wait = WATCH_WAIT_MAX.min(Duration::from_nanos(limit_ns / WATCH_LOOKS_PER_LIMIT));
    let mut watched = Watched { panics: Vec::new(), hang: None, slowest_ns: 0 };
    let mut seen = first;
    // A look reads the clock before `finished`, so every call past the one a look saw running started after that
    // look's clock reading: the previous look's reading bounds the running call's start from below.
    let mut since_ns = clock.now_ns();
    let mut previous_look_ns = since_ns;
    loop {
        let now_ns = clock.now_ns();
        let done = shared.done.load(Ordering::Acquire);
        let finished = shared.finished.load(Ordering::Acquire);
        let elapsed_ns = now_ns.saturating_sub(since_ns);
        if finished != seen {
            watched.slowest_ns = watched.slowest_ns.max(elapsed_ns);
            seen = finished;
            since_ns = previous_look_ns;
        } else if !done
            && elapsed_ns > limit_ns
            && shared.finished.compare_exchange(seen, WATCHED_ABANDONED, Ordering::AcqRel, Ordering::Acquire).is_ok()
        {
            watched.hang = Some(WatchedHang { index: seen, ns: elapsed_ns });
            watched.panics = std::mem::take(&mut *lock(&shared.panics));
            return Ok(watched);
        }
        if done {
            break;
        }
        previous_look_ns = now_ns;
        std::thread::park_timeout(wait);
    }
    let _ended = runner.join();
    if let Some(payload) = lock(&shared.not_supported).take() {
        resume_unwind(payload);
    }
    watched.panics = std::mem::take(&mut *lock(&shared.panics));
    Ok(watched)
}

fn watched_runner<Work: Fn(usize)>(work: &Work, shared: &WatchedShared, first: usize, end: usize) {
    for index in first..end {
        let result = catch_unwind(AssertUnwindSafe(|| work(index)));
        // Held across the exchange, so a watchdog claiming the next call takes this call's panic with the others.
        let mut panics = lock(&shared.panics);
        if shared.finished.compare_exchange(index, index + 1, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return;
        }
        match result {
            Ok(()) => {}
            Err(payload) if payload.is::<NotSupported>() => {
                *lock(&shared.not_supported) = Some(payload);
                break;
            }
            Err(payload) => {
                let message = panic_message(payload.as_ref()).unwrap_or("a panic without a message").to_owned();
                panics.push(WatchedPanic { index, message });
            }
        }
    }
    shared.done.store(true, Ordering::Release);
}

// --------------------------------------------------------------------------------------------------------- shuttle

/// A scenario `shuttle_explore` runs once per schedule against the executor it builds.
#[cfg(shuttle)]
pub type ShuttleScenario = Arc<dyn Fn(&dyn Executor) + Send + Sync>;

/// The first schedule of a `shuttle_explore` whose scenario panicked: shuttle's `check_random_with_seed` seed, which
/// replays it, the schedule's index and the panic's message.
#[cfg(shuttle)]
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ShuttleFailure {
    pub seed: u64,
    pub schedule: u32,
    pub message: String,
}

/// Runs `scenario` against a `ThreadExecutor` of `threads` workers built on the `sync` facade's `shuttle` mapping,
/// its deques a `Mutex<VecDeque>`, under shuttle's random scheduler for `schedules` schedules, so the worker loop and
/// the pending counter run under real interleavings, COMPILER_SPEC, Deterministic simulation with seeds and faults.
/// Schedule 0 runs from `seed` itself and schedule `n` from the `n`-th seed drawn from it, so a failure's seed passed
/// back with one schedule replays that failure as schedule 0. Returns the schedules run, or the first that failed.
/// The facade maps to shuttle only under `--cfg shuttle`, so this exists only there.
#[cfg(shuttle)]
pub fn shuttle_explore(
    _seed: Seed,
    _schedules: u32,
    _threads: usize,
    _scenario: ShuttleScenario,
) -> Result<u32, ShuttleFailure> {
    crate::not_supported("P4")
}

// ------------------------------------------------------------------------------------------------------------- map

/// One item's result, written by its job.
type MapSlot<Output> = Mutex<Option<Result<Output, JobCrash>>>;

/// One job per item on `executor`, results in item order, never completion order, so a phase's output is the same at
/// any thread count. A panicking job gives its `JobCrash` and every other result is unchanged; a job reaching
/// `harness::not_supported` ends the whole map with that panic, once the other jobs have finished.
pub fn map<Item, Output, Work>(
    executor: &dyn Executor,
    items: Vec<Item>,
    work: Arc<Work>,
) -> Vec<Result<Output, JobCrash>>
where
    Item: Send + 'static,
    Output: Send + 'static,
    Work: Fn(Item) -> Output + Send + Sync + 'static,
{
    let results: Arc<Vec<MapSlot<Output>>> = Arc::new((0..items.len()).map(|_| Mutex::new(None)).collect());
    let root_results = results.clone();
    executor.run(Box::new(move |spawner: &Spawner| {
        for (index, item) in items.into_iter().enumerate() {
            let work = work.clone();
            let results = root_results.clone();
            spawner.spawn(Box::new(move |_: &Spawner| {
                let result = match catch_unwind(AssertUnwindSafe(|| work(item))) {
                    Ok(output) => Ok(output),
                    Err(payload) if payload.is::<NotSupported>() => resume_unwind(payload),
                    Err(payload) => Err(JobCrash {
                        message: panic_message(payload.as_ref()).unwrap_or("a panic without a message").to_owned(),
                    }),
                };
                *lock(&results[index]) = Some(result);
            }));
        }
    }));
    results
        .iter()
        .enumerate()
        .map(|(index, slot)| match lock(slot).take() {
            Some(result) => result,
            None => panic!("the executor returned before the job of item {index} ran, breaking `Executor::run`"),
        })
        .collect()
}
