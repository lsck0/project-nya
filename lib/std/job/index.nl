//! Work spread over cores: a pool of threads that runs jobs, each a function and a pointer to what it works on.
//!
//! ```nya
//! let jobs := job.Pool.create()!;
//! defer jobs.destroy();
//!
//! // A sweep over a range, back once all of it is done.
//! jobs.for_chunks(bodies.count, fn[bodies](chunk) { for body in bodies[chunk.first .. chunk.end] { body.move(); } });
//!
//! // Jobs of one's own, and what they come after.
//! let loaded := jobs.submit(level_load, &mut level);
//! let baked := jobs.submit(light_bake, &mut level, .{ after = .{ loaded } });
//! jobs.wait(baked);
//! ```
//!
//! Which of the three: `thread.group` starts a thread for each worker and is for a few long ones that block, as one per
//! connection or a watcher. `std/job` is for work that computes, many short pieces within a frame or a request, and is
//! gone when the program ends. `std/workflow` is for work that must happen although the program or the machine stops: it
//! stands in the database and is taken up again.
//!
//! **The same bits with 1 and 32 workers.** Chunks depend on the count and the grain, never on the workers; `reduce`
//! folds in the order of the chunks; `context.random` in a job or chunk follows from its creator's and its place; a
//! group fails with the failure of the job spawned first, not of the first in time. What a job writes elsewhere, and in
//! which order two jobs that do not come after one another write one place, is the program's own.
//!
//! **Waiting.** A thread that waits runs the job itself if nobody has begun it, or what that job still waits for, and
//! otherwise sleeps. It runs nothing else: an unrelated job on top of a waiting one could wait for the very job below
//! it. So a job may wait for others, on any number of workers, and only a circle never ends. One of jobs of one pool that
//! wait for each other traps as it closes, with every job in it, if fewer than 1024 jobs hang on the wait. A circle over
//! two pools, or through a lock, a channel or the join of a thread, is not found here. Every wait that takes a second
//! is logged with what it waits for.
//!
//! **Memory.** No job allocates. The pool holds `jobs_max` of them, made once, and `submit` traps when all are taken,
//! `submit_if_room` answers. A job, and each chunk of a sweep, sees the effect tables, the logger and the arenas that the
//! pool gives it, whichever thread runs it: a `with` of one of these around the wait that happens to run it does not
//! reach it. `context.state` and the fields of libraries are the running thread's own, here as everywhere, so a job is
//! handed a pointer to what it needs of them. What it pushes into `context.temporary` is gone when it ends. What it pushes
//! into `context.allocator`, an arena no other thread pushes into, stays as long as what the pool itself stands in.
//!
//! **A trap in a job** ends the program as any other does, and the crash report is followed by the jobs that lay on the
//! thread, each with who made it. **The end**: `Pool.destroy` lets what runs finish, drops what waits for a worker and
//! says from where it came. A job that a running one waits for still runs, and a group that waits outside keeps its
//! workers until it is destroyed. `is_cancelled` tells a long job to stop.
//!
//! **What waits outside.** Workers of a C library often spin until the others arrive, which no schedule and no report
//! sees. `Pool.workers_outside` says how many of them one step may have, 1 in a simulation. A group made with
//! `waits_outside` gets as many workers as it has jobs or an error, and its jobs begin together, once all are spawned.
//!
//! What a developer sees: `context.live` lists the pool, each worker and each group with their numbers; `Pool.jobs`,
//! `Pool.workers` and `Pool.sites` give every unfinished job with what it waits for, what each worker does and has done,
//! and the time by the place that made the jobs; `Pool.write` puts all of it into words. A trace shows an arrow from
//! the span that made a job to the one that ran it. Times need a build that measures, R-259.
//!
//! In a simulation every step between the threads is the schedule's choice; it may refuse a worker, wake one early or
//! let one fall behind, and the number of workers and the order in which they look for jobs are drawn from the seed.
scope job(workers_max: u64 = 8) requires workers_max > 0;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const bits := scope "std/bits";
const build := scope "std/build";
const contexts := scope "std/context";
const convert := scope "std/convert";
const cpu := scope "std/cpu";
const current := scope "std/job/current";
const error := scope "std/error";
const hash := scope "std/hash";
const hot := scope "std/hot";
const io := scope "std/io";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const memory := scope "std/memory";
const meta := scope "std/meta";
const random := scope "std/random";
const raw := scope "std/os/raw";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";
const trace := scope "std/trace";

pub const is_cancelled := current.is_cancelled;

/// How many chunks one sweep is cut into at most, and so how many results `reduce` keeps on the stack.
pub const CHUNKS_MAX: u64 = 256;

/// How many jobs one may come after. For more, a job that does nothing comes after some of them each.
pub const AFTER_MAX: u64 = 8;

/// How many places that make jobs have their times kept.
pub const SITES_MAX: u64 = 256;

/// How long a thread waits for a job before the wait is logged. Each further line of one wait comes after twice as long.
pub const WAIT_REPORT_NANOSECONDS: u64 = 1000000000;

/// A ticket keeps the job's place in this many bits.
const PLACE_BITS: u32 = 16;
pub const JOBS_MAX: u32 = 65535;
/// Then how often the place was used, and above that which pool it is of, so a ticket shown to another one traps, but
/// for one pool in 4096.
const USE_BITS: u32 = 36;
const USE_MASK: u64 = (1 << USE_BITS) - 1;
const TAG_MASK: u64 = 4095;

const NONE: u32 = u32.maximum;

/// The low bits of `Pool.free_first` that hold a slot.
const FREE_BITS: u32 = 32;

/// The queue of every thread that is no worker. Worker `n` has queue `n`, from 1.
const INBOX: u64 = 0;
/// The queue of jobs that wait for each other outside.
const OUTSIDE: u64 = workers_max + 1;
const QUEUES: u64 = workers_max + 2;

/// Every so many jobs a worker takes the oldest of one priority from the inbox or its own queue, each in its turn, so that
/// jobs which make new ones starve nobody.
const OLDEST_FIRST_EVERY: u32 = 64;

/// How many jobs a search for a circle looks at, and where it notes the ones it has, a power of two.
const CHAIN_JOBS_MAX: u64 = 1024;
const CHAIN_PLACES: u64 = 2048;
const REPORT_STEPS_MAX: u64 = 16;
/// How many steps of a chain a waiting thread remembers.
const PATH_MAX: u64 = 256;
/// The slots of a pool in words of bits, which note where a thread sleeps.
const SLEEP_WORD_BITS: u64 = 64;
const SLEEP_WORDS: u64 = (1 << PLACE_BITS) / SLEEP_WORD_BITS;

// The states of a job, the low bits of its word. The rest is the generation of its slot, so that a ticket kept past
// the end matches nothing.
const FREE: u64 = 0;
const PENDING: u64 = 1;
const QUEUED: u64 = 2;
const RUNNING: u64 = 3;
const STATE_BITS: u32 = 2;
const STATE_MASK: u64 = 3;

// What is listed.

const POOL_UNFINISHED: u64 = 0;
const POOL_SUBMITTED: u64 = 1;
const POOL_DROPPED: u64 = 2;
const POOL_REFUSED: u64 = 3;
const POOL_SEATS: u64 = 4;
const POOL_WAITED: u64 = 5;

const POOL_ENDING: u64 = 1;

const POOL: live.Kind = .{
    name = "job pool",
    numbers = .{
        .{ name = "unfinished", measured_only = true },
        .{ name = "submitted", measured_only = true },
        .{ name = "dropped" },
        .{ name = "refused" },
        .{ name = "workers held by groups" },
        .{ name = "waited for jobs", unit = .nanoseconds },
    },
    states = .{ "open", "ending" },
};

const WORKER_RAN: u64 = 0;
const WORKER_STOLEN: u64 = 1;
const WORKER_BUSY: u64 = 2;
const WORKER_IDLE: u64 = 3;
const WORKER_QUEUED: u64 = 4;

const WORKER_LOOKS: u64 = 0;
const WORKER_RUNS: u64 = 1;
const WORKER_IDLES: u64 = 2;

const WORKER: live.Kind = .{
    name = "job worker",
    numbers = .{
        .{ name = "ran", measured_only = true },
        .{ name = "stolen", measured_only = true },
        .{ name = "busy", unit = .nanoseconds, measured_only = true },
        .{ name = "idle", unit = .nanoseconds },
        .{ name = "queued", measured_only = true },
    },
    states = .{ "looks for a job", "runs a job", "idle" },
    links = .{ "of", "on" },
};
const WORKER_OF: u64 = 0;
const WORKER_ON: u64 = 1;

const GROUP_JOBS: u64 = 0;
const GROUP_SPAWNED: u64 = 1;
const GROUP_SKIPPED: u64 = 2;

const GROUP_OPEN: u64 = 0;
const GROUP_WAITED: u64 = 1;

const GROUP: live.Kind = .{
    name = "job group",
    numbers = .{
        .{ name = "jobs", measured_only = true },
        .{ name = "spawned", measured_only = true },
        .{ name = "skipped" },
    },
    states = .{ "open", "waited for" },
    links = .{ "of", "waited for by" },
};
const GROUP_OF: u64 = 0;
const GROUP_WAITED_BY: u64 = 1;

// The jobs.

/// A job that was submitted. A copy is the same one, `.{}` is one that ended long ago, and one may be kept and asked for
/// after its job is gone.
pub const Ticket := struct {
    /// The pool, the use of the place, and the place, from the highest bit down.
    number: u64 = 0;
};

pub const Priority := enum u8 {
    /// Behind all others in the queue of the worker that takes it and in the one of the threads outside, but for some of
    /// every 64th looks.
    low;
    normal;
    high;
};
const PRIORITIES: u64 = 3;

pub const SubmitOptions := struct {
    /// It begins once all of these have ended.
    after: Slice(*Ticket) = .{};
    priority: Priority = .normal;
    /// It waits for other jobs or for its creator where nothing here sees it, as a C library's worker that spins. A
    /// simulated pool traps on the second such job that one thread has unfinished, which would never end there.
    waits_outside: b8 = false;
};

@align(64)
const Slot := struct {
    /// Generation and state. It turns to `QUEUED` and to `RUNNING` only under the lock of the job's queue, and to `FREE`
    /// under `guard`.
    word: atomic.Atomic(u64) = .{};
    /// How many of `after` have not ended, and one more until `submit` is through with them.
    pending: atomic.Atomic(u32) = .{};
    queue: atomic.Atomic(u32) = .{};
    /// Under the lock of its queue.
    previous: u32 = NONE;
    next: u32 = NONE;
    priority: Priority = .normal;
    /// Whether its group has yet to let it begin, which counts in `pending`.
    is_held: atomic.Atomic(b8) = .{};
    /// How many threads sleep until the job ends, on `ended`, which moves when they should look again.
    waiters: atomic.Atomic(u32) = .{};
    ended: atomic.Atomic(u32) = .{};
    /// The next free slot while this one is free. Only the pool's free list reads and writes it.
    free_next: atomic.Atomic(u32) = .{ value = NONE };
    /// How many groups that wait outside the running job has. Only its thread looks.
    groups: u32 = 0;
    /// The ticket the running job waits for now.
    waits_for: atomic.Atomic(u64) = .{};

    // What the thread that runs the job reads, behind the scheduling words above.
    run: fn(value: meta.Any) = nothing;
    value: ?meta.Any = .none;
    tracing: trace.Thread = .{};
    /// What the job's `context.random` is made of.
    random_key: u64 = 0;
    /// Guards the jobs that come after this one, and what a report reads.
    guard: thread.SpinLock = .{};
    /// The first edge to such a job: its place times `AFTER_MAX`, plus which of its `after` this one is.
    successors: u32 = NONE;
    after_count: atomic.Atomic(u32) = .{};

    // What only the edges between jobs and a report read.
    after: atomic.Atomic(u64)[AFTER_MAX] = .{};
    /// The edge behind each of this job's own, under the guard of the job that one starts from.
    edge_next: u32[AFTER_MAX] = .{};
    site: meta.Location = error.NOWHERE;
    creator: u32 = 0;
    parent: u64 = 0;
    waits_outside: b8 = false;
    submitted: u64 = 0;
    began: u64 = 0;
    runner: ?u32 = .none;
    runner_object: live.Object = .{};
};

