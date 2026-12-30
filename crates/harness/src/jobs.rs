//! Every thread the compiler runs, COMPILER_SPEC, Parallelism.
//!
//! Work over many items is a batch, which hands out ranges of indexes and makes no job, box or allocation per item:
//!
//! 1. `batch_run` takes one state per worker, `batch_worker_count`, and sets one slot aside for each item's output.
//! 2. `Executor::ranges_run` lets workers into the batch: `Pool::batch_run` opens a `PoolBatch` and wakes the workers,
//!    who join it, `PoolBatch::worker_join`. A small batch, one thread and the simulation run on the calling thread.
//! 3. Each worker calls the work once with its state; the work claims range after range, `Claims::next_range`, and runs
//!    each item through `Claims::item`, which catches the item's panic and stores its output by index.
//! 4. The last worker to leave ends the batch, `PoolBatch::worker_leave`. By then every state in use is dropped.
//! 5. `batch_run` drops the unused states and the work and gives the outputs as `Mapped`, in item order.
//!
//! `map` is a batch over owned items. Jobs that spawn jobs go through these steps:
//!
//! 1. `Executor::run` starts a `Run` with its root job.
//! 2. `Spawner::spawn` makes each further job a `Task`, which holds the context of the thread that spawned it.
//! 3. A worker finds its next task, `Pool::task_find`, or `run_local` picks one when all jobs share one thread.
//! 4. `Task::execute` runs the job under that context and catches its panic.
//! 5. `Run::job_finish` counts the job as done, and the last one ends the run.
//! 6. `Run::panic_resume` raises the first panic on the caller.
//!
//! `ThreadExecutor` runs on a persistent work-stealing pool, `SimulatedExecutor` on one thread with a seeded order.
//!
//! Three threads run no jobs: `deep_stack_run` gives a process's main work a worker's stack, `watched_run` makes a run
//! of calls on a thread of its own and ends it when one hangs, for the fuzz mutator, and `detached_thread_start` starts
//! the thread that waits for a crash signal.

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
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock, TryLockError};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_deque::{Injector, Stealer, Worker};

use crate::crash::{
    Caught, NotSupported, PanicRecord, PanicReporter, context_panic_catch, panic_catch, panic_message_or_phase,
    panic_resume,
};
use crate::memory::{self, Memory};
use crate::meter::{Owned, Owner, OwnerGuard, owned_capture, owned_install, owner_enter};
use crate::sim::{Clock, Random, Seed, SimulatedClock};
use crate::trace::{SESSION_THREAD_LIMIT, SessionReader};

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

/// How often and how long apart `tried_for_a_moment` asks: 200 ms at most.
const MOMENT_TRIES: u32 = 200;
const MOMENT_WAIT: Duration = Duration::from_millis(1);

/// What `ask` answers within a moment, for a thread that waits for one that may be stopped for good.
pub(crate) fn tried_for_a_moment<Answer, Ask>(mut ask: Ask) -> Option<Answer>
where
    Ask: FnMut() -> Option<Answer>,
{
    for _ in 0..MOMENT_TRIES {
        if let Some(answer) = ask() {
            return Some(answer);
        }
        std::thread::park_timeout(MOMENT_WAIT);
    }
    None
}

/// `lock`, given up after a moment: a thread that a signal stopped keeps its locks for good.
pub fn lock_for_a_moment<Value>(mutex: &Mutex<Value>) -> Option<MutexGuard<'_, Value>> {
    tried_for_a_moment(|| match mutex.try_lock() {
        Ok(value) => Some(value),
        Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    })
}

/// A value on cache lines of its own, a pair of them, since the processor fetches lines by twos: threads that write it
/// take no line from threads that read what stands beside it.
#[derive(Default)]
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

/// One thread's contexts of every hook, in the hooks' order.
type HookContexts = Vec<Box<dyn Any + Send>>;

static CONTEXT_HOOKS: RwLock<Vec<ContextHook>> = RwLock::new(Vec::new());

/// Adds a job context hook for the rest of the process; each kind of context registers once, at its setup. `capture` is
/// called on the spawning thread at each spawn and `install` on the running thread just before the job runs; the guard
/// it returns drops once the job has finished. A batch captures once per worker and installs as the worker joins, for all
/// the items it runs. Hooks run in the order they were added, after the `JobContext` is
/// installed, and their guards drop in reverse, before it is removed.
pub fn context_hook_set(capture: ContextCapture, install: ContextInstall) {
    CONTEXT_HOOKS.write().unwrap_or_else(PoisonError::into_inner).push(ContextHook { capture, install });
}

