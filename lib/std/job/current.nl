//! Which job the calling thread is in, in `context.job`. It stands beside `std/job` and not in it, since a file with
//! parameters is one scope for each set of them, and the context has one field of a name.
scope current;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const crash := scope "std/crash";
const io := scope "std/io";
const meta := scope "std/meta";

/// How many jobs a crash report names.
const TOLD_MAX: u64 = 16;

#context.Field.{ name = "job" }
pub const Current := struct {
    /// The address of the pool, 0 on a thread that is in no job and is no worker.
    pool: u64 = 0;
    /// Which of the pool's queues the thread puts its jobs in, 0 for every thread that is no worker.
    queue: u32 = 0;
    /// The number of the job's `Ticket`, 0 between jobs.
    ticket: u64 = 0;
    /// What the job this one lies on has here: a wait of that one runs this one. `.none` where none does.
    below: ?*Current = .none;
    /// How many jobs lie on top of each other on this thread.
    depth: u32 = 0;
    /// What a job on this thread has as `context.allocator`.
    memory: ?*mut arena.Arena = .none;
    /// The pool whose jobs this thread runs while it waits, though it is in none of them, and the arena it holds for
    /// them, so that each job it runs there takes none anew. 0 and `.none` where it waits for no pool.
    lent_pool: u64 = 0;
    lent: ?*mut arena.Arena = .none;
    /// Prints one job of a pool as a line, by that pool's address and the job's number.
    print: ?fn(pool: u64, ticket: u64) = .none;
    /// Set once the pool ends.
    ending: ?*atomic.Atomic(u32) = .none;
    /// The place of the group's first failure, and the job's own, from 1.
    failed_place: ?*atomic.Atomic(u32) = .none;
    place: u32 = 0;
};

/// Whether the job's work is no longer wanted: its pool ends, its group was cancelled, or one of the group that comes
/// before it failed. A long job asks now and then and returns early; nothing stops it otherwise.
pub const is_cancelled := fn() -> b8 {
    let job := &context.job;
    if let .some(ending) := job.ending and ending.load(.relaxed) != 0 {
        return true;
    }
    if let .some(failed) := job.failed_place {
        return failed.load(.relaxed) < job.place;
    }
    return false;
};

/// Follows a crash report with the jobs that lie on the thread, of any pool, the innermost first.
#crash.Observer
const crash_tell := fn(_: *meta.Trap) {
    if context.job.ticket == 0 {
        return;
    }
    io.eprintln(f"in a job, {context.job.depth} deep on this thread:");
    let mut at: ?*Current = .some(&context.job);
    for _ in 0 .. TOLD_MAX {
        let .some(job) := at else {
            return;
        };
        if job.ticket != 0 and let .some(print) := job.print {
            print(job.pool, job.ticket);
        }
        at = job.below;
    }
};
