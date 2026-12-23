//! One thread that writes for every other. SQLite lets one connection write at a time, and a commit costs a flush of the
//! disk, so writes that wait together are committed together: a hundred callers pay for one flush.
//!
//! ```nya
//! let writer := db.Writer.start(database)!;
//! defer writer.stop();
//! writer.execute(sql"insert into visits (page, at) values ({page}, {now})")!;
//! ```
scope writer;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const connections := scope "std/db/connection";
const database := scope "std/db/database";
const failure := scope "std/db/failure";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const queries := scope "std/sql";
const crypto := scope "std/crypto";
const sqlite := scope "sqlite";
const thread := scope "std/thread";
const time := scope "std/time";

const sql := queries.sql;

pub const BATCH_MAX: u64 = 256;

/// How many posted writes wait for their commit, and what one of them holds.
pub const POSTS_MAX: u64 = 1024;
pub const POST_BYTES_MAX: u64 = 512;
pub const POST_VALUES_MAX: u64 = 16;

/// Pages in the log after which the second thread copies them into the file, 4 MiB.
const CHECKPOINT_PAGES: u64 = 1000;

/// Pages after which the writer waits for the readers to leave the log, so that it starts over, 56 MiB.
const RESTART_PAGES: u64 = 14336;
/// How long it waits, and how many pages later it tries again when a reader stayed.
const RESTART_WAIT: time.Duration = time.milliseconds(50);
const RESTART_AGAIN_PAGES: u64 = 3584;

const MEMORY_BYTES_MAX: u64 = 16777216;

/// For what the callers of `execute` wait on, more than a program can have threads.
const WAITS_BYTES_MAX: u64 = 4194304;

const WRITER: live.Kind = .{
    name = "database writer",
    numbers = .{
        .{ name = "writes" },
        .{ name = "batches" },
        .{ name = "failed batches" },
        .{ name = "waiting" },
        .{ name = "largest batch", bound = .refuses },
        .{ name = "posted", bound = .refuses },
        .{ name = "failed posts" },
        .{ name = "checkpoints" },
        .{ name = "log starts" },
        .{ name = "batches run one by one" },
    },
    states = .{ "idle", "writing", "starting the log over", "stopping" },
    links = .{ "on" },
};
const WRITES: u64 = 0;
const BATCHES: u64 = 1;
const BATCHES_FAILED: u64 = 2;
const QUEUED: u64 = 3;
const BATCH_LARGEST: u64 = 4;
const POSTED: u64 = 5;
const POSTS_FAILED: u64 = 6;
const CHECKPOINTS: u64 = 7;
const RESTARTS: u64 = 8;
const SPLITS: u64 = 9;
const IDLE: u64 = 0;
const WRITING: u64 = 1;
const RESTARTING: u64 = 2;
const STOPPING: u64 = 3;

pub const WriterOptions := struct {
    batch_max: u64 = BATCH_MAX;
    /// `full`: what `execute` returned from is on the disk whatever happens next. The batch pays the flush once.
    synchronous: database.Synchronous = .full;
};

pub const WriteError := union {
    /// The writer is stopping and takes no more.
    stopped;
    failed: failure.Error;
};

pub const PostError := union {
    stopped;
    /// `POSTS_MAX` wait already.
    full;
    /// More than `POST_BYTES_MAX` of text and values, or more than `POST_VALUES_MAX` values.
    too_long;
};

pub const WriterStatistics := struct {
    writes: u64 = 0;
    batches: u64 = 0;
    batches_failed: u64 = 0;
    batch_largest: u64 = 0;
    /// Batches whose commit was refused, so that each write ran again in a transaction of its own.
    batches_split: u64 = 0;
    checkpoints: u64 = 0;
    /// Times the log started over.
    restarts: u64 = 0;
    posts_failed: u64 = 0;
    waiting: u64 = 0;
};

/// What a caller of `execute` waits on. The next one uses it again.
@synchronizes
const Waiter := struct {
    answered: thread.Semaphore;
    next_free: ?*mut Waiter = .none;
};