fn hook_contexts_capture() -> HookContexts {
    let hooks = CONTEXT_HOOKS.read().unwrap_or_else(PoisonError::into_inner);
    hooks.iter().map(|hook| (hook.capture)()).collect()
}

/// Installs each captured context through its hook; the guards come back in reverse, so dropping them restores the
/// thread in the reverse order of installing.
fn hook_contexts_install(contexts: HookContexts) -> Vec<Box<dyn Any>> {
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
#[derive(Default)]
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
        Arc::new(Self { pending: AtomicUsize::new(1), nested, ..Self::default() })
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
    hook_contexts: HookContexts,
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
        if run.job_finish()
            && let SpawnTarget::Pool(pool) = target
        {
            pool.sleepers_wake(Condvar::notify_all);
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
        self.task_push(job, false);
    }

    /// Spawns at priority one, COMPILER_SPEC, Parallelism: a worker takes the job only when it finds none of `spawn`'s.
    /// In a run a job waits for, it is `spawn`, since a job that waits helps with `spawn`'s jobs alone: a long one of
    /// the background would hold it up.
    pub fn spawn_background(&self, job: Job) {
        self.task_push(job, !self.run.nested);
    }

    fn task_push(&self, job: Job, is_background: bool) {
        let job_context = JobContext::capture();
        let _owner = owner_enter(Owner::Harness);
        let task = Task::new(job, job_context, self.run.clone());
        // Counted once no hook can panic any more, since nobody would count it done.
        self.run.pending.fetch_add(1, Ordering::AcqRel);
        match &self.target {
            SpawnTarget::Pool(pool) if is_background => {
                pool.background.push(task);
                // Not one alone, which could be a job that waits and takes none of the background.
                pool.sleepers_wake(Condvar::notify_all);
            }
            SpawnTarget::Pool(pool) => pool.push(task),
            SpawnTarget::Local(ready) if is_background => lock(ready).background.push_back(task),
            SpawnTarget::Local(ready) => lock(ready).tasks.push_back(task),
        }
    }
}

pub trait Executor: Send + Sync {
    /// Runs `root` and every job spawned from it, transitively, and returns once all have finished. A job's panic is
    /// caught at the job, with its record for the crash funnel, and raised again on the caller once the other jobs have
    /// run on to their end. Of several the one caught first in time is raised, which depends on the schedule; a batch
    /// gives each item its own.
    fn run(&self, root: Job);
    /// Calls `run.work` on up to `run.worker_count` threads at once, which claim each of the ranges once between them,
    /// and returns when all of them have left and nothing holds the work any more. The half of `batch_run` that knows no
    /// types. A worker that leaves before the last range, by a panic or a return, ends the claims of all. A panic that
    /// leaves the work is raised on the caller, the one caught first in time.
    fn ranges_run(&self, run: RangeRun);
    fn thread_count(&self) -> usize;
    /// How many threads the OS refused of those asked for.
    fn threads_refused(&self) -> usize {
        0
    }
    /// Whether work runs in another order than its own, on several threads or by a seed. Work that is done ahead only so
    /// that several threads share it asks this, since one thread that takes everything in order gains nothing by it.
    fn varies_order(&self) -> bool {
        self.thread_count() > 1
    }
}

/// What a worker of a batch does: it calls `claim` for the index of its next range until there is none.
pub trait RangeWork: Send + Sync {
    fn ranges_work(&self, claim: &mut dyn FnMut() -> Option<u32>);
}

/// One batch as an executor sees it. At most `worker_count` threads call `work`, the calling one among them.
/// `caller_may_work` lets a single range run on a caller outside the pool, whose stack may be smaller than a worker's.
pub struct RangeRun {
    work: Arc<dyn RangeWork>,
    range_count: u32,
    worker_count: usize,
    caller_may_work: bool,
}

/// Runs the work on the calling thread, `range_claim` giving it the ranges.
fn ranges_run_here<Claim>(work: Arc<dyn RangeWork>, mut range_claim: Claim)
where
    Claim: FnMut() -> Option<u32>,
{
    if let Err(caught) = panic_catch(|| work.ranges_work(&mut range_claim)) {
        caught.resume();
    }
}

/// What a job carries from the thread that spawned it: the executor captures it at `spawn` and installs it on the
/// thread running the job, so the job works in the spawner's memory and records into its trace session, or into none, a
/// panic the spawner's `crash::catch` will report prints nothing on the worker, and the job's allocator calls count for
/// the spawner's owner.
#[derive(Clone)]
pub struct JobContext {
    trace: crate::trace::SpawnerSession,
    memory: Option<Memory>,
    panic_reporter: PanicReporter,
    owned: Owned,
}

