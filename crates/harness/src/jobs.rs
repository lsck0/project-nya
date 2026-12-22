//! Every thread the compiler runs, COMPILER_SPEC, Parallelism: one `Executor` trait, `ThreadExecutor` on a persistent
//! work-stealing pool over `crossbeam-deque`, and `SimulatedExecutor`, one OS thread with a seeded ready queue.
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

use crossbeam_deque::{Injector, Steal, Stealer, Worker};

use crate::crash::NotSupported;
use crate::sim::{Random, Seed, panic_message};

/// A job; it may spawn more through the `Spawner` it is given, and its run waits for all of them.
pub type Job = Box<dyn FnOnce(&Spawner) + Send>;

/// Worker threads' stacks: a 10 000-deep query chain overflows 8 MB.
pub const WORKER_STACK_BYTES: usize = 64 << 20;

fn lock<Value>(mutex: &Mutex<Value>) -> MutexGuard<'_, Value> {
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
