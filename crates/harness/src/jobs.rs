//! Every thread the compiler runs, COMPILER_SPEC, Parallelism.
//!
//! A run of jobs goes through these steps:
//!
//! 1. `Executor::run` starts a `Run` with its root job, and `map` does so with one job per item.
//! 2. `Spawner::spawn` makes each further job a `Task`, which holds the context of the thread that spawned it.
//! 3. A worker finds its next task, `Pool::task_find`, or `run_local` picks one when all jobs share one thread.
//! 4. `Task::execute` runs the job under that context and catches its panic.
//! 5. `Run::job_finish` counts the job as done, and the last one ends the run.
//! 6. `Run::panic_resume` raises the first panic on the caller.
//!
//! `ThreadExecutor` runs on a persistent work-stealing pool, `SimulatedExecutor` on one thread with a seeded order.
//!
//! Two threads run no jobs: `watched_run` makes a run of calls on a thread of its own and ends it when one hangs, for
//! the fuzz mutator, and `detached_thread_start` starts the thread that waits for a crash signal.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros,
    reason = "the one place that starts threads and waits on them"
)]

use std::any::Any;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_deque::{Injector, Steal, Stealer, Worker};

use crate::crash::{Caught, NotSupported, PanicRecord, context_panic_catch, panic_catch, panic_message_or_phase};
use crate::memory::{self, Memory};
use crate::meter::{Owned, Owner, OwnerGuard, owned_capture, owned_install, owner_enter};
use crate::sim::{Clock, Random, Seed, SimulatedClock};
use crate::trace::SESSION_THREAD_LIMIT;

/// A job; it may spawn more through the `Spawner` it is given, and its run waits for all of them.
pub type Job = Box<dyn FnOnce(&Spawner) + Send>;

/// Worker threads' stacks: a 10 000-deep query chain overflows 8 MB.
pub const WORKER_STACK_BYTES: usize = 64 << 20;

/// The most threads a `ThreadExecutor` takes: with the calling thread, as many as one trace session records.
pub const THREAD_COUNT_MAX: usize = SESSION_THREAD_LIMIT - 1;

/// The virtual time the `SimulatedExecutor` moves its clock on by at each job, 1 us, so that the spans and log events
/// of a simulated run are ordered in time and a hundred thousand jobs still take less than the longest slow read.
pub const SIMULATED_JOB_NS: u64 = 1000;

/// Locks `mutex`, whatever a thread that panicked under the lock left in it.
pub fn lock<Value>(mutex: &Mutex<Value>) -> MutexGuard<'_, Value> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A value on cache lines of its own, a pair of them, since the processor fetches lines by twos: threads that write it
/// take no line from threads that read what stands beside it.
#[repr(align(128))]
pub(crate) struct CacheAligned<Value> {
    value: Value,
}

const _: () = assert!(align_of::<CacheAligned<u8>>() == 128);
const _: () = assert!(size_of::<CacheAligned<u8>>() == 128);

impl<Value> CacheAligned<Value> {
    pub(crate) const fn new(value: Value) -> Self {
        Self { value }
    }
}

impl<Value> std::ops::Deref for CacheAligned<Value> {
    type Target = Value;

    fn deref(&self) -> &Value {
        &self.value
    }
}

// ---------------------------------------------------------------------------------------------------- context hook

/// The spawning thread's context, captured at a spawn.
pub type ContextCapture = fn() -> Box<dyn Any + Send>;
/// Installs a captured context on the running thread; the guard it returns restores the thread when dropped.
pub type ContextInstall = fn(Box<dyn Any + Send>) -> Box<dyn Any>;

struct ContextHook {
    capture: ContextCapture,
    install: ContextInstall,
}

static CONTEXT_HOOKS: RwLock<Vec<ContextHook>> = RwLock::new(Vec::new());

/// Adds a job context hook for the rest of the process; each kind of context registers once, at its setup. `capture` is
/// called on the spawning thread at each spawn and `install` on the running thread just before the job runs; the guard
/// it returns drops once the job has finished. Hooks run in the order they were added, after the `JobContext` is
/// installed, and their guards drop in reverse, before it is removed.
pub fn context_hook_set(capture: ContextCapture, install: ContextInstall) {
    CONTEXT_HOOKS.write().unwrap_or_else(PoisonError::into_inner).push(ContextHook { capture, install });
}