impl JobContext {
    /// The calling thread's context: the trace session it records into, the memory it works in, whether its panics are
    /// reported and whom its allocator calls count for.
    pub fn capture() -> Self {
        Self {
            trace: crate::trace::spawner_session_capture(),
            memory: memory::current_if_entered(),
            panic_reporter: crate::crash::reporter_capture(),
            owned: owned_capture(),
        }
    }

    /// What a crash report reads of the session of a thread that a signal stopped.
    pub(crate) fn stopped_session_reader(&self) -> SessionReader {
        SessionReader::of_stopped(&self.trace)
    }

    /// Makes the calling thread run under this context until the guard drops.
    pub fn install(&self) -> JobContextGuard {
        JobContextGuard {
            _trace: crate::trace::spawner_session_install(&self.trace),
            _memory: memory::current_replace(self.memory.as_ref()),
            _reporter: crate::crash::reporter_enter(self.panic_reporter),
            _owner: owned_install(self.owned),
        }
    }
}

/// Restores, when dropped, the context the thread ran under before `install`.
pub struct JobContextGuard {
    _trace: Option<crate::trace::PreviousSession>,
    _memory: Option<memory::CurrentGuard>,
    _reporter: crate::crash::ReporterGuard,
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

/// The pool's shared half: the injector, every worker's stealer and the sleep signal. `batches` holds those that still
/// run, oldest first, and `batch_count` how many they are, which a worker that looks for work reads without the lock.
/// `sleepers_waiting` counts the sleeping workers that wait for a run nested in a job, which take no batch.
#[derive(Default)]
struct Pool {
    injector: Injector<Task>,
    /// `Spawner::spawn_background`'s tasks.
    background: Injector<Task>,
    stealers: Vec<Stealer<Task>>,
    batches: Mutex<Vec<Arc<PoolBatch>>>,
    batch_count: AtomicUsize,
    signal: CacheAligned<PoolSignal>,
    sleepers_waiting: Mutex<usize>,
    wake: Condvar,
    shutdown: AtomicBool,
}

/// What a push writes and a worker checks before it sleeps. A push raises the epoch and then reads the sleepers; a worker
/// counts itself a sleeper and then reads the epoch. All four are `SeqCst`, so one of the two sees the other and no wake
/// is lost, while a push that finds no sleeper takes no lock and makes no system call. The epoch also rises at each batch
/// and at each run's end, so a worker that found nothing sleeps only while nothing changed.
#[derive(Default)]
struct PoolSignal {
    epoch: AtomicU64,
    sleepers: AtomicUsize,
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
        self.sleepers_wake(Condvar::notify_one);
    }

    /// Wakes the sleeping workers that `notify` takes, one or all.
    fn sleepers_wake(&self, notify: fn(&Condvar)) {
        self.signal.epoch.fetch_add(1, Ordering::SeqCst);
        if self.signal.sleepers.load(Ordering::SeqCst) > 0 {
            let _sleepers_waiting = lock(&self.sleepers_waiting);
            notify(&self.wake);
        }
    }

    /// Wakes `count` workers for a batch, or all when one of the sleepers waits in a job: it would take no batch, and the
    /// wake meant for another worker would be lost on it.
    fn wake_for_batch(&self, count: usize) {
        self.signal.epoch.fetch_add(1, Ordering::SeqCst);
        let sleepers = self.signal.sleepers.load(Ordering::SeqCst);
        if sleepers == 0 {
            return;
        }
        let sleepers_waiting = lock(&self.sleepers_waiting);
        if *sleepers_waiting > 0 || count >= sleepers {
            return self.wake.notify_all();
        }
        for _ in 0..count {
            self.wake.notify_one();
        }
    }

    fn epoch(&self) -> u64 {
        self.signal.epoch.load(Ordering::SeqCst)
    }

    /// Sleeps until the epoch moves past `seen` or the pool shuts down.
    fn sleep(&self, seen: u64, waits: bool) {
        let mut sleepers_waiting = lock(&self.sleepers_waiting);
        *sleepers_waiting += usize::from(waits);
        self.signal.sleepers.fetch_add(1, Ordering::SeqCst);
        while self.epoch() == seen && !self.shutdown.load(Ordering::Acquire) {
            sleepers_waiting = self.wake.wait(sleepers_waiting).unwrap_or_else(PoisonError::into_inner);
        }
        self.signal.sleepers.fetch_sub(1, Ordering::SeqCst);
        *sleepers_waiting -= usize::from(waits);
    }