const nothing := fn(_: meta.Any) {};

/// How many cells a count that every submitting thread adds to is spread over.
const STRIPES: u64 = 16;

/// One cell of `Stripes`, alone on its cache line.
@align(64)
const Stripe := struct {
    value: atomic.Atomic(u64) = .{};
};

/// A count that many threads add to, each to the cell of its own line, and that is read as the sum of them.
const Stripes := struct {
    cells: Stripe[STRIPES] = .{};
};

const Stripes.add := fn(stripes: *mut Stripes) {
    let place := convert.exact(u64, context.thread.index) % STRIPES;
    stripes.cells[place].value.add(1, .relaxed);
};

const Stripes.total := fn(stripes: *Stripes) -> u64 {
    let mut total: u64 = 0;
    for cell in &stripes.cells {
        total += cell.value.load(.relaxed);
    }
    return total;
};

@align(64)
const Queue := struct {
    lock: thread.SpinLock = .{};
    depth: atomic.Atomic(u32) = .{};
    /// How many of each priority, for a look without the lock.
    waiting: atomic.Atomic(u32)[PRIORITIES] = .{};
    first: u32[PRIORITIES] = .{ NONE, NONE, NONE };
    last: u32[PRIORITIES] = .{ NONE, NONE, NONE };
};

/// What one worker has done. Only it writes the numbers.
@align(64)
const Worker := struct {
    thread: ?thread.Thread = .none;
    object: live.Object = .{};
    ran: atomic.Atomic(u64) = .{};
    stolen: atomic.Atomic(u64) = .{};
    busy: atomic.Atomic(u64) = .{};
    idle: atomic.Atomic(u64) = .{};
    idle_since: atomic.Atomic(u64) = .{};
    runs: atomic.Atomic(u64) = .{};
    rounds: u32 = 0;
};

/// An arena for the jobs a thread that is no worker runs while it waits. It stands in itself.
const Helper := struct {
    child: *mut arena.Child;
    next: ?*mut Helper;
};

/// The jobs of one place in the program added up.
const SiteCount := struct {
    /// 0 while free.
    hash: atomic.Atomic(u64) = .{};
    is_named: atomic.Atomic(b8) = .{};
    site: meta.Location = error.NOWHERE;
    runs: atomic.Atomic(u64) = .{};
    busy: atomic.Atomic(u64) = .{};
    busy_longest: atomic.Atomic(u64) = .{};
    queued: atomic.Atomic(u64) = .{};
    queued_longest: atomic.Atomic(u64) = .{};
};

pub const PoolOptions := struct {
    name: String = "jobs";
    /// How many threads, `workers_max` at most. Without one, a thread for each core but the caller's, which helps while
    /// it waits.
    workers: ?u32 = .none;
    /// How many jobs may be unfinished at once.
    jobs_max: u32 = 4096;
    /// What the jobs see as `context`, made by `context.for_thread`. Without one it is that of the thread that makes the
    /// pool, never of the one that submits. An `allocator` named in it is for a pool of one worker.
    context: ?contexts.Context = .none;
    /// Lets each worker look for its jobs in a drawn order, so that a program which relies on one shows it.
    is_shuffled: b8 = build.mode == .test or build.mode == .fuzz;
};

/// The threads and their jobs. It stays where `create` put it.
@synchronizes
pub const Pool := struct {
    memory: *mut arena.Arena;
    name: String;
    site: meta.Location;
    is_shuffled: b8;
    slots: Slice(*mut Slot);
    /// In the highest bits of each ticket.
    tag: u64;
    /// What the jobs see.
    given: contexts.Context;
    object: live.Object = .{};
    /// 0 until all workers are started, so a worker that is early steals from none.
    workers_count: atomic.Atomic(u32) = .{};
    ending: atomic.Atomic(u32) = .{};
    /// How many workers groups that wait outside have to themselves, and how many of these no job of this pool made.
    seats: atomic.Atomic(u32) = .{};
    seats_of_threads: atomic.Atomic(u32) = .{};

    @align(64)
    helpers_lock: thread.SpinLock = .{};
    helpers: ?*mut Helper = .none;

    /// The first free slot below the low `FREE_BITS`, and above them how often the list changed, so that a pop which
    /// found a slot taken and put back meanwhile does not match.
    @align(64)
    free_first: atomic.Atomic(u64) = .{};
    unfinished: atomic.Atomic(u32) = .{};

    @align(64)
    submitted: Stripes = .{};
    @align(64)
    refused: atomic.Atomic(u64) = .{};
    /// Jobs that a waiting thread ran itself, and how long threads slept for jobs.
    helped: atomic.Atomic(u64) = .{};
    waited: atomic.Atomic(u64) = .{};
    /// How many workers are about to sleep or asleep, on `signal`, which moves when they should look again.
    @align(64)
    sleeping: atomic.Atomic(u32) = .{};
    signal: atomic.Atomic(u32) = .{};
    /// 1 while a worker was woken and has not looked yet. It passes the wake on if more waits than it takes, so a burst
    /// of jobs asks the system once and not once for each.
    waking: atomic.Atomic(u32) = .{};
    /// How many threads are about to sleep or asleep for the end of a job.
    blocked: atomic.Atomic(u32) = .{};
    /// A bit for each slot that a thread sleeps at or did, see `Pool.waiters_wake`.
    sleeping_slots: atomic.Atomic(u64)[SLEEP_WORDS] = .{};

    queues: Queue[QUEUES] = .{};
    workers: Worker[workers_max] = .{};
    sites: SiteCount[SITES_MAX] = .{};
    /// Every place that found no room in `sites`.
    sites_other: SiteCount = .{};
};

const now := fn() -> u64 {
    return convert.exact(u64, context.clock.elapsed().nanoseconds());
};

const duration := fn(nanoseconds: u64) -> time.Duration {
    return time.nanoseconds(convert.exact(s64, nanoseconds));
};