fn hook_contexts_capture() -> Vec<Box<dyn Any + Send>> {
    let hooks = CONTEXT_HOOKS.read().unwrap_or_else(PoisonError::into_inner);
    hooks.iter().map(|hook| (hook.capture)()).collect()
}

/// Installs each captured context through its hook; the guards come back in reverse, so dropping them restores the
/// thread in the reverse order of installing.
fn hook_contexts_install(contexts: Vec<Box<dyn Any + Send>>) -> Vec<Box<dyn Any>> {
    if contexts.is_empty() {
        return Vec::new();
    }
    let hooks = CONTEXT_HOOKS.read().unwrap_or_else(PoisonError::into_inner);
    let mut guards: Vec<Box<dyn Any>> =
        hooks.iter().zip(contexts).map(|(hook, context)| (hook.install)(context)).collect();
    drop(hooks);
    guards.reverse();
    guards
}

// ------------------------------------------------------------------------------------------------------------ runs

/// One `Executor::run`: its jobs still pending and the panic caught first among them.
struct Run {
    pending: AtomicUsize,
    finished: Mutex<bool>,
    finished_signal: Condvar,
    panic_first: Mutex<Option<Caught>>,
    /// Whether a job of the same pool waits for it.
    nested: bool,
}

impl Run {
    fn new(nested: bool) -> Arc<Self> {
        Arc::new(Self {
            pending: AtomicUsize::new(1),
            finished: Mutex::new(false),
            finished_signal: Condvar::new(),
            panic_first: Mutex::new(None),
            nested,
        })
    }

    fn panic_keep_first(&self, caught: Caught) {
        lock(&self.panic_first).get_or_insert(caught);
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
        let caught = lock(&self.panic_first).take();
        if let Some(caught) = caught {
            caught.resume();
        }
    }
}

/// A job with the context of its spawn and the run it belongs to.
struct Task {
    job: Job,
    job_context: JobContext,
    hook_contexts: Vec<Box<dyn Any + Send>>,
    run: Arc<Run>,
}

impl Task {
    fn new(job: Job, job_context: JobContext, run: Arc<Run>) -> Self {
        Self { job, job_context, hook_contexts: hook_contexts_capture(), run }
    }

    /// Runs the job under its context, catching into the run its panic and one of its guards, whose drops may refuse
    /// what the job left behind. `JobEnd` counts it done whatever panics.
    fn execute(self, target: SpawnTarget) {
        let Task { job, job_context, hook_contexts, run } = self;
        let spawner = Spawner { target, run };
        let _end = JobEnd { spawner: &spawner };
        let mut job_ended = Ok(());
        let context_ended = context_panic_catch(|| {
            let _context_guard = job_context.install();
            let _hook_guards = hook_contexts_install(hook_contexts);
            job_ended = panic_catch(|| job(&spawner));
        });
        if let Err(caught) = job_ended.and(context_ended) {
            spawner.run.panic_keep_first(caught);
        }
    }
}

/// Counts a job done as it drops, by return or by unwinding, since `Run::wait` and a job that waits sleep until the
/// run's last one is.
struct JobEnd<'job> {
    spawner: &'job Spawner,
}

impl Drop for JobEnd<'_> {
    fn drop(&mut self) {
        let Spawner { target, run } = self.spawner;
        let is_last = run.job_finish();
        if let SpawnTarget::Pool(pool) = target
            && is_last
        {
            pool.wake_all();
        }
    }
}

#[derive(Clone)]
enum SpawnTarget {
    Pool(Arc<Pool>),
    Local(Arc<Mutex<Ready>>),
}

/// A local run's tasks by priority, `Spawner::spawn_background`'s last.
#[derive(Default)]
struct Ready {
    tasks: VecDeque<Task>,
    background: VecDeque<Task>,
}

/// The handle a running job spawns further jobs through.
pub struct Spawner {
    target: SpawnTarget,
    run: Arc<Run>,
}