    /// The next task for the worker owning `deque`: its own first, then the injector's, then another worker's.
    fn task_find(&self, deque: &Worker<Task>) -> Option<Task> {
        if let Some(task) = deque.pop() {
            return Some(task);
        }
        loop {
            let own = self.injector.steal_batch_and_pop(deque);
            let found = own.or_else(|| self.stealers.iter().map(Stealer::steal).collect());
            if !found.is_retry() {
                return found.success();
            }
        }
    }

    fn background_task_find(&self) -> Option<Task> {
        let mut tries = std::iter::repeat_with(|| self.background.steal());
        tries.find(|found| !found.is_retry())?.success()
    }

    /// Works in the oldest batch that takes another worker, until that batch has no range left; false when none does.
    fn batch_help(&self) -> bool {
        if self.batch_count.load(Ordering::Acquire) == 0 {
            return false;
        }
        let joined = lock(&self.batches).iter().find_map(|batch| batch.worker_join());
        let Some(joined) = joined else { return false };
        joined.ranges_work();
        true
    }

    /// Runs a batch on this pool: the workers that are free join it, and the calling thread too when it is one of them.
    /// A caller outside the pool sleeps, since its stack is not a worker's. A worker that waits here for the others
    /// takes no other work, so it never starts a second item of a batch around this one.
    fn batch_run(self: &Arc<Self>, run: RangeRun) {
        let batch = Arc::new(PoolBatch::new(&run));
        let is_worker = self.is_own_worker();
        let others = run.worker_count - usize::from(is_worker);
        batch.open(run.work);
        lock(&self.batches).push(batch.clone());
        self.batch_count.fetch_add(1, Ordering::AcqRel);
        self.wake_for_batch(others);
        if is_worker && let Some(joined) = batch.worker_join() {
            joined.ranges_work();
        }
        let panic_first = batch.wait_and_close();
        lock(&self.batches).retain(|open| !Arc::ptr_eq(open, &batch));
        self.batch_count.fetch_sub(1, Ordering::AcqRel);
        if let Some(caught) = panic_first {
            caught.resume();
        }
    }

    /// Runs tasks on the calling worker until `done` holds; the worker loop and a run nested inside a job, which `waits`
    /// and so takes neither batches nor the background. The epoch is read before `done`, so a run that finishes between
    /// the two moves the epoch and the sleep returns at once.
    fn work_until(self: &Arc<Self>, waits: bool, done: impl Fn() -> bool) {
        loop {
            let seen = self.epoch();
            if done() {
                break;
            }
            let mut task = WORKER.with_borrow(|local| local.as_ref().and_then(|local| self.task_find(&local.deque)));
            if task.is_none() && !waits {
                if self.batch_help() {
                    continue;
                }
                task = self.background_task_find();
            }
            let Some(task) = task else {
                self.sleep(seen, waits);
                continue;
            };
            task.execute(SpawnTarget::Pool(self.clone()));
        }
    }

    fn is_own_worker(self: &Arc<Self>) -> bool {
        WORKER.with_borrow(|local| local.as_ref().is_some_and(|local| Arc::ptr_eq(&local.pool, self)))
    }
}

/// One batch on a pool, from `Pool::batch_run` until its last worker has left. The cursor is the next range to claim,
/// past `range_count` once none is left; every worker writes it at each range.
struct PoolBatch {
    range_count: u32,
    job_context: JobContext,
    door: Mutex<BatchDoor>,
    finished_signal: Condvar,
    cursor: CacheAligned<AtomicU64>,
}

/// What a worker takes as it joins and what it leaves, under a lock taken twice per worker and never per range. The work
/// is there while the batch is open, and the contexts are those of the workers that may still join.
struct BatchDoor {
    work: Option<Arc<dyn RangeWork>>,
    hook_contexts: Vec<HookContexts>,
    workers_inside: usize,
    panic_first: Option<Caught>,
}

/// A worker inside a batch.
struct JoinedWorker {
    batch: Arc<PoolBatch>,
    work: Arc<dyn RangeWork>,
    hook_contexts: HookContexts,
}

impl PoolBatch {
    fn new(run: &RangeRun) -> Self {
        let hook_contexts = (0..run.worker_count).map(|_| hook_contexts_capture()).collect();
        Self {
            range_count: run.range_count,
            job_context: JobContext::capture(),
            door: Mutex::new(BatchDoor { work: None, hook_contexts, workers_inside: 0, panic_first: None }),
            finished_signal: Condvar::new(),
            cursor: CacheAligned::new(AtomicU64::new(0)),
        }
    }

    fn open(&self, work: Arc<dyn RangeWork>) {
        lock(&self.door).work = Some(work);
    }

    fn ranges_are_claimed(&self) -> bool {
        self.cursor.load(Ordering::Relaxed) >= u64::from(self.range_count)
    }