/// A write in the queue. `execute` keeps it on its own stack until it is answered; a post keeps it in its slot.
@synchronizes
const Request := struct {
    query: queries.Query;
    site: meta.Location;
    next: ?*mut Request = .none;
    post: ?*mut Post = .none;
    waiter: ?*mut Waiter = .none;
    answer: Result(connections.Changed, failure.Error) = .error(.out_of_memory);
};

const Post := struct {
    request: Request;
    bytes: u8[POST_BYTES_MAX];
    parameters: queries.Parameter[POST_VALUES_MAX];
    next_free: ?*mut Post;
};

@synchronizes
const State := struct {
    memory: arena.Arena;
    connection: connections.Connection;
    batch_max: u64;
    thread: ?thread.Thread = .none;
    object: live.Object;
    /// Where it was started.
    site: meta.Location;

    /// Guards the queue, the posts, the waiters and the statistics.
    guard: thread.Lock;
    first: ?*mut Request = .none;
    last: ?*mut Request = .none;
    is_stopping: b8 = false;
    /// The slots from `posts_used` on were never used, so their memory is not touched before it is needed.
    posts: Slice(*mut Post);
    posts_used: u64 = 0;
    post_free: ?*mut Post = .none;
    /// Only for the waiters, since the thread of the writer pushes into `memory`.
    waits: arena.Arena;
    waiter_free: ?*mut Waiter = .none;
    statistics: WriterStatistics = .{};
    /// Posted when a write comes into an empty queue, and by the stop.
    queued: thread.Semaphore;

    /// `.none` where there is no write-ahead log.
    checkpointer: ?connections.Connection = .none;
    checkpoint_thread: ?thread.Thread = .none;
    /// Held through each checkpoint: SQLite refuses the second at once instead of waiting for the first.
    checkpoint_guard: thread.Lock;
    /// Posted when the log is long, and by the stop.
    log_grown: thread.Semaphore;
    checkpoints_stop: atomic.Atomic(b8) = .{};
    /// Only the writer's thread uses these.
    batch: Slice(*mut *mut Request);
    restart_pages: u64 = RESTART_PAGES;
};

/// Every thread may use it, and a copy is the same one. Whoever started it stops it, once no other thread uses it.
@synchronizes
pub const Writer := struct {
    state: *mut State;
    object: live.Object;
};

pub const Writer.start := fn(
    shared: database.Database,
    options: WriterOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Writer, failure.Error)
requires options.batch_max > 0 and options.batch_max <= BATCH_MAX
{
    let mut memory := arena.Arena.create(.{ name = "database writer", capacity_bytes = MEMORY_BYTES_MAX }, site)!;
    let state := switch memory.push_uninitialized(State, 1) {
        case .value(room) { room.start }
        case .error(problem) {
            memory.destroy();
            return .error(problem);
        }
    };
    // Moved into its own memory, from where alone it is used.
    state.memory = memory;
    defer(.error) state.memory_destroy();

    let connection := connections.create(
        shared.state,
        .{ synchronous = .some(options.synchronous), checkpoint_pages = .none },
        &mut state.memory,
        site,
    )!;
    defer(.error) connection.close();
    let is_logged := connection.state.is_logged;
    let posts := state.memory.push_uninitialized(Post, POSTS_MAX)!;
    let batch := state.memory.push_uninitialized(*mut Request, options.batch_max)!;
    let checkpointer: ?connections.Connection = if is_logged {
        .some(connections.create(shared.state, .{ checkpoint_pages = .none }, &mut state.memory, site)!)
    } else { .none };
    defer(.error) checkpointer_close(checkpointer);
    let waits := arena.Arena.create(.{ name = "database writer waits", capacity_bytes = WAITS_BYTES_MAX }, site)!;
    state.waits = waits;
    defer(.error) state.waits.destroy();
    let queued := semaphore_create(&mut state.memory, "database writes", site)!;
    defer(.error) queued.destroy();
    let log_grown := semaphore_create(&mut state.memory, "database checkpoints", site)!;
    defer(.error) log_grown.destroy();

    let object := context.live.open(&WRITER, shared.path(), site);
    context.live.link_set(object, 0, connection.object());
    context.live.capacity_set(object, BATCH_LARGEST, options.batch_max);
    context.live.capacity_set(object, POSTED, POSTS_MAX);
    state.connection = connection;
    state.batch_max = options.batch_max;
    state.thread = .none;
    state.object = object;
    state.site = site;
    state.guard = thread.Lock.create("database writer", site);
    state.first = .none;
    state.last = .none;
    state.is_stopping = false;
    state.posts = posts;
    state.posts_used = 0;
    state.post_free = .none;
    state.waiter_free = .none;
    state.statistics = .{};
    state.queued = queued;
    state.log_grown = log_grown;
    state.checkpointer = checkpointer;
    state.checkpoint_thread = .none;
    state.checkpoint_guard = thread.Lock.create("database checkpoint", site);
    state.checkpoints_stop = .{};
    state.batch = batch;
    state.restart_pages = RESTART_PAGES;
    defer(.error) state.handles_destroy();

    if is_logged {
        state.checkpoint_thread = .some(
            thread_start("database checkpoint", fn[state]() { checkpoints_run(state); }, site)!,
        );
    }
    defer(.error) state.checkpoints_end();
    state.thread = .some(thread_start("database writer", fn[state]() { writes_run(state); }, site)!);
    return Writer.{ state, object };
};