impl Spawner {
    pub fn spawn(&self, job: Job) {
        let job_context = JobContext::capture();
        let _owner = owner_enter(Owner::Harness);
        let task = Task::new(job, job_context, self.run.clone());
        // Counted once no hook can panic any more, since nobody would count it done.
        self.run.pending.fetch_add(1, Ordering::AcqRel);
        match &self.target {
            SpawnTarget::Pool(pool) => pool.push(task),
            SpawnTarget::Local(ready) => lock(ready).tasks.push_back(task),
        }
    }

    /// Spawns at priority one, COMPILER_SPEC, Parallelism: a worker takes the job only when it finds none of `spawn`'s.
    /// In a run a job waits for, it is `spawn`, since a job that waits helps with `spawn`'s jobs alone: a long one of
    /// the background would hold it up.
    pub fn spawn_background(&self, job: Job) {
        if self.run.nested {
            return self.spawn(job);
        }
        let job_context = JobContext::capture();
        let _owner = owner_enter(Owner::Harness);
        let task = Task::new(job, job_context, self.run.clone());
        self.run.pending.fetch_add(1, Ordering::AcqRel);
        match &self.target {
            SpawnTarget::Pool(pool) => {
                pool.background.push(task);
                // Not `wake_one`, which could wake a job that waits and takes none of the background.
                pool.wake_all();
            }
            SpawnTarget::Local(ready) => lock(ready).background.push_back(task),
        }
    }
}

pub trait Executor: Send + Sync {
    /// Runs `root` and every job spawned from it, transitively, and returns once all have finished. A job's panic is
    /// caught at the job, with its record for the crash funnel, and raised again on the caller once the other jobs have
    /// run on to their end. Of several the one caught first in time is raised, which depends on the schedule; `map`
    /// gives each item its own.
    fn run(&self, root: Job);
    fn thread_count(&self) -> usize;
}

/// What a job carries from the thread that spawned it: the executor captures it at `spawn` and installs it on the
/// thread running the job, so the job works in the spawner's memory and records into its trace session, or into none, a
/// panic the spawner's `crash::catch` will report prints nothing on the worker, and the job's allocator calls count for
/// the spawner's owner.
#[derive(Clone)]
pub struct JobContext {
    trace: crate::trace::SpawnerSession,
    memory: Option<Memory>,
    panic_reported: bool,
    owned: Owned,
}

impl JobContext {
    /// The calling thread's context: the trace session it records into, the memory it works in, whether its panics are
    /// reported and whom its allocator calls count for.
    pub fn capture() -> Self {
        Self {
            trace: crate::trace::spawner_session_capture(),
            memory: memory::current_if_entered(),
            panic_reported: crate::crash::reported_capture(),
            owned: owned_capture(),
        }
    }

    /// Makes the calling thread run under this context until the guard drops.
    pub fn install(&self) -> JobContextGuard {
        JobContextGuard {
            _trace: crate::trace::spawner_session_install(&self.trace),
            _memory: memory::current_replace(self.memory.as_ref()),
            _reported: crate::crash::reported_enter(self.panic_reported),
            _owner: owned_install(self.owned),
        }
    }
}

/// Restores, when dropped, the context the thread ran under before `install`.
pub struct JobContextGuard {
    _trace: Option<crate::trace::PreviousSession>,
    _memory: Option<memory::CurrentGuard>,
    _reported: crate::crash::ReportedGuard,
    _owner: OwnerGuard,
}

/// Runs `root` and its jobs on the calling thread, `pick` choosing the next among the ready ones, of the background
/// only when no other is ready.
fn run_local(root: Job, mut pick: impl FnMut(usize) -> usize) {
    let job_context = JobContext::capture();
    let _owner = owner_enter(Owner::Harness);
    let run = Run::new(false);
    let ready = Arc::new(Mutex::new(Ready::default()));
    lock(&ready).tasks.push_back(Task::new(root, job_context, run.clone()));
    loop {
        let task = {
            let mut ready = lock(&ready);
            let Ready { tasks, background } = &mut *ready;
            let queue = if tasks.is_empty() { background } else { tasks };
            let count = queue.len();
            if count == 0 {
                break;
            }
            queue.remove(pick(count))
        };
        if let Some(task) = task {
            task.execute(SpawnTarget::Local(ready.clone()));
        }
    }
    run.panic_resume();
}

// ------------------------------------------------------------------------------------------------------------ pool

/// The pool's shared half: the injector, every worker's stealer and the sleep signal.
struct Pool {
    injector: Injector<Task>,
    /// `Spawner::spawn_background`'s tasks.
    background: Injector<Task>,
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