    /// The next range no worker has claimed.
    fn range_claim(&self) -> Option<u32> {
        let range = self.cursor.fetch_add(1, Ordering::Relaxed);
        u32::try_from(range).ok().filter(|&range| range < self.range_count)
    }

    /// Lets the calling worker in, unless every range is claimed, enough workers joined or the batch is closed.
    fn worker_join(self: &Arc<Self>) -> Option<JoinedWorker> {
        if self.ranges_are_claimed() {
            return None;
        }
        let mut door = lock(&self.door);
        let work = door.work.clone()?;
        let hook_contexts = door.hook_contexts.pop()?;
        door.workers_inside += 1;
        Some(JoinedWorker { batch: self.clone(), work, hook_contexts })
    }

    /// Counts a worker out, which holds nothing of the batch's work any more, and ends the batch with the last. The
    /// ranges it leaves unclaimed, by a panic or an early return, nobody claims: every other worker may be waiting for a
    /// batch or a run of its own, and none would come for them.
    fn worker_leave(&self, result: Result<(), Caught>) {
        let mut door = lock(&self.door);
        self.cursor.fetch_max(u64::from(self.range_count), Ordering::Relaxed);
        if let Err(caught) = result {
            door.panic_first.get_or_insert(caught);
        }
        door.workers_inside -= 1;
        if self.is_finished(&door) {
            self.finished_signal.notify_all();
        }
    }

    /// Whether nobody is inside and no range is left, so that nobody will come.
    fn is_finished(&self, door: &BatchDoor) -> bool {
        door.workers_inside == 0 && self.ranges_are_claimed()
    }

    /// Waits for the last worker and takes the work back out, so no thread that still holds the batch holds the work.
    fn wait_and_close(&self) -> Option<Caught> {
        let mut door = lock(&self.door);
        while !self.is_finished(&door) {
            door = self.finished_signal.wait(door).unwrap_or_else(PoisonError::into_inner);
        }
        let work = door.work.take();
        let hook_contexts = std::mem::take(&mut door.hook_contexts);
        let panic_first = door.panic_first.take();
        // What these drop is the caller's code, which runs under no lock.
        drop(door);
        drop(work);
        drop(hook_contexts);
        panic_first
    }
}

impl JoinedWorker {
    /// Runs the work under the context of the batch's caller until no range is left, and leaves the batch. A panic of
    /// the work or of a guard of the context, whose drops may refuse what the work left behind, goes to the caller.
    fn ranges_work(self) {
        let JoinedWorker { batch, work, hook_contexts } = self;
        let batch = &*batch;
        let mut leave = WorkerLeave { batch, result: Ok(()) };
        let mut work_ended = Ok(());
        let context_ended = context_panic_catch(|| {
            let _context_guard = batch.job_context.install();
            let _hook_guards = hook_contexts_install(hook_contexts);
            work_ended = panic_catch(move || work.ranges_work(&mut || batch.range_claim()));
        });
        leave.result = work_ended.and(context_ended);
    }
}

/// Counts a worker out of its batch as it drops, by return or by unwinding, since the caller sleeps until the last one
/// has left.
struct WorkerLeave<'batch> {
    batch: &'batch PoolBatch,
    result: Result<(), Caught>,
}

impl Drop for WorkerLeave<'_> {
    fn drop(&mut self) {
        self.batch.worker_leave(std::mem::replace(&mut self.result, Ok(())));
    }
}

/// A persistent work-stealing pool; with one thread it runs every job on the calling thread.
pub struct ThreadExecutor {
    thread_count: usize,
    threads_refused: usize,
    pool: Option<Arc<Pool>>,
    workers: Vec<JoinHandle<()>>,
}

impl ThreadExecutor {
    /// A pool of `thread_count` workers with 64 MB stacks; 1 runs every job on the calling thread, and 0 counts as 1.
    /// Panics when the OS refuses a worker thread or the count is above `THREAD_COUNT_MAX`, which `try_new` returns
    /// instead.
    pub fn new(thread_count: usize) -> Self {
        Self::try_new(thread_count)
            .unwrap_or_else(|error| panic!("the executor's worker threads cannot start: {error}"))
    }

