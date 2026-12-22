//! Every thread the compiler runs, COMPILER_SPEC, Parallelism: one `Executor` trait, `ThreadExecutor` on a persistent
//! work-stealing pool over `crossbeam-deque`, and `SimulatedExecutor`, one OS thread with a seeded ready queue.

use std::sync::Arc;

use crate::not_supported;
use crate::sim::Seed;

/// A job; it may spawn more through the `Spawner` it is given, and its run waits for all of them.
pub type Job = Box<dyn FnOnce(&Spawner) + Send>;

/// The handle a running job spawns further jobs through.
pub struct Spawner {}

impl Spawner {
    pub fn spawn(&self, _job: Job) {
        not_supported("P0")
    }
}

pub trait Executor: Send + Sync {
    /// Runs `root` and every job spawned from it, transitively, and returns once all have finished. A job's panic is
    /// caught at the job and goes through the crash funnel; the other jobs run on.
    fn run(&self, root: Job);
    fn thread_count(&self) -> usize;
}

/// A job that panicked: the panic's message.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct JobCrash {
    pub message: String,
}

pub struct ThreadExecutor {}

impl ThreadExecutor {
    /// A pool of `thread_count` workers with 64 MB stacks; 1 runs every job on the calling thread.
    pub fn new(_thread_count: usize) -> Self {
        not_supported("P0")
    }
}

impl Executor for ThreadExecutor {
    fn run(&self, _root: Job) {
        not_supported("P0")
    }

    fn thread_count(&self) -> usize {
        not_supported("P0")
    }
}

pub struct SimulatedExecutor {}

impl SimulatedExecutor {
    /// Runs every job on the calling thread, the next job drawn from the ready queue by `seed`.
    pub fn new(_seed: Seed) -> Self {
        not_supported("P0")
    }
}

impl Executor for SimulatedExecutor {
    fn run(&self, _root: Job) {
        not_supported("P0")
    }

    fn thread_count(&self) -> usize {
        not_supported("P0")
    }
}

/// One job per item on `executor`, results in item order, never completion order, so a phase's output is the same at
/// any thread count. A panicking job gives its `JobCrash` and every other result is unchanged.
pub fn map<Item, Output, Work>(
    _executor: &dyn Executor,
    _items: Vec<Item>,
    _work: Arc<Work>,
) -> Vec<Result<Output, JobCrash>>
where
    Item: Send + 'static,
    Output: Send + 'static,
    Work: Fn(Item) -> Output + Send + Sync + 'static,
{
    not_supported("P0")
}