    /// The next task for the worker owning `deque`: its own first, then the injector's, then another worker's, and one
    /// of the background last, unless the worker looks from a job that `waits`.
    fn task_find(&self, deque: &Worker<Task>, waits: bool) -> Option<Task> {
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
            if !retry && !waits {
                match self.background.steal() {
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
    fn work_until(self: &Arc<Self>, waits: bool, done: impl Fn() -> bool) {
        loop {
            let seen = self.epoch();
            if done() {
                break;
            }
            let task = WORKER.with_borrow(|local| local.as_ref().and_then(|local| self.task_find(&local.deque, waits)));
            match task {
                Some(task) => task.execute(SpawnTarget::Pool(self.clone())),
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
    /// Panics when the OS refuses a worker thread or the count is above `THREAD_COUNT_MAX`, which `try_new` returns
    /// instead.
    pub fn new(thread_count: usize) -> Self {
        match Self::try_new(thread_count) {
            Ok(executor) => executor,
            Err(error) => panic!("the executor's worker threads cannot start: {error}"),
        }
    }

    /// `new`, with the OS's refusal of a worker thread as its error, and a count above `THREAD_COUNT_MAX` as an
    /// `InvalidInput` one.
    pub fn try_new(thread_count: usize) -> io::Result<Self> {
        if thread_count > THREAD_COUNT_MAX {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{thread_count} threads are more than the {THREAD_COUNT_MAX} an executor runs"),
            ));
        }
        let thread_count = thread_count.max(1);
        if thread_count == 1 {
            return Ok(Self { thread_count, pool: None, workers: Vec::new() });
        }
        let deques: Vec<Worker<Task>> = (0..thread_count).map(|_| Worker::new_lifo()).collect();
        let pool = Arc::new(Pool {
            injector: Injector::new(),
            background: Injector::new(),
            stealers: deques.iter().map(Worker::stealer).collect(),
            epoch: Mutex::new(0),
            wake: Condvar::new(),
            shutdown: AtomicBool::new(false),
        });
        let mut executor = Self { thread_count, pool: Some(pool.clone()), workers: Vec::new() };
        for (index, deque) in (1..).zip(deques) {
            let pool = pool.clone();
            let worker = std::thread::Builder::new()
                .name(format!("nya-worker-{}", index - 1))
                .stack_size(WORKER_STACK_BYTES)
                .spawn(move || worker_main(pool, deque, index))?;
            executor.workers.push(worker);
        }
        Ok(executor)
    }
}

fn worker_main(pool: Arc<Pool>, deque: Worker<Task>, index: u32) {
    memory::worker_index_set(index);
    WORKER.set(Some(WorkerLocal { pool: pool.clone(), deque }));
    pool.work_until(false, || pool.shutdown.load(Ordering::Acquire));
    WORKER.set(None);
}

impl Executor for ThreadExecutor {
    fn run(&self, root: Job) {
        let Some(pool) = &self.pool else {
            run_local(root, |_| 0);
            return;
        };
        let job_context = JobContext::capture();
        let _owner = owner_enter(Owner::Harness);
        let nested = pool.is_own_worker();
        let run = Run::new(nested);
        pool.push(Task::new(root, job_context, run.clone()));
        if nested {
            pool.work_until(true, || run.is_finished());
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
    clock: Arc<dyn Clock>,
}

impl SimulatedExecutor {
    /// Runs every job on the calling thread, the next job drawn from the ready queue by `seed`, on a clock of its own.
    pub fn new(seed: Seed) -> Self {
        Self::with_clock(seed, Arc::new(SimulatedClock::new()))
    }

    /// `new` on the platform's clock, moved on by `SIMULATED_JOB_NS` as each job starts.
    pub fn with_clock(seed: Seed, clock: Arc<dyn Clock>) -> Self {
        Self { random: Mutex::new(Random::from_seed(seed)), clock }
    }
}

impl Executor for SimulatedExecutor {
    fn run(&self, root: Job) {
        run_local(root, |count| {
            self.clock.advance(SIMULATED_JOB_NS);
            let mut random = lock(&self.random);
            random.step_next();
            random.below(count as u64) as usize
        });
    }

    fn thread_count(&self) -> usize {
        1
    }
}

// -------------------------------------------------------------------------------------------------------- watchdog

/// The watchdog's longest wait between two looks, and the share of the limit it waits at most: it looks 16 times per
/// limit, so a hang is reported within two looks, an 8th of the limit, past it, and a fast run wakes it once a
/// millisecond at most.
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

/// The call that ran past the limit and ended a `watched_run`: its index and how long the watchdog saw it run by the
/// clock, a lower bound.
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
    /// The index after the last call that returned, `end` once no call follows, or `WATCHED_ABANDONED`. Runner and
    /// watchdog each move it by one compare-exchange from the index of the running call, so a call either returned or
    /// was claimed as hung, never both: a claimed call's result is dropped and its runner stops.
    finished: AtomicUsize,
    /// Whether the runner thread runs yet: until then the first call has not started, whatever the clock says.
    started: AtomicBool,
    done: AtomicBool,
    panics: Mutex<Vec<WatchedPanic>>,
    not_supported: Mutex<Option<NotSupported>>,
}

/// The call a look saw running and the clock right after it did, which bounds the call's start from above: a hang is
/// judged from there, so a watchdog that stalled charges its stall to no call.
#[derive(Clone, Copy)]
struct RunningCall {
    index: usize,
    seen_ns: u64,
}

/// What the watchdog found at one look.
enum WatchedRunState {
    Running,
    Done,
    Hung(WatchedHang),
}

struct Watchdog<'run> {
    shared: &'run WatchedShared,
    clock: &'run dyn Clock,
    end: usize,
    limit_ns: u64,
    /// `WatchedShared::finished` at the last look.
    finished_seen: usize,
    /// A look reads the clock before `finished`, so every call past the one a look saw running started after that
    /// look's clock reading: the previous look's reading bounds the running call's start from below, `slowest_ns`.
    since_ns: u64,
    previous_look_ns: u64,
    running: Option<RunningCall>,
    slowest_ns: u64,
}

impl Watchdog<'_> {
    /// One look at the run: which call runs now, and whether it is past the limit.
    fn running_call_check(&mut self) -> WatchedRunState {
        let now_ns = self.clock.now_ns();
        let done = self.shared.done.load(Ordering::Acquire);
        let started = self.shared.started.load(Ordering::Acquire);
        let finished = self.shared.finished.load(Ordering::Acquire);
        if finished != self.finished_seen {
            self.slowest_ns = self.slowest_ns.max(now_ns.saturating_sub(self.since_ns));
            self.finished_seen = finished;
            self.since_ns = self.previous_look_ns;
        }
        if done {
            return WatchedRunState::Done;
        }
        match self.running.filter(|call| call.index == finished) {
            Some(call) => {
                if let Some(hang) = self.hung_call_claim(call, now_ns) {
                    return WatchedRunState::Hung(hang);
                }
            }
            // At `end` every call has returned, and only the runner's own end is awaited.
            None if started && finished < self.end => {
                self.running = Some(RunningCall { index: finished, seen_ns: self.clock.now_ns() });
            }
            None => {}
        }
        self.previous_look_ns = now_ns;
        WatchedRunState::Running
    }

    /// Claims the call as hung once it ran past the limit, unless it returned in the meantime.
    fn hung_call_claim(&self, call: RunningCall, now_ns: u64) -> Option<WatchedHang> {
        let ns = now_ns.saturating_sub(call.seen_ns);
        if ns <= self.limit_ns {
            return None;
        }
        let finished = &self.shared.finished;
        let claimed = finished.compare_exchange(call.index, WATCHED_ABANDONED, Ordering::AcqRel, Ordering::Acquire);
        claimed.is_ok().then_some(WatchedHang { index: call.index, ns })
    }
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
        started: AtomicBool::new(false),
        done: AtomicBool::new(false),
        panics: Mutex::new(Vec::new()),
        not_supported: Mutex::new(None),
    });
    let runner_shared = shared.clone();
    let watching_thread = std::thread::current();
    // Read before the thread exists, so a first call that hangs before this thread looks is not counted from its end.
    let spawned_ns = clock.now_ns();
    let runner =
        std::thread::Builder::new().name("nya-watched".to_owned()).stack_size(WORKER_STACK_BYTES).spawn(move || {
            watched_calls_run(work.as_ref(), &runner_shared, first, end);
            watching_thread.unpark();
        })?;
    let wait = WATCH_WAIT_MAX.min(Duration::from_nanos(limit_ns / WATCH_LOOKS_PER_LIMIT));
    let mut watchdog = Watchdog {
        shared: &shared,
        clock,
        end,
        limit_ns,
        finished_seen: first,
        since_ns: spawned_ns,
        previous_look_ns: spawned_ns,
        running: None,
        slowest_ns: 0,
    };
    let hang = loop {
        match watchdog.running_call_check() {
            WatchedRunState::Running => std::thread::park_timeout(wait),
            WatchedRunState::Done => break None,
            WatchedRunState::Hung(hang) => break Some(hang),
        }
    };
    let slowest_ns = watchdog.slowest_ns;
    if hang.is_none() {
        let _ended = runner.join();
        let not_supported = lock(&shared.not_supported).take();
        if let Some(phase) = not_supported {
            Caught::NotSupported(phase).resume();
        }
    }
    let panics = std::mem::take(&mut *lock(&shared.panics));
    Ok(Watched { panics, hang, slowest_ns })
}

/// Starts `work` on a thread of its own that nothing joins, for work that waits as long as the process lives: the crash
/// funnel's wait for a signal. It runs no job and carries no `JobContext`.
pub fn detached_thread_start(name: &str, work: impl FnOnce() + Send + 'static) -> io::Result<()> {
    std::thread::Builder::new().name(name.to_owned()).spawn(work).map(drop)
}

fn watched_calls_run<Work: Fn(usize)>(work: &Work, shared: &WatchedShared, first: usize, end: usize) {
    shared.started.store(true, Ordering::Release);
    for index in first..end {
        let result = catch_unwind(AssertUnwindSafe(|| work(index)));
        // Held across the exchange, so a watchdog claiming the next call takes this call's panic with the others.
        let mut panics = lock(&shared.panics);
        let not_supported = result.as_ref().err().and_then(|payload| payload.downcast_ref::<NotSupported>()).copied();
        let finished = if not_supported.is_some() { end } else { index + 1 };
        if shared.finished.compare_exchange(index, finished, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return;
        }
        if let Some(phase) = not_supported {
            *lock(&shared.not_supported) = Some(phase);
            break;
        }
        if let Err(payload) = result {
            panics.push(WatchedPanic { index, message: panic_message_or_phase(payload.as_ref()) });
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
type MapSlot<Output> = Mutex<Option<Result<Output, Caught>>>;

/// One job per item on `executor`, results in item order, never completion order, so a phase's output is the same at
/// any thread count. A panicking job gives its `PanicRecord` and every other result is unchanged; a job reaching
/// `harness::not_supported` ends the whole map with that panic, the first such item's, once every job has finished.
pub fn map<Item, Output, Work>(
    executor: &dyn Executor,
    items: Vec<Item>,
    work: Arc<Work>,
) -> Vec<Result<Output, PanicRecord>>
where
    Item: Send + 'static,
    Output: Send + 'static,
    Work: Fn(Item) -> Output + Send + Sync + 'static,
{
    let caller = owned_capture();
    let _owner = owner_enter(Owner::Harness);
    let results: Arc<Vec<MapSlot<Output>>> = Arc::new((0..items.len()).map(|_| Mutex::new(None)).collect());
    let root_results = results.clone();
    executor.run(Box::new(move |spawner: &Spawner| {
        for (index, item) in items.into_iter().enumerate() {
            let work = work.clone();
            let results = root_results.clone();
            spawner.spawn(Box::new(move |_: &Spawner| {
                let result = {
                    let _owner = owned_install(caller);
                    panic_catch(|| work(item))
                };
                *lock(&results[index]) = Some(result);
            }));
        }
    }));
    results
        .iter()
        .enumerate()
        .map(|(index, slot)| match lock(slot).take() {
            Some(Ok(output)) => Ok(output),
            Some(Err(Caught::Panic(record))) => Err(record),
            Some(Err(caught @ Caught::NotSupported(_))) => caught.resume(),
            None => panic!("the executor returned before the job of item {index} ran, breaking `Executor::run`"),
        })
        .collect()
}