const thread_start := fn(name: String, body: fn(), site: meta.Location) -> Result(thread.Thread, failure.Error) {
    // `std/thread` has logged why. A system without a thread to give is out of what it has.
    return thread.start(.{ name, context = context.for_thread(.{}) }, body, site).map_error(
        fn(_) failure.Error.out_of_memory,
    );
};

const semaphore_create := fn(
    memory: *mut arena.Arena,
    name: String,
    site: meta.Location,
) -> Result(thread.Semaphore, failure.Error) {
    with context.allocator = memory {
        return thread.Semaphore.create(.{ name }, site).or_error(.out_of_memory);
    }
};

/// The arena holds the state, so it is moved out before it gives its memory back.
const State.memory_destroy := fn(state: *mut State) {
    let mut memory := state.memory;
    memory.destroy();
};

const checkpointer_close := fn(checkpointer: ?connections.Connection) {
    if let .some(connection) := checkpointer {
        connection.close();
    }
};

const State.handles_destroy := fn(state: *mut State) {
    context.live.close(state.object);
    state.guard.destroy();
    state.checkpoint_guard.destroy();
};

const State.checkpoints_end := fn(state: *mut State) {
    if let .some(running) := state.checkpoint_thread {
        state.checkpoints_stop.store(true, .release);
        state.log_grown.post();
        running.join();
    }
};

/// Writes all that waits, answers it, and ends both threads.
#resource.Release
pub const Writer.stop := fn(writer: Writer, site: meta.Location = meta.caller()) {
    context.live.state_set(writer.object, STOPPING);
    if not context.live.close(writer.object, site) {
        return;
    }
    let state := writer.state;
    state.guard.acquire();
    state.is_stopping = true;
    state.guard.release();
    state.queued.post();
    if let .some(running) := state.thread {
        running.join(site);
    }
    // After the writer, whose last commit may still have asked for a checkpoint.
    state.checkpoints_end();
    checkpointer_close(state.checkpointer);
    state.connection.close();
    let mut free := state.waiter_free;
    while let .some(waiter) := free limit none {
        waiter.answered.destroy();
        free = waiter.next_free;
    }
    state.queued.destroy();
    state.log_grown.destroy();
    state.waits.destroy();
    state.guard.destroy();
    state.checkpoint_guard.destroy();
    state.memory_destroy();
};

/// Runs the statement and returns once it is on the disk. It is answered as if it ran in a transaction of its own: one
/// that fails, at a deferred constraint too, undoes itself and nobody else's.
///
/// Only what ends the transaction of a whole batch fails for all of it: a full disk, a failed read, or
/// `Database.statement_stop` on the writer's connection, which answers each write of the batch with `stopped`.
pub const Writer.execute := fn(
    writer: Writer,
    query: queries.Query,
    site: meta.Location = meta.caller(),
) -> Result(connections.Changed, WriteError) {
    let state := writer.state;
    let mut request: Request = .{ query, site };
    state.guard.acquire();
    if state.is_stopping {
        state.guard.release();
        return .error(.stopped);
    }
    let .value(waiter) := state.waiter_take() else {
        state.guard.release();
        return .error(.failed(.out_of_memory));
    };
    request.waiter = .some(waiter);
    let was_empty := state.queue(&mut request);
    state.guard.release();
    if was_empty {
        state.queued.post();
    }
    @trace("db.writer.wait") { waiter.answered.wait(); }
    state.guard.acquire();
    waiter.next_free = state.waiter_free;
    state.waiter_free = .some(waiter);
    state.guard.release();
    return request.answer.map_error(fn(problem) WriteError.failed(problem));
};