    /// `try_new` with fewer threads where the OS refuses so many: half as many each time, so that the work keeps what
    /// the other half would have taken, and `thread_count_min` at least.
    pub fn try_new_most(thread_count: usize, thread_count_min: usize) -> io::Result<Self> {
        let mut asked = thread_count;
        loop {
            match Self::try_new(asked) {
                Ok(mut executor) => {
                    executor.threads_refused = thread_count.saturating_sub(asked);
                    return Ok(executor);
                }
                Err(error) if error.kind() == io::ErrorKind::InvalidInput || asked <= thread_count_min => {
                    return Err(error);
                }
                Err(_) => asked = (asked / 2).max(thread_count_min),
            }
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
            return Ok(Self { thread_count, threads_refused: 0, pool: None, workers: Vec::new() });
        }
        let deques: Vec<Worker<Task>> = (0..thread_count).map(|_| Worker::new_lifo()).collect();
        let pool = Arc::new(Pool { stealers: deques.iter().map(Worker::stealer).collect(), ..Pool::default() });
        let mut executor = Self { thread_count, threads_refused: 0, pool: Some(pool.clone()), workers: Vec::new() };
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
            return run_local(root, |_| 0);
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

    fn ranges_run(&self, run: RangeRun) {
        if let Some(pool) = &self.pool {
            let is_small = run.range_count <= 1 && (run.caller_may_work || pool.is_own_worker());
            if run.range_count > 0 && !is_small {
                return pool.batch_run(run);
            }
        }
        let mut ranges = 0..run.range_count;
        ranges_run_here(run.work, || ranges.next());
    }

    fn threads_refused(&self) -> usize {
        self.threads_refused
    }

    fn thread_count(&self) -> usize {
        self.thread_count
    }
}

impl Drop for ThreadExecutor {
    fn drop(&mut self) {
        if let Some(pool) = &self.pool {
            pool.shutdown.store(true, Ordering::Release);
            pool.sleepers_wake(Condvar::notify_all);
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

    /// Moves the clock on by one job and draws which of `count` ready ones it is.
    fn job_pick(&self, count: usize) -> usize {
        self.clock.advance(SIMULATED_JOB_NS);
        let mut random = lock(&self.random);
        random.step_next();
        random.below(count as u64) as usize
    }
}

impl Executor for SimulatedExecutor {
    fn run(&self, root: Job) {
        run_local(root, |count| self.job_pick(count));
    }

    /// Draws as a root job that spawns one job per range would, so a seed's order holds whichever way work is run.
    fn ranges_run(&self, run: RangeRun) {
        self.job_pick(1);
        let mut ranges: Vec<u32> = (0..run.range_count).collect();
        ranges_run_here(run.work, || (!ranges.is_empty()).then(|| ranges.remove(self.job_pick(ranges.len()))));
    }

    fn thread_count(&self) -> usize {
        1
    }

    fn varies_order(&self) -> bool {
        true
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
#[derive(Default)]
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
    let shared = Arc::new(WatchedShared { finished: AtomicUsize::new(first), ..WatchedShared::default() });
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

/// Runs `work` on a thread with a worker's stack and waits for it: a process's first thread has the stack the system
/// gives it, 8 MB, and runs jobs like the workers. A panic of `work` goes on in the caller, and where the system
/// refuses the thread the caller runs `work` itself.
pub fn deep_stack_run<Answer, Work>(work: Work) -> Answer
where
    Answer: Send,
    Work: Fn() -> Answer + Sync,
{
    std::thread::scope(|scope| {
        let builder = std::thread::Builder::new().name("nya-main".to_owned()).stack_size(WORKER_STACK_BYTES);
        let Ok(running) = builder.spawn_scoped(scope, &work) else { return work() };
        running.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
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

// --------------------------------------------------------------------------------------------------------- batches

/// One item's output, written by the worker that ran it.
type OutputSlot<Output> = Mutex<Option<Output>>;

/// An item that panicked, before `Mapped` tells a later phase's form from a panic.
struct ItemCaught {
    index: u32,
    caught: Caught,
}

/// An item of a batch that panicked.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ItemPanic {
    pub index: u32,
    pub record: PanicRecord,
}

/// What `batch_run` gives: every item's output by its index, but for the items that panicked.
pub struct Mapped<Output> {
    slots: Box<[OutputSlot<Output>]>,
    panics: Vec<ItemPanic>,
}

impl<Output> Mapped<Output> {
    /// The items that panicked, by index.
    pub fn panics(&self) -> &[ItemPanic] {
        &self.panics
    }

    /// Every item's output or panic, in item order.
    pub fn results(self) -> impl ExactSizeIterator<Item = Result<Output, PanicRecord>> {
        let mut panics = self.panics.into_iter();
        self.slots.into_iter().map(move |slot| {
            // `mapped_make` checked that each item without an output has its panic, and both stand in item order.
            slot_output(slot).ok_or_else(|| panics.next().expect("an item without an output has a panic").record)
        })
    }

    /// Every item's output, in item order; the first item's panic is raised again when one panicked.
    pub fn outputs_or_resume(mut self) -> impl ExactSizeIterator<Item = Output> {
        if !self.panics.is_empty() {
            panic_resume(self.panics.swap_remove(0).record);
        }
        self.results().map(|result| result.unwrap_or_else(|record| panic_resume(record)))
    }
}

fn slot_output<Output>(slot: OutputSlot<Output>) -> Option<Output> {
    slot.into_inner().unwrap_or_else(PoisonError::into_inner)
}

/// A worker's hold on its batch, through which it claims ranges of items and runs them.
pub struct Claims<'batch, Output> {
    range_claim: &'batch mut dyn FnMut() -> Option<u32>,
    count: u32,
    grain: u32,
    slots: &'batch [OutputSlot<Output>],
    panics: &'batch Mutex<Vec<ItemCaught>>,
}

impl<Output> Claims<'_, Output> {
    /// The next range of items, which this worker alone runs; `None` once every item is claimed.
    pub fn next_range(&mut self) -> Option<Range<u32>> {
        let start = (self.range_claim)()? * self.grain;
        Some(start..start.saturating_add(self.grain).min(self.count))
    }

    /// Runs one item of a claimed range and keeps its output, or its panic, by `index`. The worker goes on after a
    /// panic, so whatever `work` left half done in the state must be cleared as the next item starts.
    pub fn item<Work>(&mut self, index: u32, work: Work)
    where
        Work: FnOnce() -> Output,
    {
        match panic_catch(work) {
            Ok(output) => {
                let earlier = lock(&self.slots[index as usize]).replace(output);
                assert!(earlier.is_none(), "item {index} of a batch ran twice");
            }
            Err(caught) => lock(self.panics).push(ItemCaught { index, caught }),
        }
    }
}

/// The items of a batch, `count` of them handed out in ranges of `grain`, and what only the caller can make for its
/// workers: a state for each, `batch_worker_count`.
pub struct BatchItems<State> {
    pub states: Vec<State>,
    pub count: u32,
    pub grain: u32,
}

impl BatchItems<()> {
    /// Items for workers that take no state, so that any number of them may join.
    pub fn stateless(count: u32, grain: u32) -> Self {
        // A list of `()` takes no memory.
        Self { states: vec![(); THREAD_COUNT_MAX], count, grain }
    }
}

/// The number of `items` as a batch counts them.
pub fn item_count<Item>(items: &[Item]) -> u32 {
    u32::try_from(items.len()).unwrap_or_else(|_| panic!("{} items are more than a batch numbers", items.len()))
}

/// A batch with its types, which the executor sees as `RangeWork`. The states are those no worker has taken. The
/// allocator calls of `work` count for `caller`, the batch's own for the harness.
struct Batch<State, Output, Work> {
    work: Work,
    states: Mutex<Vec<State>>,
    count: u32,
    grain: u32,
    slots: Box<[OutputSlot<Output>]>,
    panics: Mutex<Vec<ItemCaught>>,
    caller: Owned,
}

impl<State, Output, Work> RangeWork for Batch<State, Output, Work>
where
    State: Send,
    Output: Send,
    Work: Fn(State, &mut Claims<'_, Output>) + Send + Sync,
{
    fn ranges_work(&self, claim: &mut dyn FnMut() -> Option<u32>) {
        let state = lock(&self.states).pop();
        if let Some(state) = state {
            let mut claims = Claims {
                range_claim: claim,
                count: self.count,
                grain: self.grain,
                slots: &self.slots,
                panics: &self.panics,
            };
            let _owner = owned_install(self.caller);
            (self.work)(state, &mut claims);
        }
    }
}

/// The states a `batch_run` over `count` items by `grain` can use: one per thread, and never more than there are ranges.
pub fn batch_worker_count(executor: &dyn Executor, count: u32, grain: u32) -> usize {
    executor.thread_count().min(count.div_ceil(grain) as usize)
}

/// Runs `items` in ranges, the outputs in item order, never completion order, so a phase's output is
/// the same at any thread count. Each worker calls `work` once, with one of `states`, and `work` claims ranges until
/// there are none:
///
/// ```ignore
/// batch_run(executor, BatchItems { states: databases, count, grain: 64 }, move |database, claims| {
///     let mut kept = Vec::new();
///     while let Some(range) = claims.next_range() {
///         for index in range {
///             claims.item(index, || function_lower(&database, index, &mut kept));
///         }
///     }
/// });
/// ```
///
/// What a worker makes itself it makes inside `work`. Every state, the work and all it holds are dropped when this
/// returns or unwinds. Beyond what `work` allocates, a batch makes a constant number of allocator calls and none per
/// item or range.
///
/// A batch of one range runs on the calling thread and wakes nobody. A panicking item gives its `PanicRecord`, and every
/// other item runs; an item that reaches `harness::not_supported` ends the batch with that panic, the first such item's,
/// once every other has run. A panic in `work` outside `Claims::item` is raised on the caller, and the items that no
/// worker has claimed by then do not run.
pub fn batch_run<State, Output, Work>(executor: &dyn Executor, items: BatchItems<State>, work: Work) -> Mapped<Output>
where
    State: Send + 'static,
    Output: Send + 'static,
    Work: Fn(State, &mut Claims<'_, Output>) + Send + Sync + 'static,
{
    batch_run_from(BatchCaller { executor, may_work: true }, items, work)
}

/// Who runs a batch: a single range runs on a caller outside the pool only where it `may_work`.
struct BatchCaller<'executor> {
    executor: &'executor dyn Executor,
    may_work: bool,
}

fn batch_run_from<State, Output, Work>(caller: BatchCaller<'_>, items: BatchItems<State>, work: Work) -> Mapped<Output>
where
    State: Send + 'static,
    Output: Send + 'static,
    Work: Fn(State, &mut Claims<'_, Output>) + Send + Sync + 'static,
{
    let BatchCaller { executor, may_work: caller_may_work } = caller;
    let BatchItems { states, count, grain } = items;
    assert!(grain > 0, "a batch hands out ranges of at least one item");
    assert!(count == 0 || !states.is_empty(), "a batch of {count} items has a state for a worker");
    let worker_count = batch_worker_count(executor, count, grain).min(states.len());
    let owned = owned_capture();
    let _owner = owner_enter(Owner::Harness);
    let batch = Arc::new(Batch {
        work,
        states: Mutex::new(states),
        count,
        grain,
        slots: (0..count).map(|_| Mutex::new(None)).collect(),
        panics: Mutex::new(Vec::new()),
        caller: owned,
    });
    let range_count = count.div_ceil(grain);
    executor.ranges_run(RangeRun { work: batch.clone(), range_count, worker_count, caller_may_work });
    let Some(batch) = Arc::into_inner(batch) else {
        panic!("the executor still holds a batch's work, breaking `Executor::ranges_run`")
    };
    let Batch { work, states, slots, panics, .. } = batch;
    drop(states);
    drop(work);
    mapped_make(slots, panics.into_inner().unwrap_or_else(PoisonError::into_inner))
}

/// Puts the panics into item order, raises the first that names a later phase, and checks that every item ran.
fn mapped_make<Output>(mut slots: Box<[OutputSlot<Output>]>, mut caught_items: Vec<ItemCaught>) -> Mapped<Output> {
    caught_items.sort_unstable_by_key(|item| item.index);
    let mut panics = Vec::with_capacity(caught_items.len());
    for ItemCaught { index, caught } in caught_items {
        match caught {
            Caught::Panic(record) => panics.push(ItemPanic { index, record }),
            caught @ Caught::NotSupported(_) => caught.resume(),
        }
    }
    let mut panicked = panics.iter().map(|panic| panic.index).peekable();
    for (index, slot) in (0u32..).zip(&mut slots) {
        let has_output = slot.get_mut().unwrap_or_else(PoisonError::into_inner).is_some();
        let has_panicked = panicked.next_if_eq(&index).is_some();
        assert!(has_output != has_panicked, "item {index} of a batch ran a number of times other than once");
    }
    Mapped { slots, panics }
}

/// `work` over each of `items`, one at a time to a worker, the results in item order: a batch of ranges of one item, for
/// callers that hold their items by value. A panicking item gives its `PanicRecord` and every other result is unchanged;
/// an item reaching `harness::not_supported` ends the whole map with that panic, the first such item's, once every item
/// has run. A single item runs on a worker too, whose stack is `WORKER_STACK_BYTES`.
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
    let count = item_count(&items);
    let items: Vec<Mutex<Option<Item>>> = {
        let _owner = owner_enter(Owner::Harness);
        items.into_iter().map(|item| Mutex::new(Some(item))).collect()
    };
    let items_run = move |(): (), claims: &mut Claims<'_, Output>| {
        while let Some(range) = claims.next_range() {
            for index in range {
                claims.item(index, || {
                    let item = lock(&items[index as usize]).take();
                    match item {
                        Some(item) => work(item),
                        None => panic!("item {index} of a map ran twice"),
                    }
                });
            }
        }
    };
    let mapped = batch_run_from(BatchCaller { executor, may_work: false }, BatchItems::stateless(count, 1), items_run);
    let _owner = owner_enter(Owner::Harness);
    mapped.results().collect()
}