/// Starts the workers. Fails when there is no memory, or when the system gives not even one thread; with fewer than
/// asked for it goes on and says so. The pool stands in `context.allocator`, which must outlive it.
pub const Pool.create := fn(
    options: PoolOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(*mut Pool, error.Error)
requires options.jobs_max > 0 and options.jobs_max <= JOBS_MAX and options.workers.or(1) > 0
{
    let wanted := math.min(options.workers.or(workers_default()), convert.exact(u32, workers_max));
    let given := if let .some(asked) := options.context { asked } else { context.for_thread(.{}) };
    meta.check(
        given.thread.needs_allocator or wanted == 1,
        .assert,
        "the workers of a job pool are given one arena, which takes pushes from one thread alone",
    );
    let kept := context.allocator;
    let pool := kept.push_uninitialized(Pool, 1)!.start;
    let slots := kept.push_uninitialized(Slot, options.jobs_max)!;
    let name := options.name.copy(kept)!;
    let object := context.live.open(&POOL, name, site);
    let tag := object.index & TAG_MASK;
    *pool = .{ memory = kept, name, site, is_shuffled = options.is_shuffled, slots, tag, given, object };
    let word := ((tag << USE_BITS) | 1) << STATE_BITS;
    for index in 0 .. options.jobs_max {
        let free_next := if index + 1 < options.jobs_max { index + 1 } else { NONE };
        pool.slots[index] = .{ word = .{ value = word }, free_next = .{ value = free_next } };
    }
    context.live.capacity_set(object, POOL_UNFINISHED, options.jobs_max);
    let mut refusal: ?error.Error = .none;
    let mut count: u32 = 0;
    while count < wanted and refusal is .none limit iterations workers_max {
        if let .error(why) := pool.worker_start(count, site) {
            refusal = .some(why);
        } else {
            count += 1;
        }
    }
    pool.workers_count.store(count, .release);
    context.live.capacity_set(object, POOL_SEATS, count);
    if let .some(why) := refusal {
        context.live.failed(object, "a worker did not start");
        if count == 0 {
            context.live.close(object, site);
            return .error(why);
        }
        log.warn("a job pool has fewer workers than wanted", .{ pool = name, workers = count, wanted });
    }
    log.debug("job pool started", .{ pool = name, workers = count, jobs_max = options.jobs_max }, site);
    return pool;
};

/// In a simulation the machine's own number would not repeat with the seed.
const workers_default := fn() -> u32 {
    if context.threads.is_simulated {
        return context.random.range(1 ..= convert.exact(u32, workers_max));
    }
    return math.max(cpu.logical_count(), 2) - 1;
};

const Pool.worker_start := fn(pool: *mut Pool, index: u32, site: meta.Location) -> Result(void, error.Error) {
    let worker := &mut pool.workers[index];
    let queue := index + 1;
    let name := f"{pool.name} {queue}";
    worker.object = context.live.open(&WORKER, name, site);
    defer(.error) context.live.close(worker.object, site);
    context.live.link_set(worker.object, WORKER_OF, pool.object);
    let agent := context.hot.agent;
    worker.thread = .some(
        thread.start(
            .{ name, context = pool.given },
            fn[pool, queue, agent]() { pool.worker_run(queue, agent); },
            site,
        )!,
    );
};

/// Whether one thread runs at a time under a schedule, `sim.platform`. Jobs then never run side by side.
pub const Pool.is_simulated := fn(_: *Pool) -> b8 {
    return context.threads.is_simulated;
};

/// How many workers a C library may spread one step over when they wait for each other where nya does not see it: 1 in a
/// simulation, where such a wait never ends, otherwise `wanted`, up to the pool's workers and the calling thread.
pub const Pool.workers_outside := fn(pool: *Pool, wanted: u32) -> u32 {
    return if pool.is_simulated() { 1 } else { math.max(math.min(wanted, pool.count() + 1), 1) };
};

const Pool.count := fn(pool: *Pool) -> u32 {
    return pool.workers_count.load(.acquire);
};

/// Lets what runs finish and ends the workers. A job still waiting for one is dropped, but for those a running job
/// waits for, which that one runs itself, and those of its groups that wait outside, which keep their workers. No other
/// thread may use the pool from here on, and what such a thread made of it is destroyed.
#resource.Release
pub const Pool.destroy := fn(pool: *mut Pool, site: meta.Location = meta.caller()) {
    meta.check(context.job.pool != meta.address(pool), .assert, "a job ends the pool it runs in");
    // Before the workers are told: they stay for these, and would for good.
    meta.check(
        pool.seats_of_threads.load(.acquire) == 0,
        .memory,
        "a job pool ends before a group of its jobs was destroyed",
    );
    meta.check(pool.ending.exchange(1, .sequential) == 0, .memory, "a job pool was ended twice");
    context.live.state_set(pool.object, POOL_ENDING);
    pool.sleepers_wake();
    // A join hands the thread's arena to this one, so what the jobs left there stays as long as the pool's memory.
    with context.allocator = pool.memory {
        for worker in &mut pool.workers[..pool.count()] {
            if let .some(running) := worker.thread {
                running.join(site);
            }
            context.live.close(worker.object, site);
        }
    }
    while let .some(helper) := pool.helpers limit none {
        pool.helpers = helper.next;
        pool.memory.adopt(helper.child);
    }
    meta.check(pool.blocked.load(.acquire) == 0, .memory, "a job pool ended while a thread waited for one of its jobs");

    let dropped := pool.unfinished.load(.acquire);
    if dropped > 0 {
        context.live.set(pool.object, POOL_DROPPED, dropped);
        log.warn("a job pool ended with jobs that never ran", .{ pool = pool.name, dropped }, site);
        let mut left := REPORT_STEPS_MAX;
        for state in pool.jobs() {
            if left == 0 {
                break;
            }
            left -= 1;
            log.warn("a job never ran", .{ made_at = place_text(state.site), state = state.state });
        }
    }
    context.live.close(pool.object, site);
};

// Submitting.

/// Queues `run(value)` and returns at once: it never runs a job, waits for one or allocates. `value` stays where it is
/// until the job has ended, and the job sees all that was written before the call.
///
/// Traps when `jobs_max` jobs are unfinished, after telling which places made them.
pub const Pool.submit := fn(
    pool: *mut Pool,
    $run: fn(value: *mut $T),
    value: *mut T,
    options: SubmitOptions = .{},
    site: meta.Location = meta.caller(),
) -> Ticket {
    if let .some(ticket) := pool.submit_if_room(run, value, options, site) {
        return ticket;
    }
    pool.print();
    meta.trap(.assert, f"job pool {pool.name} has {pool.slots.count} unfinished jobs and takes no more");
};

/// As `submit`, but `.none` when `jobs_max` jobs are unfinished.
pub const Pool.submit_if_room := fn(
    pool: *mut Pool,
    $run: fn(value: *mut $T),
    value: *mut T,
    options: SubmitOptions = .{},
    site: meta.Location = meta.caller(),
) -> ?Ticket {
    return pool.put(
        fn(any) {
            let .some(typed) := meta.cast_mut(T, any) else {
                unreachable("a job's value keeps its type");
            };
            run(typed);
        },
        meta.any(value),
        pool.queue_here(),
        options,
        // One draw of the creator's, so what a job draws follows from who made it and not from who runs it.
        context.random.next(u64),
        site,
    );
};

const Pool.queue_here := fn(pool: *Pool) -> u32 {
    return if context.job.pool == meta.address(pool) { context.job.queue } else { convert.exact(u32, INBOX) };
};

/// A job for `OUTSIDE` is held until its group lets it begin.
const Pool.put := fn(
    pool: *mut Pool,
    run: fn(value: meta.Any),
    value: meta.Any,
    queue: u32,
    options: SubmitOptions,
    random_key: u64,
    site: meta.Location,
) -> ?Ticket
requires options.after.count <= AFTER_MAX
{
    if options.waits_outside and pool.is_simulated() {
        pool.outside_check(site);
    }
    for blocker in options.after {
        pool.ticket_check(blocker.number);
    }
    let .some(index) := pool.slot_take() else {
        pool.refused.add(1, .relaxed);
        context.live.add(pool.object, POOL_REFUSED);
        return .none;
    };
    let slot := &mut pool.slots[index];
    let generation := slot.word.load(.relaxed) >> STATE_BITS;
    let ticket: Ticket = .{ number = (generation << PLACE_BITS) | index };

    slot.run = run;
    slot.value = .some(value);
    slot.priority = options.priority;
    slot.tracing = context.tracing;
    slot.random_key = random_key;
    slot.groups = 0;
    slot.guard.acquire();
    slot.site = site;
    slot.creator = context.thread.index;
    slot.parent = pool.own();
    slot.waits_outside = options.waits_outside;
    slot.submitted = if live.IS_MEASURING { now() } else { 0 };
    slot.began = 0;
    slot.runner = .none;
    slot.runner_object = .{};
    slot.guard.release();
    slot.waits_for.store(0, .relaxed);
    slot.queue.store(queue, .relaxed);
    for place in 0 .. options.after.count {
        slot.after[place].store(options.after[place].number, .relaxed);
    }
    let after_count := convert.exact(u32, options.after.count);
    slot.after_count.store(after_count, .relaxed);
    let is_held := queue == OUTSIDE;
    slot.is_held.store(is_held, .relaxed);
    let more: u32 = if is_held { 2 } else { 1 };
    slot.pending.store(after_count + more, .relaxed);
    slot.word.store((generation << STATE_BITS) | PENDING, .sequential);
    pool.submitted.add();
    if live.IS_MEASURING {
        context.live.add(pool.object, POOL_SUBMITTED);
    }
    trace.flow_add(.flow_begin, "job", ticket.number);

    for place in 0 .. after_count {
        pool.edge_add(index, place, options.after[place].number);
    }
    // The one more, which kept the job from beginning while its edges were made.
    pool.pending_less(index);
    return .some(ticket);
};

/// Tells `blocker` that the job at `index` comes after it, or counts it as ended.
const Pool.edge_add := fn(pool: *mut Pool, index: u32, place: u32, blocker: u64) {
    let slot := &mut pool.slots[index];
    let before := &mut pool.slots[blocker & JOBS_MAX];
    // Under the guard the blocker cannot end between the look and the edge.
    before.guard.acquire();
    let is_open := pool.state_of(blocker) != FREE;
    if is_open {
        slot.edge_next[place] = before.successors;
        before.successors = index * convert.exact(u32, AFTER_MAX) + place;
    }
    before.guard.release();
    if not is_open {
        pool.pending_less(index);
    }
};

/// Whoever takes the last one queues the job.
const Pool.pending_less := fn(pool: *mut Pool, index: u32) {
    if pool.slots[index].pending.subtract(1, .acquire_release) == 1 {
        pool.enqueue(index);
    }
};

/// Takes the first slot off the free list, which no lock guards: the head changes by one compare and exchange.
const Pool.slot_take := fn(pool: *mut Pool) -> ?u32 {
    let mut head := pool.free_first.load(.acquire);
    let mut index: u32 = NONE;
    loop limit none {
        index = convert.truncate(u32, head);
        if index == NONE {
            return .none;
        }
        let next := pool.slots[index].free_next.load(.relaxed);
        switch pool.free_first.compare_exchange_weak(head, free_head_made(head, next), .acquire_release) {
            case .value(_): { break; };
            case .error(newer): { head = newer; };
        }
    }
    pool.unfinished.add(1, .relaxed);
    if live.IS_MEASURING {
        context.live.add(pool.object, POOL_UNFINISHED);
    }
    return .some(index);
};

const Pool.slot_return := fn(pool: *mut Pool, index: u32) {
    // Before the slot is free, or the number would run ahead of the slots there are.
    if live.IS_MEASURING {
        context.live.subtract(pool.object, POOL_UNFINISHED);
    }
    pool.unfinished.subtract(1, .release);
    let slot := &mut pool.slots[index];
    let mut head := pool.free_first.load(.relaxed);
    loop limit none {
        slot.free_next.store(convert.truncate(u32, head), .relaxed);
        switch pool.free_first.compare_exchange_weak(head, free_head_made(head, index), .acquire_release) {
            case .value(_): { break; };
            case .error(newer): { head = newer; };
        }
    }
};

/// The free list's head after `head` is replaced by one that points to `first`: the change count moves on, which a
/// pop that read the old head cannot match even where the same slot is its first again.
const free_head_made := fn(head: u64, first: u32) -> u64 {
    let changes: u32 = convert.truncate(u32, head >> FREE_BITS) +% 1;
    return (convert.exact(u64, changes) << FREE_BITS) | convert.exact(u64, first);
};

/// The state of a ticket's job, `FREE` once it has ended.
const Pool.state_of := fn(pool: *Pool, number: u64) -> u64 {
    if number == 0 {
        return FREE;
    }
    let word := pool.slots[number & JOBS_MAX].word.load(.sequential);
    return if word >> STATE_BITS == number >> PLACE_BITS { word & STATE_MASK } else { FREE };
};

const Pool.ticket_check := fn(pool: *Pool, number: u64) {
    let is_own := (number >> (PLACE_BITS + USE_BITS)) == pool.tag and (number & JOBS_MAX) < pool.slots.count;
    meta.check(number == 0 or is_own, .assert, "a ticket of one job pool is shown to another");
};

/// The innermost job of this pool on the calling thread, 0 for none. Jobs of another pool may lie on top of it.
const Pool.own := fn(pool: *Pool) -> u64 {
    let address := meta.address(pool);
    let mut at: ?*current.Current = .some(&context.job);
    while let .some(job) := at limit none {
        if job.pool == address and job.ticket != 0 {
            return job.ticket;
        }
        at = job.below;
    }
    return 0;
};

/// Under one schedule the second of two jobs that wait for each other outside never gets its turn.
const Pool.outside_check := fn(pool: *Pool, site: meta.Location) {
    for state in pool.jobs() {
        if state.waits_outside and state.creator == context.thread.index {
            let first := place_text(state.site);
            let second := place_text(site);
            meta.trap(
                .assert,
                f"the jobs of {first} and {second} wait for each other outside, which a simulation cannot run: take as many as Pool.workers_outside says",
            );
        }
    }
};

// The queues.

const Pool.enqueue := fn(pool: *mut Pool, index: u32) {
    let slot := &mut pool.slots[index];
    let at := slot.queue.load(.relaxed);
    let queue := &mut pool.queues[at];
    let priority := meta.enum_value(slot.priority);
    queue.lock.acquire();
    slot.next = NONE;
    slot.previous = queue.last[priority];
    if slot.previous == NONE {
        queue.first[priority] = index;
    } else {
        pool.slots[slot.previous].next = index;
    }
    queue.last[priority] = index;
    slot.word.store((slot.word.load(.relaxed) & ~STATE_MASK) | QUEUED, .release);
    queue.waiting[priority].add(1, .relaxed);
    let depth := queue.depth.add(1, .sequential) + 1;
    queue.lock.release();
    if live.IS_MEASURING {
        pool.depth_show(at, depth);
    }

    pool.notify();
};

/// Wakes one worker, if one sleeps and none is on its way. The depth is written before this look, and a worker that goes
/// to sleep looks at the depth after it counted itself, so one of the two sees the other.
const Pool.notify := fn(pool: *mut Pool) {
    if pool.sleeping.load(.sequential) > 0 and pool.waking.exchange(1, .sequential) == 0 {
        pool.signal.add(1, .sequential);
        context.threads.wake(&pool.signal, 1);
    }
};

/// Whoever queued a job while this worker was on its way woke nobody.
const Pool.wake_pass_on := fn(pool: *mut Pool) {
    for queue in &pool.queues {
        if queue.depth.load(.sequential) > 0 {
            pool.notify();
            return;
        }
    }
};

const Pool.sleepers_wake := fn(pool: *mut Pool) {
    pool.signal.add(1, .sequential);
    context.threads.wake(&pool.signal, u32.maximum);
};

/// Threads asleep for the end of a job take a group's jobs that wait outside too, since every worker may be one of them.
/// It looks at the slots that a thread slept at, `sleeping_slots`, and not at each slot of the pool, and so is asked once
/// for a whole group.
const Pool.waiters_wake := fn(pool: *mut Pool) {
    if pool.blocked.load(.sequential) == 0 {
        return;
    }
    let words := (pool.slots.count + SLEEP_WORD_BITS - 1) / SLEEP_WORD_BITS;
    for word_place in 0 .. words {
        let mut marked := pool.sleeping_slots[word_place].load(.sequential);
        while marked != 0 limit iterations SLEEP_WORD_BITS {
            let bit := bits.trailing_zeros(marked);
            marked = marked & (marked -% 1);
            pool.sleeping_wake(word_place * SLEEP_WORD_BITS + bit);
        }
    }
};

/// Wakes the sleepers at one slot. A slot where none sleeps is forgotten, and put back where one came meanwhile: its
/// `waiters` is counted before the mark is made, so one of the two looks finds the other.
const Pool.sleeping_wake := fn(pool: *mut Pool, place: u64) {
    let slot := &mut pool.slots[place];
    if slot.waiters.load(.sequential) > 0 {
        slot.waiters_wake();
        return;
    }
    let word := &mut pool.sleeping_slots[place / SLEEP_WORD_BITS];
    let bit: u64 = 1 << convert.exact(u32, place % SLEEP_WORD_BITS);
    _ = word.and(~bit, .sequential);
    if slot.waiters.load(.sequential) > 0 {
        _ = word.or(bit, .sequential);
        slot.waiters_wake();
    }
};

/// Notes that a thread sleeps or is about to at this slot, behind the count of `waiters`.
const Pool.sleeping_mark := fn(pool: *mut Pool, place: u64) {
    let word := &mut pool.sleeping_slots[place / SLEEP_WORD_BITS];
    let bit: u64 = 1 << convert.exact(u32, place % SLEEP_WORD_BITS);
    if (word.load(.sequential) & bit) == 0 {
        _ = word.or(bit, .sequential);
    }
};

const Slot.waiters_wake := fn(slot: *mut Slot) {
    if slot.waiters.load(.sequential) > 0 {
        slot.ended.add(1, .sequential);
        context.threads.wake(&slot.ended, u32.maximum);
    }
};

const Pool.depth_show := fn(pool: *Pool, queue: u64, depth: u32) {
    if queue > INBOX and queue < OUTSIDE {
        context.live.set(pool.workers[queue - 1].object, WORKER_QUEUED, depth);
    }
};

/// Takes a queued job out and marks it running, under the lock of its queue.
const Pool.unlink := fn(pool: *mut Pool, queue: *mut Queue, index: u32) {
    let slot := &mut pool.slots[index];
    let priority := meta.enum_value(slot.priority);
    if slot.previous == NONE {
        queue.first[priority] = slot.next;
    } else {
        pool.slots[slot.previous].next = slot.next;
    }
    if slot.next == NONE {
        queue.last[priority] = slot.previous;
    } else {
        pool.slots[slot.next].previous = slot.previous;
    }
    queue.waiting[priority].subtract(1, .relaxed);
    queue.depth.subtract(1, .sequential);
    slot.word.store((slot.word.load(.relaxed) & ~STATE_MASK) | RUNNING, .release);
};

/// The last or the first job of one priority put into a queue.
const Pool.take_from := fn(pool: *mut Pool, at: u64, priority: u64, is_newest: b8) -> ?u32 {
    let queue := &mut pool.queues[at];
    if queue.waiting[priority].load(.relaxed) == 0 {
        return .none;
    }
    queue.lock.acquire();
    defer queue.lock.release();
    let found := if is_newest { queue.last[priority] } else { queue.first[priority] };
    if found == NONE {
        return .none;
    }
    pool.unlink(queue, found);
    if live.IS_MEASURING {
        pool.depth_show(at, queue.depth.load(.relaxed));
    }
    return .some(found);
};

/// The first job of the highest priority in one queue.
const Pool.take_first := fn(pool: *mut Pool, at: u64) -> ?u32 {
    for below in 1 ..= PRIORITIES {
        if let .some(found) := pool.take_from(at, PRIORITIES - below, false) {
            return .some(found);
        }
    }
    return .none;
};

/// Takes this very job, if nobody has yet.
const Pool.claim := fn(pool: *mut Pool, number: u64) -> b8 {
    let slot := &pool.slots[number & JOBS_MAX];
    let wanted := ((number >> PLACE_BITS) << STATE_BITS) | QUEUED;
    if slot.word.load(.acquire) != wanted {
        return false;
    }
    let queue := &mut pool.queues[slot.queue.load(.relaxed)];
    queue.lock.acquire();
    defer queue.lock.release();
    // By now it may be a later job in another queue. The word changes only under the lock of the job's own.
    if slot.word.load(.acquire) != wanted {
        return false;
    }
    pool.unlink(queue, convert.exact(u32, number & JOBS_MAX));
    return true;
};

/// The next job for worker `own`: those that wait outside first, since others already hold a worker for them; then by
/// priority its own newest, whose data is still near, and the oldest of the inbox; then the oldest of another worker.
const Pool.take := fn(pool: *mut Pool, own: u64, is_ending: b8) -> ?u32 {
    if let .some(found) := pool.take_first(OUTSIDE) {
        return .some(found);
    }
    if is_ending {
        return .none;
    }
    let worker := &mut pool.workers[own - 1];
    worker.rounds = worker.rounds +% 1;
    if worker.rounds % OLDEST_FIRST_EVERY == 0 {
        // Each queue and each priority has its turn, or two jobs that make themselves anew would hide a third.
        let turn: u64 = worker.rounds / OLDEST_FIRST_EVERY;
        let places: u64[2] = if turn % 2 == 0 { .{ own, INBOX } } else { .{ INBOX, own } };
        for at in places {
            for step in 0 .. PRIORITIES {
                if let .some(found) := pool.take_from(at, (turn / 2 + step) % PRIORITIES, false) {
                    return .some(found);
                }
            }
        }
    }
    let is_drawn := pool.is_shuffled and context.random.below(u32.(2)) == 0;
    let order: u64[2] = if is_drawn { .{ INBOX, own } } else { .{ own, INBOX } };
    for below in 1 ..= PRIORITIES {
        for at in order {
            if let .some(found) := pool.take_from(at, PRIORITIES - below, at == own and not is_drawn) {
                return .some(found);
            }
        }
    }
    let count: u64 = pool.count();
    if count == 0 {
        return .none;
    }
    let first := if pool.is_shuffled { context.random.below(count) } else { own };
    for step in 0 .. count {
        let other := (first + step) % count + 1;
        if other == own {
            continue;
        }
        if let .some(found) := pool.take_first(other) {
            worker.stolen.add(1, .relaxed);
            if live.IS_MEASURING {
                context.live.add(worker.object, WORKER_STOLEN);
            }
            return .some(found);
        }
    }
    return .none;
};

// The workers.

const Pool.worker_run := fn(pool: *mut Pool, own: u32, agent: ?*mut hot.Agent) {
    let worker := &mut pool.workers[own - 1];
    context.job = .{
        pool = meta.address(pool),
        queue = own,
        memory = .some(context.allocator),
        ending = .some(&pool.ending),
    };
    context.live.link_set(worker.object, WORKER_ON, thread.object());
    if let .some(patched) := agent {
        hot.thread_begin(patched);
    }
    let mut is_woken := false;
    loop limit none {
        let is_ending := pool.ending.load(.sequential) != 0;
        // A group that waits outside was promised its workers. Whoever takes seats looks at `ending` behind them, so either
        // it is refused or this look finds them.
        if is_ending and pool.seats.load(.sequential) == 0 {
            break;
        }
        hot.worker_point();
        if let .some(index) := pool.take(own, is_ending) {
            if is_woken {
                is_woken = false;
                pool.wake_pass_on();
            }
            if live.IS_MEASURING {
                context.live.state_set(worker.object, WORKER_RUNS);
            }
            let began := if live.IS_MEASURING { now() } else { 0 };
            pool.run(index);
            worker.ran.add(1, .relaxed);
            if live.IS_MEASURING {
                let busy := math.subtract_saturate(now(), began);
                worker.busy.add(busy, .relaxed);
                context.live.add(worker.object, WORKER_BUSY, busy);
                context.live.add(worker.object, WORKER_RAN);
                context.live.state_set(worker.object, WORKER_LOOKS);
            }
        } else {
            pool.idle(worker);
            is_woken = true;
        }
    }
    if agent is .some(_) {
        hot.thread_end();
    }
};

/// Sleeps until a job is queued or the pool ends.
const Pool.idle := fn(pool: *mut Pool, worker: *mut Worker) {
    pool.sleeping.add(1, .sequential);
    let seen := pool.signal.load(.sequential);
    // Behind the look at `signal`: a wake from before it is taken as heard, and one from after it moves the signal.
    pool.waking.store(0, .sequential);
    // Everything is looked at once more, behind the count: a job queued before it was seen by nobody.
    let is_ending := pool.ending.load(.sequential) != 0;
    let mut has_work := is_ending and pool.seats.load(.sequential) == 0;
    let first := if is_ending { OUTSIDE } else { INBOX };
    for queue in &pool.queues[first..] {
        has_work = has_work or queue.depth.load(.sequential) > 0;
    }
    if not has_work {
        let since := now();
        worker.idle_since.store(since, .relaxed);
        context.live.state_set(worker.object, WORKER_IDLES);
        thread.waiting_for(
            pool.object,
            fn[pool, seen]() { hot.still(fn[pool, seen]() { context.threads.wait(&pool.signal, seen, .none); }); },
        );
        let idle := math.subtract_saturate(now(), since);
        worker.idle_since.store(0, .relaxed);
        worker.idle.add(idle, .relaxed);
        context.live.add(worker.object, WORKER_IDLE, idle);
        context.live.state_set(worker.object, WORKER_LOOKS);
    }
    pool.sleeping.subtract(1, .sequential);
    pool.waking.store(0, .sequential);
};

const FIELDS: u64 = meta.fields(contexts.Context).count;

/// Whether a field of the context is a way to the world that the pool hands on: an effect table, the logger, a registry.
/// An arena belongs to one thread, and so does every field that is a value, `context.state` and those of libraries among
/// them. Other threads may hold pointers into such a value, so it is never written over.
const is_handed_on := fn(T: type) -> b8 {
    return meta.kind(T) is .pointer and T != *mut arena.Arena;
};

/// Runs `body` with every such field as `given` has it.
const under := fn($index: u64, _: *contexts.Context, $body: fn())
requires index == FIELDS
{
    body();
};

const under := fn($index: u64, given: *contexts.Context, $body: fn())
requires index < FIELDS
{
    const FIELD := meta.fields(contexts.Context)[index];
    if is_handed_on(FIELD.type) {
        let place := meta.field_pointer(&mut context, FIELD);
        let earlier := *place;
        *place = meta.field_get(*given, FIELD);
        under(index + 1, given, body);
        *place = earlier;
    } else {
        under(index + 1, given, body);
    }
};

/// Runs `body` as a worker of the pool would: with the pool's tables, and an arena no other thread pushes into.
const Pool.inside := fn(pool: *mut Pool, $body: fn()) {
    let is_inside := context.job.pool == meta.address(pool);
    if is_inside and let .some(own) := context.job.memory {
        with context.allocator = own {
            under(0, &pool.given, body);
        }
        return;
    }
    if context.job.lent_pool == meta.address(pool) and let .some(own) := context.job.lent {
        with context.allocator = own {
            under(0, &pool.given, body);
        }
        return;
    }
    let helper := pool.helper_take();
    let lent := &mut helper.child.memory;
    if is_inside {
        // For the jobs that this one's waits run.
        context.job.memory = .some(lent);
    }
    with context.allocator = lent {
        under(0, &pool.given, body);
    }
    if is_inside {
        context.job.memory = .none;
    }
    pool.helper_return(helper);
};

/// An arena for the jobs that a thread which is no worker runs, its own until `helper_return`.
const Pool.helper_take := fn(pool: *mut Pool) -> *mut Helper {
    pool.helpers_lock.acquire();
    let found := pool.helpers;
    if let .some(helper) := found {
        pool.helpers = helper.next;
    }
    pool.helpers_lock.release();
    if let .some(helper) := found {
        return helper;
    }
    // The first time so many threads help at once. A child takes nothing from the pool's own arena.
    let made := pool.memory.child();
    if let .value(child) := made and let .value(place) := child.memory.push_uninitialized(Helper, 1) {
        *place.start = .{ child, next = .none };
        return place.start;
    }
    meta.trap(.memory, f"no memory for the jobs that a waiting thread runs for job pool {pool.name}");
};

const Pool.helper_return := fn(pool: *mut Pool, helper: *mut Helper) {
    pool.helpers_lock.acquire();
    helper.next = pool.helpers;
    pool.helpers = .some(helper);
    pool.helpers_lock.release();
};

/// For a thread that is in no job of the pool, the helper its waits run their jobs in, taken once for the outermost wait
/// and not for each job. `.none` where the thread is in a job of the pool, which has an arena of its own, or holds one
/// already.
const Pool.helper_hold := fn(pool: *mut Pool) -> ?*mut Helper {
    let address := meta.address(pool);
    if context.job.pool == address or context.job.lent_pool == address {
        return .none;
    }
    let helper := pool.helper_take();
    context.job.lent_pool = address;
    context.job.lent = .some(&mut helper.child.memory);
    return .some(helper);
};

const Pool.helper_release := fn(pool: *mut Pool, held: ?*mut Helper) {
    let .some(helper) := held else {
        return;
    };
    context.job.lent_pool = 0;
    context.job.lent = .none;
    pool.helper_return(helper);
};

/// Runs a job that this thread took, on top of whatever it is in.
const Pool.run := fn(pool: *mut Pool, index: u32) {
    let slot := &mut pool.slots[index];
    let generation := slot.word.load(.relaxed) >> STATE_BITS;
    let number := (generation << PLACE_BITS) | index;
    let before := context.job;
    let is_inside := before.pool == meta.address(pool);
    // What a thread that waits for the pool and is in none of its jobs holds for them.
    let lent_here: ?*mut arena.Arena = if before.lent_pool == meta.address(pool) { before.lent } else { .none };
    let began := if live.IS_MEASURING { now() } else { 0 };
    slot.guard.acquire();
    slot.runner = .some(context.thread.index);
    slot.runner_object = thread.object();
    slot.began = began;
    let (site, submitted) := (slot.site, slot.submitted);
    slot.guard.release();
    if is_inside and before.queue > 0 {
        pool.workers[before.queue - 1].runs.store(number, .relaxed);
    }

    context.job = .{
        pool = meta.address(pool),
        queue = if is_inside { before.queue } else { 0 },
        ticket = number,
        below = if before.ticket != 0 { .some(&before) } else { .none },
        depth = before.depth + 1,
        memory = if is_inside { before.memory } else { lent_here },
        lent_pool = before.lent_pool,
        lent = before.lent,
        print = .some(job_print),
        ending = .some(&pool.ending),
    };
    if is_inside and before.ticket == 0 {
        // A worker between two jobs stands in the pool's context already.
        slot.body_run(number);
    } else {
        pool.inside(fn[slot, number]() { slot.body_run(number); });
    }
    context.job = before;
    meta.check(slot.groups == 0, .memory, "a job ended before a group it made was destroyed");

    if is_inside and before.queue > 0 {
        pool.workers[before.queue - 1].runs.store(before.ticket, .relaxed);
    }
    if live.IS_MEASURING {
        let ended := now();
        pool.site_add(site, math.subtract_saturate(ended, began), math.subtract_saturate(began, submitted));
    }
    pool.finish(index, generation);
};

const Slot.body_run := fn(slot: *mut Slot, number: u64) {
    let .some(value) := slot.value else {
        unreachable("a queued job has its value");
    };
    let mark := context.temporary.scope_begin();
    @trace("job.run") {
        trace.flow_add(.flow_end, "job", number);
        with context.tracing = slot.tracing {
            with context.random = random.create(.{ seed = slot.random_key, name = "job" }) {
                slot.run(value);
            }
        }
    }
    context.temporary.scope_end(mark);
};

/// The next use of a slot, under the same pool's tag.
const generation_next := fn(generation: u64) -> u64 {
    return (generation & ~USE_MASK) | math.max((generation + 1) & USE_MASK, 1);
};

const Pool.finish := fn(pool: *mut Pool, index: u32, generation: u64) {
    let slot := &mut pool.slots[index];
    slot.value = .none;
    slot.guard.acquire();
    let mut edge := slot.successors;
    slot.successors = NONE;
    slot.word.store((generation_next(generation) << STATE_BITS) | FREE, .sequential);
    slot.guard.release();
    while edge != NONE limit iterations pool.slots.count * AFTER_MAX {
        let after := edge / convert.exact(u32, AFTER_MAX);
        // Read first: once it is let go, that job may run, end and be another.
        edge = pool.slots[after].edge_next[edge % convert.exact(u32, AFTER_MAX)];
        pool.pending_less(after);
    }
    slot.waiters_wake();
    pool.slot_return(index);
};

// Waiting.

pub const Pool.is_done := fn(pool: *Pool, ticket: Ticket) -> b8 {
    pool.ticket_check(ticket.number);
    return pool.state_of(ticket.number) == FREE;
};

/// Returns once the job has ended, and sees all it wrote. In any order, any number of times, from any thread, a job of
/// the pool among them, which must not wait for itself in a circle: that traps, as the header says. A job of a group that
/// waits outside waits for none.
pub const Pool.wait := fn(pool: *mut Pool, ticket: Ticket, site: meta.Location = meta.caller()) {
    let own := pool.own();
    pool.wait_check(own);
    if pool.is_done(ticket) {
        return;
    }
    let held := pool.helper_hold();
    defer pool.helper_release(held);
    let mut earlier: u64 = 0;
    if own != 0 {
        let slot := &pool.slots[own & JOBS_MAX];
        earlier = slot.waits_for.exchange(ticket.number, .sequential);
        // The last job of a circle to write whom it waits for finds the others written.
        if pool.leads_to(ticket.number, own) {
            pool.circle_trap(own, site);
        }
    }
    let mut path: u64[PATH_MAX] = meta.unwritten(u64[PATH_MAX]);
    let mut waiting: Waiting = .{ site, path = path[..] };
    waiting.path[0] = ticket.number;
    while pool.state_of(ticket.number) != FREE limit none {
        pool.advance(&mut waiting);
    }
    if own != 0 {
        pool.slots[own & JOBS_MAX].waits_for.store(earlier, .sequential);
    }
};

/// A job of a group that waits outside may lie on top of any other, so what it waits for could lie below it.
const Pool.wait_check := fn(pool: *Pool, own: u64) {
    meta.check(
        own == 0 or pool.slots[own & JOBS_MAX].queue.load(.relaxed) != OUTSIDE,
        .assert,
        "a job of a group that waits outside waits for one of the pool",
    );
};

const Waiting := struct {
    site: meta.Location;
    slept: u64 = 0;
    report_after: u64 = WAIT_REPORT_NANOSECONDS;
    /// The job waited for, then one it comes after, and so on, so that the end of a long chain is not sought anew after
    /// each link. Only the first `count` are read, so it is made without being written, as a local of `Pool.wait`.
    path: Slice(*mut u64);
    count: u64 = 1;
};

/// Goes down from the job waited for to one that is held or not pending, or that ended meanwhile.
const Pool.descend := fn(pool: *mut Pool, waiting: *mut Waiting) -> u64 {
    while waiting.count > 1 and pool.state_of(waiting.path[waiting.count - 1]) == FREE limit iterations PATH_MAX {
        waiting.count -= 1;
    }
    loop limit none {
        let target := waiting.path[waiting.count - 1];
        if pool.state_of(target) != PENDING {
            return target;
        }
        if let .some(blocker) := pool.blocker_best(target) {
            if waiting.count == PATH_MAX {
                // Of a chain that long the upper half is found again when it is its turn.
                memory.move(waiting.path[..], PATH_MAX / 2 .. PATH_MAX, 1);
                waiting.count = PATH_MAX / 2 + 1;
            }
            waiting.path[waiting.count] = blocker;
            waiting.count += 1;
            continue;
        }
        // Its last blocker has ended and that thread is about to queue it, or its group is about to let it begin.
        let slot := &pool.slots[target & JOBS_MAX];
        if slot.is_held.load(.sequential) and pool.state_of(target) == PENDING {
            slot.guard.acquire();
            let creator := slot.creator;
            slot.guard.release();
            meta.check(
                creator != context.thread.index,
                .assert,
                "a thread waits for a job of a group that waits outside before all of them are spawned; ask Group.wait",
            );
            return target;
        }
        thread.yield();
    }
};

/// One step towards the end of a job: runs it, or what it comes after, or sleeps until whoever runs that is done. All
/// that comes to lie on top of the caller's job is what that one waits for, so nothing lies on what it needs itself.
const Pool.advance := fn(pool: *mut Pool, waiting: *mut Waiting) {
    let target := pool.descend(waiting);
    if pool.claim(target) {
        pool.helped.add(1, .relaxed);
        pool.run(convert.exact(u32, target & JOBS_MAX));
        return;
    }

    let slot := &mut pool.slots[target & JOBS_MAX];
    pool.blocked.add(1, .sequential);
    slot.waiters.add(1, .sequential);
    pool.sleeping_mark(target & JOBS_MAX);
    let seen := slot.ended.load(.sequential);
    let mut taken: ?u32 = .none;
    // Looked at behind the count, as whoever ends the job looks at the count behind its end.
    let is_held := slot.is_held.load(.sequential) and pool.state_of(target) == PENDING;
    if is_held or pool.state_of(target) == RUNNING {
        if pool.queues[OUTSIDE].depth.load(.sequential) > 0 {
            // It waits for nothing in the pool, so it may lie on top of anything.
            taken = pool.take_first(OUTSIDE);
        } else {
            pool.sleep(slot, seen, waiting);
        }
    }
    slot.waiters.subtract(1, .sequential);
    pool.blocked.subtract(1, .sequential);
    if let .some(index) := taken {
        pool.run(index);
    } else if waiting.slept >= waiting.report_after {
        pool.wait_report(waiting);
        waiting.report_after = math.multiply_saturate(waiting.report_after, 2);
    }
};

const Pool.sleep := fn(pool: *mut Pool, slot: *Slot, seen: u32, waiting: *mut Waiting) {
    slot.guard.acquire();
    let runner := slot.runner_object;
    slot.guard.release();
    let since := now();
    let left := math.subtract_saturate(waiting.report_after, waiting.slept);
    @trace("job.wait") {
        thread.waiting_for(
            runner,
            fn[slot, seen, left]() { context.threads.wait(&slot.ended, seen, .some(left)); },
            waiting.site,
        );
    }
    let slept := math.subtract_saturate(now(), since);
    waiting.slept += slept;
    pool.waited.add(slept, .relaxed);
    context.live.add(pool.object, POOL_WAITED, slept);
};

/// A job a pending one still comes after: one this thread can run, else one that is pending itself, else one that runs.
/// `.none` when all have ended, or when it is no longer pending.
const Pool.blocker_best := fn(pool: *Pool, number: u64) -> ?u64 {
    let slot := &pool.slots[number & JOBS_MAX];
    let mut best: ?u64 = .none;
    let mut best_state := RUNNING;
    for place in 0 .. slot.after_count.load(.relaxed) {
        let blocker := slot.after[place].load(.relaxed);
        let state := pool.state_of(blocker);
        if state == FREE {
            continue;
        }
        if best is .none or state == QUEUED or (state == PENDING and best_state == RUNNING) {
            best = .some(blocker);
            best_state = state;
        }
        if state == QUEUED {
            break;
        }
    }
    // Read again, so that what was read is this job's and not a later one's in its place.
    return if pool.state_of(number) == PENDING { best } else { .none };
};

/// The job that has yet to spawn the rest of a group that waits outside, before which this one of them does not begin.
/// `.none` where a thread in no job does.
const Pool.held_by := fn(pool: *Pool, number: u64) -> ?u64 {
    let slot := &pool.slots[number & JOBS_MAX];
    if not slot.is_held.load(.sequential) {
        return .none;
    }
    slot.guard.acquire();
    let creator := slot.parent;
    slot.guard.release();
    return if creator != 0 and pool.state_of(number) == PENDING { .some(creator) } else { .none };
};

/// The jobs a search for a circle has found, each once.
const Chain := struct {
    jobs: u64[CHAIN_JOBS_MAX] = meta.unwritten(u64[CHAIN_JOBS_MAX]);
    count: u64 = 0;
    /// By the ticket's bits: where it stands in `jobs`, from 1.
    places: u16[CHAIN_PLACES] = .{};
};

const Chain.add := fn(chain: *mut Chain, number: u64) {
    if chain.count == CHAIN_JOBS_MAX {
        return;
    }
    // Slots differ in their low bits. Half of the places stay free, so the search ends.
    let mut place := number % CHAIN_PLACES;
    while chain.places[place] != 0 limit iterations CHAIN_PLACES {
        if chain.jobs[chain.places[place] - 1] == number {
            return;
        }
        place = (place + 1) % CHAIN_PLACES;
    }
    chain.jobs[chain.count] = number;
    chain.count += 1;
    chain.places[place] = convert.exact(u16, chain.count);
};

/// Whether the job waits, over any number of others, for `sought`, as far as a chain holds. One look is enough: a wait
/// ends only with the job waited for, so as long as `sought` runs, every step on the way to it still stands when the
/// next one is read.
const Pool.leads_to := fn(pool: *Pool, number: u64, sought: u64) -> b8 {
    let slot := &pool.slots[number & JOBS_MAX];
    let state := pool.state_of(number);
    if number != sought and (state == QUEUED or (state == RUNNING and slot.waits_for.load(.sequential) == 0)) {
        return false;
    }
    let mut chain: Chain = .{};
    chain.add(number);
    let mut next: u64 = 0;
    while next < chain.count limit iterations CHAIN_JOBS_MAX {
        let at := chain.jobs[next];
        next += 1;
        if at == sought {
            return true;
        }
        let job := &pool.slots[at & JOBS_MAX];
        // Each word is read before the state is looked at once more, so that it is this job's.
        switch pool.state_of(at) {
            case RUNNING: {
                let awaited := job.waits_for.load(.sequential);
                if awaited != 0 and pool.state_of(at) == RUNNING {
                    chain.add(awaited);
                }
            };
            case PENDING: {
                for place in 0 .. job.after_count.load(.relaxed) {
                    let blocker := job.after[place].load(.relaxed);
                    if pool.state_of(at) == PENDING and pool.state_of(blocker) != FREE {
                        chain.add(blocker);
                    }
                }
                if let .some(creator) := pool.held_by(at) {
                    chain.add(creator);
                }
            };
            case _: {};
        }
    }
    return false;
};

/// What a job waits for now, the first of several.
const Pool.next_awaited := fn(pool: *Pool, number: u64) -> ?u64 {
    return switch pool.state_of(number) {
        case RUNNING: {
            let next := pool.slots[number & JOBS_MAX].waits_for.load(.sequential);
            if next != 0 { .some(next) } else { .none }
        };
        case PENDING: {
            let blocker := pool.blocker_best(number);
            if blocker is .some(_) { blocker } else { pool.held_by(number) }
        };
        case _: { .none };
    };
};

/// Says who waits, for which job, on which thread that runs, and what that one waits for in turn.
const Pool.wait_report := fn(pool: *Pool, waiting: *Waiting) {
    log.warn(
        "a thread waits long for a job",
        .{
            pool = pool.name,
            thread = context.thread.name,
            waited = duration(waiting.slept),
            place = place_text(waiting.site),
        },
    );
    let mut next: ?u64 = .some(waiting.path[0]);
    for _ in 0 .. REPORT_STEPS_MAX {
        let .some(at) := next else {
            return;
        };
        let .some(state) := pool.job_read(.{ number = at }) else {
            return;
        };
        log.warn(
            "  for a job",
            .{
                made_at = place_text(state.site),
                state = state.state,
                on = runner_name(&state),
                age = state.age,
                running = state.running,
            },
        );
        next = pool.next_awaited(at);
    }
};

const Pool.circle_trap := fn(pool: *Pool, own: u64, site: meta.Location) -> noreturn {
    io.eprintln(f"deadlock: jobs of pool {pool.name} wait for one another, the last wait at {place_text(site)}");
    let mut at := own;
    for _ in 0 .. REPORT_STEPS_MAX {
        if let .some(state) := pool.job_read(.{ number = at }) {
            io.eprintln(f"  {state}");
        }
        let .some(next) := pool.next_awaited(at) else {
            break;
        };
        at = next;
        if at == own {
            break;
        }
    }
    meta.trap(.assert, "deadlock");
};

const place_text := fn(site: meta.Location) -> String {
    return f"{site.file}:{site.line}";
};

/// The thread that runs the job, by its name.
const runner_name := fn(state: *JobState) -> String {
    if let .some(found) := context.live.read(state.runner_object) {
        return f"{found.name()}, {found.state_name()}";
    }
    return if let .some(index) := state.runner { f"thread {index}" } else { "nobody" };
};

// Sweeps.

/// A run of indices, `first` to before `end`. Which ones chunk `index` has depends on the count and the grain alone.
pub const Chunk := struct {
    index: u64;
    first: u64;
    end: u64;
};

/// The grain of a sweep that names none.
pub const GRAIN: u64 = 64;

pub const SweepOptions := struct {
    /// How many indices make a chunk worth handing out, about 10 microseconds of work.
    grain: u64 = GRAIN;
    priority: Priority = .normal;
};

@synchronizes
const Sweep := struct {
    next: atomic.Atomic(u64) = .{};
    chunks: u64;
    size: u64;
    count: u64;
    body: fn(chunk: Chunk);
    random: random.Generator;
};

/// Takes chunks until none is left. Which thread gets which differs from run to run, and nothing depends on it.
const sweep_work := fn(sweep: *mut Sweep) {
    loop limit iterations sweep.chunks + 1 {
        let index := sweep.next.add(1, .relaxed);
        if index >= sweep.chunks {
            return;
        }
        let first := index * sweep.size;
        let mark := context.temporary.scope_begin();
        with context.random = sweep.random.child(index) {
            sweep.body(.{ index, first, end = first + math.min(sweep.size, sweep.count - first) });
        }
        context.temporary.scope_end(mark);
    }
};

const sweep_work_any := fn(value: meta.Any) {
    let .some(sweep) := meta.cast_mut(Sweep, value) else {
        unreachable("a job's value keeps its type");
    };
    sweep_work(sweep);
};

const chunk_size := fn(count: u64, grain: u64) -> u64 {
    return if count == 0 { 1 } else { math.min(math.max((count - 1) / CHUNKS_MAX + 1, grain), count) };
};

/// How many chunks a sweep over `count` has, for a caller that keeps something for each.
pub const chunks_count := fn(count: u64, grain: u64 = GRAIN) -> u64 {
    return if count == 0 { 0 } else { (count - 1) / chunk_size(count, grain) + 1 };
};

/// Runs `body` once for each chunk of `0 .. count`, on the workers and on the calling thread, and returns when all are
/// done. Two chunks may run at once, so they write apart.
pub const Pool.for_chunks := fn(
    pool: *mut Pool,
    count: u64,
    body: fn(chunk: Chunk),
    options: SweepOptions = .{},
    site: meta.Location = meta.caller(),
) {
    if count == 0 {
        return;
    }
    let size := chunk_size(count, options.grain);
    let mut sweep: Sweep = .{
        chunks = (count - 1) / size + 1,
        size,
        count,
        body,
        random = context.random.child(context.random.next(u64)),
    };
    let mut tickets: Ticket[workers_max] = .{};
    let mut started: u64 = 0;
    let wanted := math.min(u64.(pool.count()), sweep.chunks - 1);
    let held := pool.helper_hold();
    defer pool.helper_release(held);
    @trace("job.sweep") {
        while started < wanted limit iterations workers_max {
            // With no room the sweep is done by fewer.
            // They draw nothing of the caller's, whose generator would stand elsewhere with every number of workers.
            let .some(ticket) := pool.put(
                sweep_work_any,
                meta.any(&mut sweep),
                pool.queue_here(),
                .{ priority = options.priority },
                0,
                site,
            ) else {
                break;
            };
            tickets[started] = ticket;
            started += 1;
        }
        let began := if live.IS_MEASURING { now() } else { 0 };
        let mine := &mut sweep;
        pool.inside(fn[mine]() { sweep_work(mine); });
        if live.IS_MEASURING {
            pool.site_add(site, math.subtract_saturate(now(), began), 0);
        }
        // One nobody began finds no chunk left and is over at once.
        for ticket in tickets[..started] {
            pool.wait(*ticket, site);
        }
    }
};

/// `for_chunks` with one call for each index, for a body that does more than a call costs.
pub const Pool.for_range := fn(
    pool: *mut Pool,
    count: u64,
    body: fn(index: u64),
    options: SweepOptions = .{},
    site: meta.Location = meta.caller(),
) {
    pool.for_chunks(
        count,
        fn[body](chunk) {
            for index in chunk.first .. chunk.end {
                body(index);
            }
        },
        options,
        site,
    );
};

/// Fills `out` with `value_of` each index.
pub const Pool.map := fn(
    pool: *mut Pool,
    out: Slice(*mut $T),
    value_of: fn(index: u64) -> T,
    options: SweepOptions = .{},
    site: meta.Location = meta.caller(),
) {
    pool.for_range(out.count, fn[out, value_of](index) { out[index] = value_of(index); }, options, site);
};

/// One value for each chunk, folded into `start` in the order of the chunks, so a sum of floats has the same bits with
/// any number of workers. It has others with another grain.
pub const Pool.reduce := fn(
    pool: *mut Pool,
    count: u64,
    start: $T,
    value_of: fn(chunk: Chunk) -> T,
    $fold: fn(total: T, value: T) -> T,
    options: SweepOptions = .{},
    site: meta.Location = meta.caller(),
) -> T
requires T: Defaultable and meta.size_of(T) <= 256
{
    // Only the first `chunks_count` are written and read.
    let mut values: T[CHUNKS_MAX] = meta.unwritten(T[CHUNKS_MAX]);
    let out: Slice(*mut T) = values[..];
    pool.for_chunks(count, fn[out, value_of](chunk) { out[chunk.index] = value_of(chunk); }, options, site);
    let mut total := start;
    for value in values[..chunks_count(count, options.grain)] {
        total = fold(total, *value);
    }
    return total;
};

// Groups.

pub const GroupError := union {
    out_of_memory;
    /// Its jobs wait for each other outside, and so many workers are not free of other such groups.
    too_few_workers: struct { wanted: u32; free: u32; };
    /// Its jobs wait for each other outside, and a simulation runs one at a time.
    simulated: struct { wanted: u32; };
    /// Its jobs wait for each other outside, and the pool ends.
    ending;
};

pub const GroupOptions := struct {
    name: String = "";
    /// Its jobs wait for each other where nothing here sees it, so all of them must run at once. The group then has a
    /// worker for each of its `jobs_max` until it is destroyed, which the job or thread that made it does. They begin once
    /// `jobs_max` are spawned, or with the group's `wait`. Such a job waits for no job of the pool: that traps.
    waits_outside: b8 = false;
};

const Member := struct {
    group: *mut Group;
    /// From 1, in the order they were spawned.
    place: u32;
    run: fn(value: meta.Any) -> Result(void, error.Error);
    value: meta.Any;
    ticket: Ticket = .{};
};

/// The bytes kept of a failure's message.
const FAILURE_BYTES_MAX: u64 = 1024;

/// Jobs that can fail and are waited for together, by the thread that spawned them. It may be used again after each
/// `wait`, without memory of its own.
@synchronizes
pub const Group := struct {
    pool: *mut Pool;
    members: Slice(*mut Member);
    count: u32 = 0;
    /// How many of them were let go, of a group that waits outside.
    begun: u32 = 0;
    /// The job that made it, 0 for a thread in none.
    owner: u64 = 0;
    /// How often it was waited for, under `guard` as `is_open`, which says whether jobs were spawned since.
    batch: u32 = 0;
    is_open: b8 = false;
    /// The place of the first failure in the order of spawning, 0 once cancelled, `NONE` while neither.
    failed_place: atomic.Atomic(u32) = .{ value = NONE };
    skipped: atomic.Atomic(u32) = .{};
    guard: thread.SpinLock = .{};
    failure_name: String = "";
    failure_exit_code: u8 = 0;
    failure_bytes: u8[FAILURE_BYTES_MAX] = .{};
    failure_count: u64 = 0;
    seats: u32 = 0;
    object: live.Object = .{};
};

/// A group of up to `jobs_max` jobs, which stands in `kept`.
pub const Pool.group := fn(
    pool: *mut Pool,
    kept: *mut arena.Arena,
    jobs_max: u32,
    options: GroupOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(*mut Group, GroupError)
requires jobs_max > 0
{
    let seats := if options.waits_outside { jobs_max } else { 0 };
    let owner := pool.own();
    if options.waits_outside {
        if pool.is_simulated() and jobs_max > 1 {
            return .error(.simulated(.{ wanted = jobs_max }));
        }
        pool.seats_take(jobs_max, owner)!;
    }
    defer(.error) pool.seats_return(seats, owner);
    let members := kept.push_uninitialized(Member, jobs_max)!;
    let made := kept.push_uninitialized(Group, 1)!.start;
    *made = .{ pool, members, owner, seats, object = context.live.open(&GROUP, options.name, site) };
    context.live.capacity_set(made.object, GROUP_JOBS, jobs_max);
    context.live.link_set(made.object, GROUP_OF, pool.object);
    return made;
};

/// Never more in all than there are workers: then of every such group some worker is left that is in none of its jobs,
/// and that one either ends its own, or sleeps for one and takes the group's meanwhile.
const Pool.seats_take := fn(pool: *mut Pool, wanted: u32, owner: u64) -> Result(void, GroupError) {
    let mut found := pool.seats.load(.relaxed);
    loop limit none {
        let free := math.subtract_saturate(pool.count(), found);
        if wanted > free {
            return .error(.too_few_workers(.{ wanted, free }));
        }
        switch pool.seats.compare_exchange_weak(found, found + wanted, .sequential) {
            case .value(_): { break; };
            case .error(newer): { found = newer; };
        }
    }
    if owner == 0 {
        pool.seats_of_threads.add(wanted, .relaxed);
    } else {
        pool.slots[owner & JOBS_MAX].groups += 1;
    }
    context.live.add(pool.object, POOL_SEATS, wanted);
    // Behind the seats, as a worker that leaves looks at the seats behind `ending`.
    if pool.ending.load(.sequential) != 0 {
        pool.seats_return(wanted, owner);
        return .error(.ending);
    }
};

const Pool.seats_return := fn(pool: *mut Pool, count: u32, owner: u64) {
    if count == 0 {
        return;
    }
    if owner == 0 {
        pool.seats_of_threads.subtract(count, .release);
    } else {
        pool.slots[owner & JOBS_MAX].groups -= 1;
    }
    context.live.subtract(pool.object, POOL_SEATS, count);
    pool.seats.subtract(count, .sequential);
    // Workers may stay for these alone.
    if pool.ending.load(.sequential) != 0 {
        pool.sleepers_wake();
    }
};

/// Queues `run(value)` for the group, as `Pool.submit` does. A job spawned behind one that failed may be left out.
pub const Group.spawn := fn(
    group: *mut Group,
    $run: fn(value: *mut $T) -> Result(void, error.Error),
    value: *mut T,
    options: SubmitOptions = .{},
    site: meta.Location = meta.caller(),
) -> Ticket
requires group.count < group.members.count
{
    let pool := group.pool;
    let member := &mut group.members[group.count];
    group.count += 1;
    *member = .{
        group,
        place = group.count,
        run = fn(any) {
            let .some(typed) := meta.cast_mut(T, any) else {
                unreachable("a job's value keeps its type");
            };
            return run(typed);
        },
        value = meta.any(value),
    };
    if group.count == 1 {
        group.guard.acquire();
        group.is_open = true;
        group.guard.release();
    }
    if live.IS_MEASURING {
        context.live.set(group.object, GROUP_JOBS, group.count);
        context.live.add(group.object, GROUP_SPAWNED);
    }
    if group.seats == 0 {
        member.ticket = pool.submit(member_run, member, options, site);
        return member.ticket;
    }
    meta.check(options.after.count == 0, .assert, "a job that waits outside comes after no other");
    let given: SubmitOptions = .{ priority = options.priority, waits_outside = true };
    let queue := convert.exact(u32, OUTSIDE);
    let .some(ticket) := pool.put(member_run_any, meta.any(member), queue, given, context.random.next(u64), site) else {
        pool.print();
        meta.trap(.assert, f"job pool {pool.name} has {pool.slots.count} unfinished jobs and takes no more");
    };
    member.ticket = ticket;
    if group.count == group.members.count {
        group.members_begin();
    }
    return ticket;
};

/// Lets the jobs of a group that waits outside begin, all at once: one alone could lie on top of a wait and spin there
/// for another that its thread never comes to spawn.
const Group.members_begin := fn(group: *mut Group) {
    if group.seats == 0 or group.begun == group.count {
        return;
    }
    let pool := group.pool;
    for member in group.members[group.begun .. group.count] {
        let index := convert.exact(u32, member.ticket.number & JOBS_MAX);
        pool.slots[index].is_held.store(false, .sequential);
        pool.pending_less(index);
    }
    group.begun = group.count;
    // Behind `is_held` too, for a thread that sleeps for one of them already.
    pool.waiters_wake();
};

const member_run_any := fn(value: meta.Any) {
    let .some(member) := meta.cast_mut(Member, value) else {
        unreachable("a job's value keeps its type");
    };
    member_run(member);
};

const member_run := fn(member: *mut Member) {
    let group := member.group;
    // Only behind a failure, so the first failure in the order of spawning is never left out itself. Jobs that wait for
    // each other outside all begin, or the others would wait for good.
    if group.seats == 0 and group.failed_place.load(.acquire) < member.place {
        group.skipped.add(1, .relaxed);
        context.live.add(group.object, GROUP_SKIPPED);
        return;
    }
    context.job.failed_place = .some(&group.failed_place);
    context.job.place = member.place;
    let .error(failure) := member.run(member.value) else {
        return;
    };
    // Told here, since the trace of an error stands in the ring of the thread that made it.
    log.debug("a job of a group failed", .{ place = member.place, name = failure.name, message = failure.message });
    context.live.failed(group.object, failure.message);
    group.guard.acquire();
    if member.place < group.failed_place.load(.relaxed) {
        group.failure_name = failure.name;
        group.failure_exit_code = failure.exit_code;
        group.failure_count = math.min(failure.message.count, FAILURE_BYTES_MAX);
        memory.copy(group.failure_bytes[..group.failure_count], failure.message.bytes()[..group.failure_count]);
        group.failed_place.store(member.place, .release);
    }
    group.guard.release();
};

/// Waits for all jobs spawned since the last wait. Fails with the failure of the one spawned first among those that
/// failed, or as `cancelled`. Its trace begins here; the steps it had on the job's thread are in the log.
pub const Group.wait := fn(group: *mut Group, site: meta.Location = meta.caller()) -> Result(void, error.Error) {
    let pool := group.pool;
    let own := pool.own();
    pool.wait_check(own);
    context.live.state_set(group.object, GROUP_WAITED);
    context.live.link_set(group.object, GROUP_WAITED_BY, thread.object());
    group.members_begin();
    let held := pool.helper_hold();
    defer pool.helper_release(held);
    let earlier := if own != 0 { pool.slots[own & JOBS_MAX].waits_for.load(.relaxed) } else { 0 };
    @trace("job.group.wait") {
        // First what nobody has begun, all of which is waited for, and only then to sleep.
        for member in group.members[..group.count] {
            if pool.claim(member.ticket.number) {
                // Told, so that the job finds the circle if it waits for the one below it.
                if own != 0 {
                    pool.slots[own & JOBS_MAX].waits_for.store(member.ticket.number, .sequential);
                }
                pool.helped.add(1, .relaxed);
                pool.run(convert.exact(u32, member.ticket.number & JOBS_MAX));
            }
        }
        if own != 0 {
            pool.slots[own & JOBS_MAX].waits_for.store(earlier, .sequential);
        }
        for member in group.members[..group.count] {
            pool.wait(member.ticket, site);
        }
    }
    context.live.state_set(group.object, GROUP_OPEN);
    context.live.link_set(group.object, GROUP_WAITED_BY, .{});
    if live.IS_MEASURING {
        context.live.set(group.object, GROUP_JOBS, 0);
    }
    group.count = 0;
    group.begun = 0;
    group.guard.acquire();
    let failed := group.failed_place.exchange(NONE, .acquire);
    group.is_open = false;
    group.batch = group.batch +% 1;
    group.guard.release();
    if failed == 0 {
        return .error(error.create(.cancelled, "the group of jobs was cancelled", site));
    }
    if failed != NONE {
        // Into this thread's own ring, where every other error stands, so it outlives the group.
        let message: String = .{ start = &group.failure_bytes[0], count = group.failure_count };
        return .error(error.carried(group.failure_name, message, group.failure_exit_code, site));
    }
};

/// Which jobs `cancel` means: those spawned since the last `wait`.
pub const Group.batch_read := fn(group: *Group) -> u32 {
    group.guard.acquire();
    defer group.guard.release();
    return group.batch;
};

/// Leaves out every job of the group that has not begun, and tells those that run, `is_cancelled`. From any thread. A
/// thread that may come late names the batch it means, and one that was waited for is left alone. Which jobs had begun
/// differs from run to run.
pub const Group.cancel := fn(group: *mut Group, batch: ?u32 = .none) {
    group.guard.acquire();
    if group.is_open and batch.or(group.batch) == group.batch {
        group.failed_place.store(0, .release);
    }
    group.guard.release();
};

/// Waits for what still runs. A failure nobody waited for is logged.
#resource.Release
pub const Group.destroy := fn(group: *mut Group, site: meta.Location = meta.caller()) {
    if group.count > 0 {
        if let .error(failure) := group.wait(site) {
            log.warn(
                "a group of jobs failed and nobody asked",
                .{ name = failure.name, message = failure.message },
                site,
            );
        }
    }
    meta.check(
        group.seats == 0 or group.owner == group.pool.own(),
        .memory,
        "a group of jobs that waits outside is destroyed by another than the job that made it",
    );
    group.pool.seats_return(group.seats, group.owner);
    group.seats = 0;
    context.live.close(group.object, site);
};

// What a developer sees.

/// Adds one run to its place, by its text and not by its address, which would differ from run to run.
const Pool.site_add := fn(pool: *mut Pool, site: meta.Location, busy: u64, queued: u64) {
    let hashed := math.max(hash.of((site.file, site.line, site.column)), 1);
    for step in 0 .. SITES_MAX {
        let count := &mut pool.sites[(hashed +% step) % SITES_MAX];
        let mut found := count.hash.load(.acquire);
        if found == 0 {
            switch count.hash.compare_exchange(0, hashed, .acquire_release) {
                case .value(_): {
                    count.site = site;
                    count.is_named.store(true, .release);
                    found = hashed;
                };
                case .error(other): { found = other; };
            }
        }
        if found == hashed {
            count.run_add(busy, queued);
            return;
        }
    }
    pool.sites_other.run_add(busy, queued);
};

const SiteCount.run_add := fn(count: *SiteCount, busy: u64, queued: u64) {
    count.runs.add(1, .relaxed);
    count.busy.add(busy, .relaxed);
    count.queued.add(queued, .relaxed);
    raise(&count.busy_longest, busy);
    raise(&count.queued_longest, queued);
};

const SiteCount.read := fn(count: *SiteCount) -> SiteTime {
    return .{
        site = count.site,
        runs = count.runs.load(.relaxed),
        busy = duration(count.busy.load(.relaxed)),
        busy_longest = duration(count.busy_longest.load(.relaxed)),
        queued = duration(count.queued.load(.relaxed)),
        queued_longest = duration(count.queued_longest.load(.relaxed)),
    };
};

const raise := fn(most: *atomic.Atomic(u64), value: u64) {
    let mut found := most.load(.relaxed);
    while value > found limit none {
        switch most.compare_exchange_weak(found, value, .relaxed) {
            case .value(_): { return; };
            case .error(newer): { found = newer; };
        }
    }
};

/// The jobs one place in the program made, a sweep's runners and its caller each counting as one.
pub const SiteTime := struct {
    site: meta.Location = error.NOWHERE;
    runs: u64 = 0;
    busy: time.Duration = .{};
    busy_longest: time.Duration = .{};
    /// Between being submitted and being begun, what they came after included.
    queued: time.Duration = .{};
    queued_longest: time.Duration = .{};
};

/// The places that made jobs, the one with the most time first, into `out`, of which it returns the part it filled.
/// Empty in a build that does not measure.
pub const Pool.sites := fn(pool: *Pool, out: Slice(*mut SiteTime)) -> Slice(*mut SiteTime) {
    let mut written: u64 = 0;
    for count in &pool.sites {
        if not count.is_named.load(.acquire) {
            continue;
        }
        written = memory.ranked_insert(
            out,
            written,
            count.read(),
            fn(left, right) left.busy.nanoseconds() > right.busy.nanoseconds(),
        );
    }
    return out[..written];
};

/// The places after the first `SITES_MAX`, added up.
pub const Pool.sites_other_read := fn(pool: *Pool) -> SiteTime {
    return pool.sites_other.read();
};

pub const State := enum u8 {
    /// It comes after a job that has not ended.
    pending;
    queued;
    running;
};

/// One unfinished job as it was when it was read.
pub const JobState := struct {
    ticket: Ticket;
    state: State;
    priority: Priority;
    /// Who submitted it, by the index of the thread and the job that one was in.
    site: meta.Location;
    creator: u32;
    parent: Ticket;
    /// Who runs it.
    runner: ?u32;
    runner_object: live.Object;
    /// What it waits for now, the first of several.
    waits_for: Ticket;
    waits_outside: b8;
    /// Since it was submitted and since it began, zero in a build that does not measure.
    age: time.Duration;
    running: time.Duration;
};

/// `job #12 from src/world.nl:40, running on jobs 3, running a job, for 1.5s, waits for #9`
pub const JobState.format := fn(
    state: *JobState,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    _ = options;
    out.write(f"job #{state.ticket.number} from {place_text(state.site)}, made by thread {state.creator}")!;
    if state.parent.number != 0 {
        out.write(f" in job #{state.parent.number}")!;
    }
    out.write(f", {state.priority} priority, {state.state}")!;
    if state.state == .running {
        out.write(f" on {runner_name(state)}, for {state.running}")!;
    } else {
        out.write(f" for {state.age}")!;
    }
    if state.waits_for.number != 0 {
        out.write(f", waits for #{state.waits_for.number}")!;
    }
    if state.waits_outside {
        out.write(", waits outside")!;
    }
};

/// `.none` once the job has ended.
pub const Pool.job_read := fn(pool: *Pool, ticket: Ticket) -> ?JobState {
    let number := ticket.number;
    let slot := &pool.slots[number & JOBS_MAX];
    pool.ticket_check(number);
    let waits_for: Ticket = .{ number = pool.next_awaited(number).or(0) };
    // The job ends under the guard, so what is read here is all one job's.
    slot.guard.acquire();
    defer slot.guard.release();
    let state: State = switch pool.state_of(number) {
        case PENDING: { .pending };
        case QUEUED: { .queued };
        case RUNNING: { .running };
        case _: { return .none; };
    };
    let moment := now();
    return .some(
        .{
            ticket,
            state,
            priority = slot.priority,
            site = slot.site,
            creator = slot.creator,
            parent = .{ number = slot.parent },
            runner = slot.runner,
            runner_object = slot.runner_object,
            waits_for,
            waits_outside = slot.waits_outside,
            age = if slot.submitted > 0 { duration(math.subtract_saturate(moment, slot.submitted)) } else { .{} },
            running = if slot.began > 0 { duration(math.subtract_saturate(moment, slot.began)) } else { .{} },
        },
    );
};

pub const Jobs := struct {
    pool: *Pool;
    place: u64 = 0;
};
pub const Jobs.Item := JobState;

/// Every unfinished job: `for state in pool.jobs() { }`. One that ends or begins meanwhile may be missed.
pub const Pool.jobs := fn(pool: *Pool) -> Jobs {
    return .{ pool };
};

pub const Jobs.next := fn(jobs: *mut Jobs) -> ?JobState {
    while jobs.place < jobs.pool.slots.count limit iterations JOBS_MAX {
        let place := jobs.place;
        jobs.place += 1;
        let word := jobs.pool.slots[place].word.load(.acquire);
        if (word & STATE_MASK) != FREE {
            let ticket: Ticket = .{ number = ((word >> STATE_BITS) << PLACE_BITS) | place };
            if let .some(state) := jobs.pool.job_read(ticket) {
                return .some(state);
            }
        }
    }
    return .none;
};

/// One worker as it was when it was read.
pub const WorkerState := struct {
    /// From 1.
    index: u32;
    /// The innermost job it is in, `.{}` between jobs.
    runs: Ticket;
    queued: u32;
    ran: u64;
    stolen: u64;
    /// `.{}` in a build that does not measure.
    busy: time.Duration;
    /// Up to now, when it is idle.
    idle: time.Duration;
    is_idle: b8;
};

pub const Workers := struct {
    pool: *Pool;
    place: u32 = 0;
};
pub const Workers.Item := WorkerState;

pub const Pool.workers := fn(pool: *Pool) -> Workers {
    return .{ pool };
};

pub const Workers.next := fn(workers: *mut Workers) -> ?WorkerState {
    let pool := workers.pool;
    if workers.place >= pool.count() {
        return .none;
    }
    let worker := &pool.workers[workers.place];
    workers.place += 1;
    let idle_since := worker.idle_since.load(.relaxed);
    let idles := if idle_since > 0 { math.subtract_saturate(now(), idle_since) } else { 0 };
    return .some(
        .{
            index = workers.place,
            runs = .{ number = worker.runs.load(.relaxed) },
            queued = pool.queues[workers.place].depth.load(.relaxed),
            ran = worker.ran.load(.relaxed),
            stolen = worker.stolen.load(.relaxed),
            busy = duration(worker.busy.load(.relaxed)),
            idle = duration(worker.idle.load(.relaxed) + idles),
            is_idle = idle_since > 0,
        },
    );
};

pub const PoolStatistics := struct {
    name: String;
    workers: u32;
    jobs_max: u64;
    unfinished: u32;
    submitted: u64;
    /// How often `submit_if_room` found none.
    refused: u64;
    /// Jobs that a thread waiting for them ran itself.
    helped: u64;
    /// How long threads slept for jobs, all of them together, and how many do now.
    waited: time.Duration;
    waiting: u32;
    inbox: u32;
    /// Workers held by groups that wait outside.
    seats: u32;
};

pub const Pool.statistics := fn(pool: *Pool) -> PoolStatistics {
    return .{
        name = pool.name,
        workers = pool.count(),
        jobs_max = pool.slots.count,
        unfinished = pool.unfinished.load(.relaxed),
        submitted = pool.submitted.total(),
        refused = pool.refused.load(.relaxed),
        helped = pool.helped.load(.relaxed),
        waited = duration(pool.waited.load(.relaxed)),
        waiting = pool.blocked.load(.relaxed),
        inbox = pool.queues[INBOX].depth.load(.relaxed),
        seats = pool.seats.load(.relaxed),
    };
};

/// The pool, its workers, the places with the most time and the unfinished jobs, as text.
pub const Pool.write := fn(pool: *Pool, out: *mut io.Writer) -> Result(void, error.Error) {
    let counts := pool.statistics();
    out.write(f"job pool {counts.name} from {place_text(pool.site)}: {counts.workers} workers, ")!;
    out.write(f"{counts.unfinished} of {counts.jobs_max} jobs unfinished, {counts.inbox} in the inbox, ")!;
    out.write(f"{counts.submitted} submitted, {counts.refused} refused, {counts.helped} run by who waited, ")!;
    out.write(
        f"{counts.waiting} threads wait, {counts.waited} waited in all, {counts.seats} workers held by groups\n",
    )!;
    for worker in pool.workers() {
        let stands := if worker.is_idle { "idle" } else { f"in job #{worker.runs.number}" };
        out.write(f"  worker {worker.index}: {stands}, {worker.queued} queued, {worker.ran} ran, ")!;
        out.write(f"{worker.stolen} stolen, busy {worker.busy}, idle {worker.idle}\n")!;
    }
    let mut rows: SiteTime[REPORT_STEPS_MAX] = .{};
    for row in pool.sites(rows[..]) {
        site_write(out, f"jobs from {place_text(row.site)}", row)!;
    }
    let others := pool.sites_other_read();
    if others.runs > 0 {
        site_write(out, f"jobs from the places after the first {SITES_MAX}", &others)!;
    }
    for state in pool.jobs() {
        out.write(f"  {state}\n")!;
    }
};

const site_write := fn(out: *mut io.Writer, what: String, row: *SiteTime) -> Result(void, error.Error) {
    out.write(f"  {what}: {row.runs} runs, {row.busy} in all, {row.busy_longest} longest, ")!;
    out.write(f"queued {row.queued} in all, {row.queued_longest} longest\n")!;
};

/// `write` to standard error.
pub const Pool.print := fn(pool: *Pool) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let mut words := io.Writer.into(context.temporary);
    // Without memory for all the words, those there was room for are printed.
    _ = pool.write(&mut words);
    io.eprint(words.written());
};

/// What does not add up, and the job it was found at.
pub const Broken := struct {
    rule: String;
    ticket: Ticket = .{};
};

/// Whether the queues, their depths and the states of their jobs agree, for an `#invariant` or a test.
pub const Pool.verify := fn(pool: *Pool) -> Result(void, union { broken: Broken; }) {
    for at in 0 .. QUEUES {
        let queue := &pool.queues[at];
        queue.lock.acquire();
        defer queue.lock.release();
        let mut depth: u32 = 0;
        for priority in 0 .. PRIORITIES {
            let mut previous := NONE;
            let mut index := queue.first[priority];
            while index != NONE and depth <= pool.slots.count limit iterations pool.slots.count + 1 {
                let slot := &pool.slots[index];
                let word := slot.word.load(.relaxed);
                let ticket: Ticket = .{ number = ((word >> STATE_BITS) << PLACE_BITS) | index };
                if (word & STATE_MASK) != QUEUED {
                    return .error(.broken(.{ rule = "a job in a queue is queued", ticket }));
                }
                if slot.previous != previous {
                    return .error(.broken(.{ rule = "a queue reads the same both ways", ticket }));
                }
                depth += 1;
                previous = index;
                index = slot.next;
            }
            if queue.last[priority] != previous {
                return .error(.broken(.{ rule = "a queue ends at its last job" }));
            }
        }
        if depth != queue.depth.load(.relaxed) {
            return .error(.broken(.{ rule = "a queue is as deep as it says" }));
        }
    }
    if pool.seats.load(.relaxed) > pool.count() {
        return .error(.broken(.{ rule = "groups hold no more workers than there are" }));
    }
};

/// One job as a line on standard error, for a crash report, which knows no type of any pool.
const job_print := fn(address: u64, number: u64) {
    let pool := raw.typed(Pool, raw.at(address));
    if let .some(state) := pool.job_read(.{ number }) {
        io.eprintln(f"  of pool {pool.name}, {state}");
    }
};