/// Copies the statement and returns at once. When it fails later, that is logged and counted, and nobody is told.
pub const Writer.post := fn(
    writer: Writer,
    query: queries.Query,
    site: meta.Location = meta.caller(),
) -> Result(void, PostError) {
    let state := writer.state;
    let mut was_empty := false;
    {
        state.guard.acquire();
        defer state.guard.release();
        if state.is_stopping {
            return .error(.stopped);
        }
        let post := state.post_take().or_error(.full)!;
        let .some(copy) := query.copy_into(post.bytes[..], post.parameters[..]) else {
            state.post_give_back(post, &query);
            return .error(.too_long);
        };
        post.request = .{ query = copy, site, post = .some(post) };
        context.live.add(state.object, POSTED);
        was_empty = state.queue(&mut post.request);
    }
    if was_empty {
        state.queued.post();
    }
};

/// Returns once everything queued before it is on the disk, or has failed.
pub const Writer.flush := fn(writer: Writer, site: meta.Location = meta.caller()) -> Result(void, WriteError) {
    _ = writer.execute(sql"select 1", site)!;
};

pub const Writer.statistics := fn(writer: Writer) -> WriterStatistics {
    let state := writer.state;
    state.guard.acquire();
    defer state.guard.release();
    return state.statistics;
};

// The queue. The caller of these holds the guard.

/// Whether the queue was empty, so that the writer has to be told.
const State.queue := fn(state: *mut State, request: *mut Request) -> b8 {
    let was_empty := state.first is .none;
    if let .some(last) := state.last {
        last.next = .some(request);
    } else {
        state.first = .some(request);
    }
    state.last = .some(request);
    state.statistics.waiting += 1;
    context.live.add(state.object, QUEUED);
    return was_empty;
};

const State.waiter_take := fn(state: *mut State) -> Result(*mut Waiter, failure.Error) {
    if let .some(free) := state.waiter_free {
        state.waiter_free = free.next_free;
        return free;
    }
    let answered := semaphore_create(&mut state.waits, "database write", state.site)!;
    defer(.error) answered.destroy();
    let waiter := state.waits.push_uninitialized(Waiter, 1)!.start;
    *waiter = .{ answered };
    return waiter;
};

const State.post_take := fn(state: *mut State) -> ?*mut Post {
    if let .some(free) := state.post_free {
        state.post_free = free.next_free;
        return .some(free);
    }
    if state.posts_used == state.posts.count {
        return .none;
    }
    state.posts_used += 1;
    return .some(&mut state.posts[state.posts_used - 1]);
};

/// `query` is what was copied into the slot, whole or not.
const State.post_give_back := fn(state: *mut State, post: *mut Post, query: *queries.Query) {
    let mut has_secret := false;
    for parameter in query.bound() {
        has_secret = has_secret or parameter.is_secret;
    }
    if has_secret {
        // The slot may lie unused for as long as the writer runs.
        crypto.wipe(post.bytes[..]);
        post.parameters = .{};
    }
    post.next_free = state.post_free;
    state.post_free = .some(post);
};

// The writer's thread.

const writes_run := fn(state: *mut State) {
    loop limit none {
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        // Whoever posted had queued before, so the look finds it, and the count does not grow while there is always work.
        while state.queued.wait_for(.{}) limit none {}
        let (batch, is_stopping) := state.batch_take();
        if batch.count > 0 {
            context.live.state_set(state.object, WRITING);
            let is_committed := @trace("db.writer.batch") { state.batch_run(batch) };
            state.batch_answer(batch, is_committed);
            state.log_look();
            context.live.state_set(state.object, IDLE);
        } else if is_stopping {
            break;
        } else {
            // A write that came after the look has posted, so this returns at once.
            state.queued.wait();
        }
    }
};

const State.batch_take := fn(state: *mut State) -> (Slice(*mut *mut Request), b8) {
    state.guard.acquire();
    defer state.guard.release();
    let mut count: u64 = 0;
    while count < state.batch_max and let .some(request) := state.first limit iterations BATCH_MAX {
        state.first = request.next;
        state.batch[count] = request;
        count += 1;
    }
    if state.first is .none {
        state.last = .none;
    }
    state.statistics.waiting -= count;
    context.live.subtract(state.object, QUEUED, count);
    return (state.batch[..count], state.is_stopping);
};

const fail_all := fn(batch: Slice(*mut *mut Request), problem: failure.Error) {
    for request in batch {
        (*request).answer = .error(problem);
    }
};

/// Runs the batch in one transaction, each write in a savepoint of it. False when nothing of it is on the disk.
///
/// A deferred foreign key is looked at after each write, since the commit would fail for everybody and SQLite not say
/// whose row it was. Should the commit find another reason, each write runs again in a transaction of its own.
const State.batch_run := fn(state: *mut State, batch: Slice(*mut *mut Request)) -> b8 {
    let connection := state.connection.state;
    if let .error(problem) := connection.begin(state.site) {
        fail_all(batch, problem);
        return false;
    }
    for place in batch {
        let request := *place;
        request.answer = state.write_run(request, .batched);
        if not connection.is_in_transaction() {
            // A full disk or a failed read made SQLite undo all of it, the writes before this one too.
            let lost := if let .error(problem) := request.answer { problem } else {
                failure.create(sqlite.SQLITE_ABORT_ROLLBACK, "the transaction of the batch ended under it")
            };
            connection.undo(lost.reason());
            fail_all(batch, lost);
            return false;
        }
    }
    if let .error(problem) := connection.commit() {
        connection.undo(problem.reason());
        if problem is .constraint(_) and batch.count > 1 {
            state.batch_split(batch);
            return true;
        }
        // One that failed by itself was undone before, and keeps its own reason.
        for place in batch {
            if (*place).answer is .value(_) {
                (*place).answer = .error(problem);
            }
        }
        return false;
    }
    return true;
};

const State.batch_split := fn(state: *mut State, batch: Slice(*mut *mut Request)) {
    state.counted(SPLITS);
    log.warn(
        "a constraint failed at the commit of a batch, whose writes run one by one",
        .{ path = state.connection.state.database.path, writes = batch.count },
    );
    for place in batch {
        let request := *place;
        // One that failed in the batch too: what it failed over may have been another's row, which now never is there.
        request.answer = state.write_run(request, .alone);
    }
};

const Company := enum u8 {
    /// In a savepoint of the batch.
    batched;
    /// In a transaction of its own.
    alone;
};

const State.write_run := fn(
    state: *mut State,
    request: *Request,
    company: Company,
) -> Result(connections.Changed, failure.Error) {
    let connection := state.connection.state;
    connection.begin(request.site)!;
    let changed := state.connection.execute(request.query, request.site);
    if let .error(problem) := changed {
        connection.undo(problem.reason());
        return .error(problem);
    }
    if company == .batched and connection.has_orphans() {
        // Each write before it left none, so it is this one's, and alone its commit would fail. A later write of the
        // batch might mend it, and by chance alone be in the same one.
        let problem := failure.create(sqlite.SQLITE_CONSTRAINT_FOREIGNKEY, "FOREIGN KEY constraint failed");
        connection.undo(problem.reason());
        return .error(problem);
    }
    if let .error(problem) := connection.commit() {
        connection.undo(problem.reason());
        return .error(problem);
    }
    return changed;
};

const State.batch_answer := fn(state: *mut State, batch: Slice(*mut *mut Request), is_committed: b8) {
    state.guard.acquire();
    let statistics := &mut state.statistics;
    statistics.writes += batch.count;
    statistics.batches += 1;
    statistics.batch_largest = math.max(statistics.batch_largest, batch.count);
    context.live.set(state.object, BATCH_LARGEST, statistics.batch_largest);
    if not is_committed {
        statistics.batches_failed += 1;
        context.live.add(state.object, BATCHES_FAILED);
    }
    for place in batch {
        let request := *place;
        let .some(post) := request.post else {
            continue;
        };
        if let .error(problem) := request.answer {
            statistics.posts_failed += 1;
            context.live.add(state.object, POSTS_FAILED);
            log.warn("a posted write failed", .{ sql = request.query.source(), reason = problem.reason() });
        }
        context.live.subtract(state.object, POSTED);
        state.post_give_back(post, &request.query);
    }
    state.guard.release();
    context.live.add(state.object, WRITES, batch.count);
    context.live.add(state.object, BATCHES);
    log.count("db.writer.writes", batch.count);
    log.histogram("db.writer.batch", batch.count);

    for place in batch {
        let request := *place;
        // A post's slot may already hold the next one, so whose it was is asked of the slots, not of the request.
        if state.owns(request) {
            continue;
        }
        // From here the caller may have returned and its stack be in use again. The waiter stays the writer's.
        if let .some(waiter) := request.waiter {
            waiter.answered.post();
        }
    }
};

/// Whether the request lies in one of the posts' slots.
const State.owns := fn(state: *State, request: *Request) -> b8 {
    let start := meta.address(state.posts.start);
    let address := meta.address(request);
    return address >= start and address < start + state.posts.count * meta.size_of(Post);
};

// The log.

/// After a batch: has the log copied, and once it is long waits a little for its readers so that it starts over.
const State.log_look := fn(state: *mut State) {
    let connection := state.connection.state;
    let pages := connection.log_pages;
    if state.checkpointer is .none or pages < CHECKPOINT_PAGES {
        return;
    }
    if pages < state.restart_pages {
        state.log_grown.post();
        return;
    }
    context.live.state_set(state.object, RESTARTING);
    let timeout := connection.busy_timeout;
    connection.busy_timeout = RESTART_WAIT;
    let answer := state.checkpoint(connection, sqlite.SQLITE_CHECKPOINT_RESTART);
    connection.busy_timeout = timeout;
    if answer == sqlite.SQLITE_OK {
        connection.log_pages = 0;
        state.restart_pages = RESTART_PAGES;
        state.counted(RESTARTS);
        return;
    }
    state.restart_pages = pages + RESTART_AGAIN_PAGES;
    if answer == sqlite.SQLITE_BUSY {
        let holder := connection.caller.blocker.or(.{});
        log.warn(
            "a reader keeps the database's log from starting over",
            .{
                path = connection.database.path,
                pages,
                reader = f"{holder.site.file}:{holder.site.line}",
                thread = holder.thread,
                reads_for = context.clock.elapsed() - holder.since,
            },
        );
        return;
    }
    let problem := failure.of_handle(connection.handle, answer);
    log.warn(
        "the database's log could not start over",
        .{ path = connection.database.path, pages, reason = problem.reason() },
    );
};

const State.checkpoint := fn(state: *mut State, connection: *mut connections.State, mode: c_int) -> c_int {
    state.checkpoint_guard.acquire();
    defer state.checkpoint_guard.release();
    return connection.checkpoint(mode, state.site).code;
};

const State.counted := fn(state: *mut State, number: u64) {
    context.live.add(state.object, number);
    state.guard.acquire();
    defer state.guard.release();
    if number == CHECKPOINTS {
        state.statistics.checkpoints += 1;
    } else if number == SPLITS {
        state.statistics.batches_split += 1;
    } else {
        state.statistics.restarts += 1;
    }
};

/// The second thread: copies the log into the file whenever a batch left it long, beside the writer and the readers.
const checkpoints_run := fn(state: *mut State) {
    let .some(connection) := state.checkpointer else {
        return;
    };
    loop limit none {
        state.log_grown.wait();
        // One checkpoint is enough for every batch that asked for one until now.
        while state.log_grown.wait_for(.{}) limit none {}
        if state.checkpoints_stop.load(.acquire) {
            break;
        }
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        let answer := state.checkpoint(connection.state, sqlite.SQLITE_CHECKPOINT_PASSIVE);
        if answer == sqlite.SQLITE_OK {
            state.counted(CHECKPOINTS);
        } else if answer != sqlite.SQLITE_BUSY {
            let problem := failure.of_handle(connection.state.handle, answer);
            log.warn("a checkpoint failed", .{ path = connection.state.database.path, reason = problem.reason() });
        }
    }
};
