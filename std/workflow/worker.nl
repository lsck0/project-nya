//! Who runs the jobs: claims one, runs it, writes how it went, and picks up what others left. `Worker` does so on
//! threads of its own, `Queue.run_next` on the caller's. One program has the database at a time, `db.Database.open`, so
//! all of them are its threads, and a job that an earlier run of the program left `running` is known to be lost.
//!
//! A claim takes a job in one immediate transaction and counts `JobRow.claim` up. Every later write of the attempt is
//! conditional on that number, so once another worker has the job, the one before writes nothing. The lease only says
//! when another one may take it. No lock is held while a job runs.
//!
//! A thread without work waits for a commit to the queue's tables or for the next time in them, and asks nothing in
//! between.
scope worker;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const contexts := scope "std/context";
const convert := scope "std/convert";
const db := scope "std/db";
const error := scope "std/error";
const inspect := scope "std/workflow/inspect";
const iter := scope "std/iter";
const kinds := scope "std/workflow/kind";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const model := scope "std/workflow/model";
const queues := scope "std/workflow/queue";
const runs := scope "std/workflow/run";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";
const trace := scope "std/trace";
const .{ JobId, JobRow, State, Store, sql } := model;

pub const THREADS_MAX: u32 = 256;

/// What one round of a sweep takes of each sort, and what one transaction deletes. The next follows at once where more
/// is left.
const SWEEP_ROWS: u64 = 256;
/// Rounds of one sweep, each level of children taking a few. What is left then waits for the next one.
const SWEEP_ROUNDS: u32 = 64;
const PRUNE_ROUNDS: u32 = 4096;
/// Of a lease, after which it is renewed.
const RENEWED_PART: s64 = 3;
/// How long the renewals wait after a `busy`, itself after a `busy_timeout`.
const RENEWAL_WAIT: time.Duration = time.milliseconds(100);
/// How often the outcome of an attempt is written again while others hold the database, each after a `busy_timeout`.
const OUTCOME_TRIES: u32 = 5;
/// How often a worker tends the queue, `tend`, and the longest a thread waits without a look, since the wall clock its
/// times are in may jump.
const TEND_EVERY: time.Duration = time.seconds(30);
/// How long a schedule that failed is left alone.
const SCHEDULE_WAIT: time.Duration = time.minutes(1);
/// How long a thread waits after its database failed.
const FAILURE_WAIT: time.Duration = time.seconds(1);

const ATTEMPT_BYTES_MAX: u64 = 4294967296;
const CONNECTION_BYTES_MAX: u64 = 268435456;

pub const RunOptions := struct {
    /// Names of kinds; empty for every kind of the program.
    only: Slice(*String) = .{};
    /// How long done, cancelled and expired jobs stay, counted while the machine runs and somebody tends the queue. A
    /// dead one stays until a person decides, and its children with it.
    keep: time.Duration = time.hours(7 * 24);
};

/// Who runs an attempt, and with what.
pub const Hand := struct {
    queue: *queues.Queue;
    options: *RunOptions;
    holder: String;
    /// For one attempt.
    memory: *mut arena.Arena;
    on: live.Object = .{};
    /// Where the lease of what it runs is renewed, `.none` for `Queue.run_next`.
    crew: ?*mut Crew = .none;
    index: u64 = 0;
};

// The leases of the jobs at work.

const Claimed := struct {
    id: JobId;
    claim: s64;
    lease: time.Duration;
    /// `context.clock.elapsed` when it was renewed last.
    renewed: time.Duration;
};

/// What the threads of one `Worker` are at.
@synchronizes
pub const Crew := struct {
    guard: thread.Lock;
    /// One for each thread, `.none` while it has no job.
    claimed: Slice(*mut ?Claimed);
    /// Moves when a thread takes a job and when the worker stops, for the thread that renews.
    turn: atomic.Atomic(u32) = .{};
};

const Crew.ring := fn(crew: *mut Crew) {
    _ = crew.turn.add(1, .release);
    context.threads.wake(&crew.turn, 1);
};

const Crew.take := fn(crew: *mut Crew, index: u64, row: *JobRow) {
    crew.guard.acquire();
    crew.claimed[index] = .some(
        .{ id = row.id, claim = row.claim, lease = row.lease, renewed = context.clock.elapsed() },
    );
    crew.guard.release();
    crew.ring();
};

const Crew.leave := fn(crew: *mut Crew, index: u64) {
    crew.guard.acquire();
    crew.claimed[index] = .none;
    crew.guard.release();
};

/// Whether a living thread runs the job, whatever its lease and the clock say.
const Crew.is_at_work := fn(crew: *mut Crew, id: JobId) -> b8 {
    crew.guard.acquire();
    defer crew.guard.release();
    return crew.claimed |> iter.any(fn[id](held) if let .some(job) := held { job.id == id } else { false });
};

/// Renews what is due and gives the time to the next one, `.none` while nobody has a job.
const Crew.renew := fn(crew: *mut Crew, store: *Store) -> Result(?time.Duration, error.Error) {
    let mut next: ?time.Duration = .none;
    for index in 0 .. crew.claimed.count {
        crew.guard.acquire();
        let held := crew.claimed[index];
        crew.guard.release();
        let .some(job) := held else {
            continue;
        };
        let part := math.max(time.nanoseconds(job.lease.nanoseconds() / RENEWED_PART), time.milliseconds(100));
        let mut left := part - (context.clock.elapsed() - job.renewed);
        if left <= time.Duration.{} {
            let now := context.clock.now();
            let end := queues.later(now, job.lease);
            let renewed := store.execute(
                sql"update workflow_jobs set leased = {now}, lease_end = {end}
                    where id = {job.id} and state = {State.running} and claim = {job.claim}",
            )!;
            log.debug("a lease was renewed", .{ id = s64.(job.id), is_held = renewed > 0 });
            crew.guard.acquire();
            if let .some(current) := &mut crew.claimed[index] and current.claim == job.claim and current.id == job.id {
                current.renewed = context.clock.elapsed();
            }
            crew.guard.release();
            left = part;
        }
        next = .some(math.min(next.or(left), left));
    }
    return .value(next);
};

// Claiming.

const Turn := union {
    now: JobId;
    /// Nobody's yet, and the first time that makes it somebody's.
    later: time.Instant;
};

/// The job whose turn it is, among the kinds this program has and that may begin one: the highest priority first, then
/// the one that has waited longest. A few steps in an index for each kind, version and priority, however many wait.
const turn_find := fn(store: *Store, options: *RunOptions, now: time.Instant) -> Result(Turn, error.Error) {
    let gate := queues.Gate.read(store, context.temporary)!;
    let mut best: ?queues.First = .none;
    let mut next := model.FAR;
    for kind in kinds.KINDS {
        let is_wanted := options.only.count == 0 or (options.only |> iter.any(fn[kind](name) *name == kind.name));
        if not is_wanted or gate.hindrance(kind.name, 0) != .none {
            continue;
        }
        let mut lane := queues.lane_first(store, kind.name, kind.version)!;
        while let .some(here) := lane limit none {
            if let .some(found) := best and found.priority > here.priority {
                lane = queues.lane_older(store, kind.name, &here)!;
                continue;
            }
            let .some(first) := queues.first_waiting(store, kind.name, &here)! else {
                lane = queues.lane_next(store, kind.name, &here)!;
                continue;
            };
            if first.run_at > now {
                next = math.min(next, first.run_at);
                lane = queues.lane_next(store, kind.name, &here)!;
                continue;
            }
            let is_before := if let .some(found) := best {
                first.priority > found.priority or first.run_at < found.run_at or
                    (first.run_at == found.run_at and s64.(first.id) < s64.(found.id))
            } else {
                true
            };
            best = if is_before { .some(first) } else { best };
            // No lower priority of this version comes before it.
            lane = queues.lane_older(store, kind.name, &here)!;
        }
    }
    return .value(if let .some(found) := best { .now(found.id) } else { .later(next) });
};

/// Takes the next job. The look and the claim are one immediate transaction, so two threads never take one job, and the
/// bound of a kind holds.
const claim := fn(hand: *Hand) -> Result(?JobRow, error.Error) {
    loop limit iterations SWEEP_ROWS {
        // Without the write lock first, so threads with nothing to do hold nobody up.
        if turn_find(&hand.queue.store, hand.options, context.clock.now())! is .later(_) {
            return .value(.none);
        }
        switch claim_try(hand)! {
            case .none { return .value(.none); }
            case .taken(row) { return .value(.some(row)); }
            // Its time ran out since the sweep.
            case .ends(id) { row_sweep(hand.queue, id, queues.settle)!; }
        }
    }
    return .value(.none);
};

const Tried := union {
    none;
    taken: JobRow;
    /// It is to be cancelled or past its deadline.
    ends: JobId;
};

const claim_try := fn(hand: *Hand) -> Result(Tried, error.Error) {
    let store := &hand.queue.store;
    return hand.queue.connection.transaction(
        fn[hand, store]() -> Result(Tried, error.Error) {
            let now := context.clock.now();
            loop limit iterations SWEEP_ROWS {
                let .now(id) := turn_find(store, hand.options, now)! else {
                    return .value(.none);
                };
                let mut row := switch model.job_get(store, hand.memory, id) {
                    case .value(row) { row }
                    case .error(failure) {
                        if model.is_database_lost(&failure) {
                            return .error(failure);
                        }
                        set_aside(store, id, failure.message)!;
                        continue;
                    }
                };
                if row.is_cancel_asked or row.deadline.or(model.FAR) <= now {
                    return .value(.ends(id));
                }
                let .value(claim_next) := math.add_checked(row.claim, 1) else {
                    set_aside(store, id, "its claims were counted to the end")!;
                    continue;
                };
                let version := kinds.find(row.kind).map(fn(kind) kind.version).or(0);
                queues.release(&mut row);
                row.state = .running;
                row.claim = claim_next;
                row.holder = hand.holder;
                row.program = arena.print(hand.memory, model.program_name())!;
                row.leased = now;
                row.lease_end = .some(queues.later(now, row.lease));
                row.attempts = math.add_saturate(row.attempts, 1);
                row.started = .some(now);
                row.trace_run = arena.print(hand.memory, f"{span_of(&row)}")!;
                row.version_run = math.max(row.version_run, version);
                // What is pushed from now on is another job.
                row.key_held = if row.is_debounced { .none } else { row.key_held };
                store.workflow_jobs.update(
                    &mut row,
                    .{
                        .state,
                        .waits_for,
                        .waits_name,
                        .wait_from,
                        .is_dated,
                        .look_at,
                        .claim,
                        .holder,
                        .program,
                        .leased,
                        .lease_end,
                        .attempts,
                        .started,
                        .trace_run,
                        .version_run,
                        .key_held,
                    },
                )!;
                queues.kind_count(store, row.kind, .{ attempts = 1 })!;
                return .value(.taken(row));
            }
            return .value(.none);
        },
    );
};

/// Below the span that queued it. Nobody may have traced it, or the row may say nothing readable, which is no reason not
/// to run it.
const span_of := fn(row: *JobRow) -> trace.Parent {
    return switch trace.Parent.parse(row.trace) {
        case .value(parent) { parent.child() }
        case .error(_) { trace.Parent.create() }
    };
};

/// A row nothing can be done with, as one of a later version, stands still until a person decides, so that it is not the
/// first in the queue for ever. A run whose steps are being taken back stays that.
const set_aside := fn(store: *Store, id: JobId, reason: String) -> Result(void, error.Error) {
    let said := text.truncate(reason, model.ERROR_BYTES_MAX);
    let changed := store.execute(
        sql"update workflow_jobs set waits_for = {model.Waits.person}, last_error = {said}, lease_end = null,
            wait_from = null, look_at = null,
            state = case when state = {State.undoing} then state else {State.changed} end where id = {id}",
    )!;
    if changed == 0 {
        // Somebody forgot it since.
        return .value(.{});
    }
    log.count("workflow.set_aside", 1);
    log.error("a job is set aside", .{ id = s64.(id), reason = said });
};

/// The same for the job this attempt has, where its steps cannot be read or its outcome cannot be written.
const attempt_aside := fn(hand: *Hand, row: *JobRow, reason: String) -> Result(void, error.Error) {
    return hand.queue.connection.transaction(
        fn[hand, row, reason]() -> Result(void, error.Error) {
            let now := context.clock.now();
            let store := &hand.queue.store;
            let attempt := runs.Attempt.{ queue = hand.queue, job = *row, memory = hand.memory };
            if let .some(is_cancel_asked) := attempt.lease_take(now)! {
                set_aside(store, row.id, reason)!;
                if is_cancel_asked {
                    _ = store.execute(sql"update workflow_jobs set look_at = {now} where id = {row.id}")!;
                }
            }
        },
    );
};

// Running.

const RUNNING: live.Kind = .{
    name = "job attempt",
    numbers = .{ .{ name = "attempt" }, .{ name = "steps recorded" } },
    links = .{ "on" },
};

/// Runs a claimed job to where it ends or waits, and writes how it went.
const attempt_run := fn(hand: *Hand, row: JobRow) -> Result(void, error.Error) {
    let queue := hand.queue;
    let memory := hand.memory;
    let .some(kind) := kinds.find(row.kind) else {
        unreachable("a claim takes only kinds the program has");
    };
    let id := s64.(row.id);
    let object := context.live.open(&RUNNING, f"{row.kind} {id}");
    defer context.live.close(object);
    context.live.set(object, 0, row.attempts);
    context.live.capacity_set(object, 0, row.attempts_max);
    context.live.link_set(object, 0, hand.on);

    // A tag of the thread that queued it leads from its log lines to these.
    let tag_before := arena.print(memory, context.log.tag())!;
    log.tag_set(if row.tag.count > 0 { row.tag } else { f"{row.kind} {id}" });
    defer log.tag_set(tag_before);
    // The claim wrote it.
    let parent := trace.Parent.parse(row.trace_run).or(trace.Parent.create());

    let started := context.clock.elapsed();
    let mut run := switch run_read(hand, row) {
        case .value(run) { run }
        case .error(failure) {
            if model.is_database_lost(&failure) {
                return .error(failure);
            }
            return attempt_aside(hand, &row, f"what is recorded of it: {failure.message}");
        }
    };
    context.live.set(object, 1, run.records.count);
    with context.tracing.parent = .some(parent) {
        log.debug("an attempt begins", .{ kind = row.kind, id, attempt = row.attempts, waited = waited_of(&row) });
        // What the job allocates goes with the attempt, and no two threads push into one arena.
        let mut result := with_memory(kind, &mut run);
        if queue.connection.is_in_transaction() {
            // The outcome would only be a savepoint in it, and lost with it.
            while queue.connection.is_in_transaction() limit none {
                queue.connection.rollback();
            }
            result = .error(run.attempt.refuse("it began a transaction and never ended it"));
        }
        let ran := context.clock.elapsed() - started;
        log.histogram("workflow.attempt.seconds", ran.seconds());
        if let .error(failure) := &result {
            context.live.failed(object, f"{failure.name}: {failure.message}");
        }
        if let .error(failure) := outcome_write(&mut run, kind, &result, ran) {
            if model.is_database_lost(&failure) {
                return .error(failure);
            }
            return attempt_aside(hand, &row, f"its outcome: {failure.name}: {failure.message}");
        }
    }
};

const run_read := fn(hand: *Hand, row: JobRow) -> Result(runs.Run, error.Error) {
    let argument := model.value_get(&hand.queue.store, hand.memory, row.id, .argument)!;
    return runs.Run.create(.{ queue = hand.queue, job = row, argument, memory = hand.memory });
};

const with_memory := fn(kind: *kinds.Kind, run: *mut runs.Run) -> Result(Slice(*u8), error.Error) {
    with context.allocator = run.attempt.memory {
        return called(kind, run);
    }
};

/// The code of a workflow draws the same numbers at every continuation.
pub const called := fn(kind: *kinds.Kind, run: *mut runs.Run) -> Result(Slice(*u8), error.Error) {
    if not kind.is_workflow {
        return @trace("workflow.job") { kinds.call(kind.position, run) };
    }
    with context.random = runs.stream_of(run.attempt.job.token) {
        return @trace("workflow.run") { kinds.call(kind.position, run) };
    }
};

const waited_of := fn(row: *JobRow) -> time.Duration {
    return row.started.or(row.run_at).since(row.run_at).or(.{});
};

/// Everything the end of an attempt changes, in one transaction. Where the database stays busy the outcome is lost, the
/// lease runs out and the job runs again, which "at least once" allows.
const outcome_write := fn(
    run: *mut runs.Run,
    kind: *kinds.Kind,
    result: *Result(Slice(*u8), error.Error),
    ran: time.Duration,
) -> Result(void, error.Error) {
    let connection := run.attempt.queue.connection;
    let mut tries: u32 = 1;
    loop limit iterations OUTCOME_TRIES {
        let written := connection.transaction(
            fn[run, kind, result, ran]() -> Result(b8, error.Error) { return outcome_put(run, kind, result, ran); },
        );
        switch written {
            case .value(is_held) {
                if not is_held {
                    log.count("workflow.lease_lost", 1);
                    log.warn(
                        "another worker took a job, and this attempt changes nothing",
                        .{ id = s64.(run.attempt.job.id) },
                    );
                }
                return .value(.{});
            }
            case .error(failure) {
                if failure.name != "busy" or tries == OUTCOME_TRIES {
                    return .error(failure);
                }
                tries += 1;
            }
        }
    }
};

/// False where the job is another worker's now.
const outcome_put := fn(
    run: *mut runs.Run,
    kind: *kinds.Kind,
    result: *Result(Slice(*u8), error.Error),
    ran: time.Duration,
) -> Result(b8, error.Error) {
    let store := &run.attempt.queue.store;
    let id := run.attempt.job.id;
    queues.kind_count(store, kind.name, .{ ran })!;
    if run.attempt.halt is .settled {
        return .value(true);
    }
    let now := context.clock.now();
    let .some(is_cancel_asked) := run.attempt.lease_take(now)! else {
        return .value(false);
    };
    let mut row := model.job_get(store, context.temporary, id)!;
    let reason := switch run.attempt.halt {
        // What went wrong first, whatever the function made of it.
        case .failed(said) { said }
        case .lease_lost { "lease_lost" }
        case _ {
            switch result {
                case .value(_) { "" }
                case .error(failure) { f"{failure.name}: {failure.message}" }
            }
        }
    };
    switch run.attempt.halt {
        case .none {
            if let .value(value) := result {
                if run.position < run.records.count {
                    let next := &run.records[run.position];
                    let ends := f"the code ends after {run.position} steps, and step {run.position} is recorded";
                    let difference := f"{ends} as `{next.name}`, {next.sort}, version {next.version}";
                    changed_put(store, &mut row, difference, ran, now)!;
                    return .value(true);
                }
                if value.count > 0 {
                    model.value_put(store, id, .result, 0, *value)!;
                }
                queues.end(store, &mut row, .done, "", now)!;
                return .value(true);
            }
        }
        case .changed(difference) {
            changed_put(store, &mut row, difference, ran, now)!;
            return .value(true);
        }
        case .refused(refusal) {
            queues.failure_put(store, &mut row, refusal, ran)!;
            queues.end(store, &mut row, .dead, refusal, now)!;
            return .value(true);
        }
        case .cancelled {
            queues.end(store, &mut row, .cancelled, f"{row.last_error}", now)!;
            return .value(true);
        }
        // A lost lease that is held after all was a failure to renew it.
        case .failed(_), .lease_lost {}
        case .settled, .replaced(_), .history_ended {
            unreachable("the first returned above, and a replay writes no outcome");
        }
    }
    queues.failure_put(store, &mut row, reason, ran)!;
    if is_cancel_asked {
        queues.end(store, &mut row, .cancelled, f"{row.last_error}", now)!;
        return .value(true);
    }
    if row.attempts >= row.attempts_max {
        queues.end(store, &mut row, .dead, reason, now)!;
        return .value(true);
    }
    let wait := kind.policy.wait_after(row.attempts);
    queues.wait_put(&mut row, .retry, "", queues.later(now, wait), now);
    row.last_error = text.truncate(reason, model.ERROR_BYTES_MAX);
    store.workflow_jobs.update(&mut row, model.JOB_MOVED)!;
    queues.kind_count(store, kind.name, .{ retried = 1 })!;
    log.count("workflow.retried", 1);
    log.warn("an attempt failed", .{ kind = row.kind, id = s64.(id), attempt = row.attempts, wait, reason });
    return .value(true);
};

const changed_put := fn(
    store: *Store,
    row: *mut JobRow,
    difference: String,
    ran: time.Duration,
    now: time.Instant,
) -> Result(void, error.Error) {
    queues.failure_put(store, row, difference, ran)!;
    queues.kind_count(store, row.kind, .{ changed = 1 })!;
    log.count("workflow.changed", 1);
    log.error("a run's code and its history differ", .{ kind = row.kind, id = s64.(row.id), difference });
    if row.is_cancel_asked {
        return queues.end(store, row, .cancelled, f"{row.last_error}", now);
    }
    queues.release(row);
    row.state = .changed;
    row.waits_for = .person;
    row.last_error = text.truncate(difference, model.ERROR_BYTES_MAX);
    store.workflow_jobs.update(row, model.JOB_MOVED)!;
};

// Sweeping: what no attempt is there to do.

const Held := struct {
    id: JobId;
    /// The earliest there is where nobody will come back for it.
    end: time.Instant;
};

/// The jobs that count as running and that no living thread of this worker is at. As many rows are read as run.
const held_read := fn(hand: *Hand, now: time.Instant) -> Result(Slice(*Held), error.Error) {
    let mut held := list.DynamicArray(Held).create(context.temporary);
    let running := hand.queue.store.all(
        context.temporary,
        sql"select id, leased, lease_end, program from workflow_jobs where state = {State.running}",
    )!;
    let program := model.program_name();
    for row in running {
        let is_at_work := if let .some(crew) := hand.crew { crew.is_at_work(row.id) } else { false };
        if is_at_work {
            continue;
        }
        let end := if is_lost(row.program, row.leased, now, program) { time.EPOCH } else { row.lease_end.or(now) };
        _ = held.push(.{ id = row.id, end })!;
    }
    return .value(held.items);
};

/// Left by an earlier run of the program, or leased by a clock that ran ahead, whose end may be years away.
const is_lost := fn(program: String, leased: time.Instant, now: time.Instant, this_program: String) -> b8 {
    return program != this_program or leased > queues.later(now, model.CLOCK_SLACK);
};

const Found := struct {
    lapsed: JobId[];
    /// `JobRow.look_at` has come.
    looked_at: Slice(*JobId);
    /// Their wait was written in what is now the future.
    ahead: Slice(*JobId);
    schedules: String[];
};

const Found.is_empty := fn(found: *Found) -> b8 {
    let rows := found.lapsed.items.count + found.looked_at.count + found.ahead.count;
    return rows + found.schedules.items.count == 0;
};

const sweep_find := fn(hand: *Hand, now: time.Instant) -> Result(Found, error.Error) {
    let memory := context.temporary;
    let store := &hand.queue.store;
    let latest := queues.later(now, model.CLOCK_SLACK);
    let mut found := Found.{ lapsed = .create(memory), looked_at = .{}, ahead = .{}, schedules = .create(memory) };
    for row in held_read(hand, now)! {
        if row.end <= now {
            _ = found.lapsed.push(row.id)!;
        }
    }
    found.looked_at = ids_of(
        store.all(
            memory,
            sql"select id from workflow_jobs where look_at <= {now} order by look_at limit {SWEEP_ROWS}",
        )!,
    )!;
    found.ahead = ids_of(
        store.all(
            memory,
            sql"select id from workflow_jobs where wait_from > {latest} order by wait_from limit {SWEEP_ROWS}",
        )!,
    )!;
    // Only what the look needs, so one row that cannot be read stops no other.
    for row in store.all(memory, sql"select name, kind from workflow_schedules where next <= {now} order by next")! {
        if kinds.find(row.kind) is .some(_) {
            _ = found.schedules.push(row.name)!;
        }
    }
    return .value(found);
};

const ids_of := fn(rows: Slice(*$Row)) -> Result(Slice(*JobId), error.Error) {
    let mut ids := list.DynamicArray(JobId).create(context.temporary);
    for row in rows {
        _ = ids.push(row.id)!;
    }
    return .value(ids.items);
};

/// Does what is due until nothing is, each row in a transaction of its own, which looks again. A row that fails is set
/// aside, so it keeps no other from its turn, and only a database that fails ends the sweep.
const sweep := fn(hand: *Hand) -> Result(void, error.Error) {
    loop limit iterations SWEEP_ROUNDS {
        let found := sweep_find(hand, context.clock.now())!;
        if found.is_empty() {
            return .value(.{});
        }
        @trace("workflow.sweep") {
            for id in found.lapsed.items {
                row_sweep(hand.queue, *id, lapse)!;
            }
            for id in found.looked_at {
                row_sweep(hand.queue, *id, queues.settle)!;
            }
            for id in found.ahead {
                row_sweep(hand.queue, *id, queues.time_right)!;
            }
            for name in found.schedules.items {
                schedule_sweep(hand.queue, *name)!;
            }
        }
    }
    log.warn("a sweep left something for the next one", .{ rounds = SWEEP_ROUNDS });
};

const schedule_sweep := fn(queue: *queues.Queue, name: String) -> Result(void, error.Error) {
    let store := &queue.store;
    let fired := queue.connection.transaction(
        fn[store, name]() -> Result(void, error.Error) { queues.schedule_fire(store, name, context.clock.now())!; },
    );
    if let .error(failure) := fired {
        if model.is_database_lost(&failure) {
            return .error(failure);
        }
        log.error("a schedule did not fire", .{ schedule = name, failure });
        let next := queues.later(context.clock.now(), SCHEDULE_WAIT);
        queues.schedule_put_off(store, name, f"{failure.name}: {failure.message}", next)!;
    }
};

const row_sweep := fn(
    queue: *queues.Queue,
    id: JobId,
    $change: fn(store: *Store, row: *mut JobRow, now: time.Instant) -> Result(void, error.Error),
) -> Result(void, error.Error) {
    let store := &queue.store;
    let swept := queue.connection.transaction(
        fn[store, id]() -> Result(void, error.Error) {
            let mut row := model.job_get(store, context.temporary, id)!;
            change(store, &mut row, context.clock.now())!;
        },
    );
    let .error(failure) := swept else {
        return .value(.{});
    };
    if model.is_database_lost(&failure) {
        return .error(failure);
    }
    set_aside(store, id, f"{failure.name}: {failure.message}")!;
};

/// The worker died or slept, or its program ended. The attempt counts, so a job that kills its process is dead in the
/// end.
const lapse := fn(store: *Store, row: *mut JobRow, now: time.Instant) -> Result(void, error.Error) {
    let is_over := row.lease_end.or(now) <= now;
    if row.state != .running or not (is_over or is_lost(row.program, row.leased, now, model.program_name())) {
        return .value(.{});
    }
    let reason := if row.program != model.program_name() {
        f"lease_lost: the program of {row.holder} ended in attempt {row.attempts}"
    } else {
        f"lease_lost: {row.holder} did not renew attempt {row.attempts} within {row.lease}"
    };
    queues.kind_count(store, row.kind, .{ lapsed = 1 })!;
    log.count("workflow.lapsed", 1);
    log.warn("a job lost its worker", .{ kind = row.kind, id = s64.(row.id), holder = row.holder, reason });
    queues.failure_put(store, row, reason, row.leased.since(row.started.or(row.leased)).or(.{}))!;
    if row.is_cancel_asked {
        return queues.end(store, row, .cancelled, f"{row.last_error}", now);
    }
    if row.attempts >= row.attempts_max {
        return queues.end(store, row, .dead, reason, now);
    }
    queues.wait_put(row, .turn, "", now, now);
    row.last_error = reason;
    store.workflow_jobs.update(row, model.JOB_MOVED)!;
};

/// The next time at which something is to do that no commit tells of.
const next_due := fn(hand: *Hand) -> Result(time.Instant, error.Error) {
    let store := &hand.queue.store;
    let now := context.clock.now();
    let mut next := switch turn_find(store, hand.options, now)! {
        case .now(_) { return .value(now); }
        case .later(first) { first }
    };
    for row in held_read(hand, now)! {
        next = math.min(next, row.end);
    }
    let looked_at := store.first(
        context.temporary,
        sql"select look_at from workflow_jobs where look_at is not null order by look_at limit 1",
    )!;
    if let .some(row) := looked_at {
        next = math.min(next, row.look_at.or(next));
    }
    for row in store.all(context.temporary, sql"select kind, next from workflow_schedules order by next")! {
        if kinds.find(row.kind) is .some(_) {
            next = math.min(next, row.next);
            break;
        }
    }
    return .value(math.max(next, now));
};

/// What has time: counts on the clock that ages ended jobs, brings the schedules of the tags into the table, lets runs
/// that stopped at a change go on under a higher version, and deletes what ended longer ago than `keep`. Each is a
/// transaction of its own, and what fails for a reason of its own holds up none of the others.
pub const tend := fn(queue: *queues.Queue, options: *RunOptions) -> Result(void, error.Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let store := &queue.store;
    let lived := queue.connection.transaction(
        fn[store]() -> Result(time.Duration, error.Error) { return clock_move(store); },
    )!;
    queues.schedules_tend(queue)!;
    for kind in kinds.KINDS {
        let moved := queue.connection.transaction(
            fn[store, kind]() -> Result(void, error.Error) { kind_tend(store, kind)!; },
        );
        if let .error(failure) := moved {
            if model.is_database_lost(&failure) {
                return .error(failure);
            }
            log.error("a kind was not tended", .{ kind = kind.name, failure });
        }
    }
    prune(store, lived.nanoseconds() - math.max(options.keep, .{}).nanoseconds())!;
};

/// `ClockRow.lived` goes on by what the monotonic clock did since it was last moved. Where that one began anew, at a
/// start of the machine, all it shows has passed since, so it is never more than what really passed.
const clock_move := fn(store: *Store) -> Result(time.Duration, error.Error) {
    let monotonic := context.clock.monotonic();
    let found := store.first(context.temporary, sql"select lived, monotonic from workflow_clock where name = 'queue'")!;
    let mut lived: time.Duration = .{};
    if let .some(row) := found {
        let is_same_start := row.monotonic >= time.Duration.{} and row.monotonic <= monotonic;
        let passed := if is_same_start { monotonic - row.monotonic } else { monotonic };
        lived = math.max(row.lived, .{}).add_saturate(passed);
    }
    _ = store.execute(
        sql"insert into workflow_clock (name, lived, monotonic) values ('queue', {lived}, {monotonic})
            on conflict (name) do update set lived = excluded.lived, monotonic = excluded.monotonic",
    )!;
    return .value(lived);
};

const kind_tend := fn(store: *Store, kind: *kinds.Kind) -> Result(void, error.Error) {
    queues.kind_count(store, kind.name, .{ version = kind.version })!;
    if kind.is_workflow {
        let now := context.clock.now();
        let moved := store.execute(
            sql"update workflow_jobs set state = {State.pending}, waits_for = {model.Waits.turn}, run_at = {now},
                wait_from = {now}, look_at = deadline, attempts = 0
                where state = {State.changed} and kind = {kind.name} and version_run < {kind.version}
                and is_cancel_asked = {false}",
        )!;
        if moved > 0 {
            log.info("changed runs go on under a new version", .{ kind = kind.name, version = kind.version, moved });
        }
    }
};

/// Deletes what ended before `lived_before` on the queue's own clock, in nanoseconds. A child stays while its parent is
/// there and may still ask for it, and an undo while its run has not ended.
const prune := fn(store: *Store, lived_before: s64) -> Result(void, error.Error) {
    if lived_before <= 0 {
        return .value(.{});
    }
    let oldest := time.nanoseconds(lived_before);
    loop limit iterations PRUNE_ROUNDS {
        let pruned := store.execute(
            sql"delete from workflow_jobs where id in (
                select j.id from workflow_jobs j where j.aged_from < {oldest}
                and not exists (select 1 as one from workflow_jobs p where p.id = j.parent and p.state <> {State.done})
                and not exists (select 1 as one from workflow_jobs u where u.id = j.undoes and u.ended is null)
                order by j.aged_from limit {SWEEP_ROWS})",
        )!;
        log.count("workflow.pruned", pruned);
        if pruned < SWEEP_ROWS {
            return .value(.{});
        }
    }
};

/// Does what is due: what others left, and then at most one attempt.
const run_next := fn(hand: *Hand) -> Result(?JobId, error.Error) {
    if hand.queue.connection.is_in_transaction() {
        return .error(error.create(.in_transaction, "a job runs outside a transaction, and this connection is in one"));
    }
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    sweep(hand)!;
    let .some(row) := claim(hand)! else {
        return .value(.none);
    };
    if let .some(crew) := hand.crew {
        crew.take(hand.index, &row);
    }
    defer {
        if let .some(crew) := hand.crew {
            crew.leave(hand.index);
        }
    }
    attempt_run(hand, row)!;
    return .value(.some(row.id));
};

pub const run_next_here := fn(queue: *queues.Queue, options: *RunOptions) -> Result(?JobId, error.Error) {
    let mut memory := arena.Arena.create(.{ name = "job attempt", capacity_bytes = ATTEMPT_BYTES_MAX })!;
    defer memory.destroy();
    let holder := arena.print(&mut memory, f"process {context.environment.process_id}, {context.thread.name}")!;
    return run_next(&.{ queue, options, holder, memory = &mut memory });
};

pub const next_due_here := fn(queue: *queues.Queue, options: *RunOptions) -> Result(time.Instant, error.Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    return next_due(&.{ queue, options, holder = "", memory = context.temporary });
};

// Threads.

pub const WorkerOptions := struct {
    /// Beside them one more renews the leases of what they run, and one tends the queue and shows it, however long a job
    /// takes.
    threads: u32 = 4;
    /// Jobs shown one by one in `context.live`, those that wait, run or are dead.
    listed: u32 = 1000;
    /// What the jobs find in `context`, `context.for_thread(.{}, State.{ ... })`. `.none` is the caller's effects and
    /// nothing else.
    context: ?contexts.Context = .none;
    run: RunOptions = .{};
};

const WORKER: live.Kind = .{
    name = "worker thread",
    numbers = .{ .{ name = "attempts" }, .{ name = "failures" } },
    states = .{ "waiting", "working", "without its database" },
};
const ATTEMPTS: u64 = 0;
const FAILURES: u64 = 1;
const WAITING: u64 = 0;
const WORKING: u64 = 1;
const BROKEN: u64 = 2;

@synchronizes
const Shared := struct {
    memory: arena.Arena;
    database: db.Database;
    options: WorkerOptions;
    crew: Crew;
    /// One for each thread that runs jobs, and the last for the one that keeps the queue. They stay here, where `end`
    /// reaches them, until those are joined.
    changes: Slice(*mut db.Subscription) = .{};
    is_stopping: atomic.Atomic(b8) = .{};
    threads: Slice(*mut thread.Thread);
    /// Those that began, which `stop` joins.
    count: u64 = 0;
    object: live.Object = .{};
};

const POOL: live.Kind = .{ name = "worker", numbers = .{ .{ name = "threads" } }, states = .{ "running", "stopping" } };

/// Every thread may hold it, and a copy is the same one. Whoever started it stops it once.
@synchronizes
pub const Worker := struct {
    shared: *mut Shared;
    object: live.Object;
};

/// Of a thread that runs no jobs, by its name.
const HELPER: live.Kind = .{
    name = "worker helper",
    numbers = .{ .{ name = "failures" } },
    states = .{ "working", "without its database" },
};

/// Runs the program's jobs on threads with a connection each. The database outlives it.
pub const Worker.start := fn(
    database: db.Database,
    options: WorkerOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Worker, error.Error)
requires options.threads > 0 and options.threads <= THREADS_MAX
{
    if database.path() == ":memory:" {
        let message := "a database in memory has one connection; call `Queue.run_next` on its thread";
        return .error(error.create(.in_memory, message));
    }
    let mut memory := arena.Arena.create(.{ name = "worker", capacity_bytes = CONNECTION_BYTES_MAX }, site)!;
    let shared := switch memory.push_uninitialized(Shared, 1) {
        case .value(room) { room.start }
        case .error(failure) {
            memory.destroy();
            return .error(failure);
        }
    };
    // Moved into its own memory, from where alone it is used and destroyed.
    let guard := thread.Lock.create("worker's jobs", site);
    *shared = .{ memory, database, options, crew = .{ guard, claimed = .{} }, threads = .{} };
    defer(.error) shared.free();
    shared.options.run.only = names_copy(&mut shared.memory, options.run.only)!;
    let claimed := shared.memory.push_uninitialized(?Claimed, options.threads)!;
    for index in 0 .. claimed.count {
        claimed[index] = .none;
    }
    shared.crew.claimed = claimed;
    let changes := shared.memory.push_uninitialized(db.Subscription, u64.(options.threads) + 1)!;
    for index in 0 .. changes.count {
        changes[index] = database.subscribe()!;
    }
    shared.changes = changes;
    let helpers: String[2] = .{ "worker leases", "worker keeper" };
    shared.threads = shared.memory.push_uninitialized(thread.Thread, u64.(options.threads) + helpers.count)!;
    shared.object = context.live.open(&POOL, database.path(), site);
    defer(.error) shared.end(site);
    for index in 0 .. shared.threads.count {
        shared.threads[index] = thread.start(
            .{
                name = if index < options.threads { f"worker {index}" } else { helpers[index - options.threads] },
                context = options.context.or(context.for_thread(.{})),
            },
            fn[shared, index]() {
                let threads := u64.(shared.options.threads);
                if index < threads {
                    let object := context.live.open(&WORKER, f"worker {index}");
                    defer context.live.close(object);
                    sessions_run(
                        shared,
                        object,
                        FAILURES,
                        BROKEN,
                        fn[shared, index, object]() jobs_run(shared, index, object),
                    );
                } else {
                    let object := context.live.open(&HELPER, context.thread.name);
                    defer context.live.close(object);
                    let is_keeper := index > threads;
                    sessions_run(
                        shared,
                        object,
                        0,
                        1,
                        fn[shared, object, is_keeper]() if is_keeper {
                            queue_keep(shared, object)
                        } else {
                            leases_keep(shared, object)
                        },
                    );
                }
            },
            site,
        )!;
        shared.count += 1;
        context.live.add(shared.object, 0);
    }
    return .value(.{ shared, object = shared.object });
};

const names_copy := fn(memory: *mut arena.Arena, names: Slice(*String)) -> Result(Slice(*String), error.Error) {
    let copies := memory.push_uninitialized(String, names.count)!;
    for index in 0 .. names.count {
        if kinds.find(names[index]) is .none {
            return .error(error.create(.missing, f"no kind of this program is called `{names[index]}`"));
        }
        copies[index] = arena.print(memory, names[index])!;
    }
    return .value(copies);
};

/// Its arena lies in the memory it gives back, so it is taken out first.
const Shared.free := fn(shared: *mut Shared) {
    shared.crew.guard.destroy();
    let mut memory := shared.memory;
    memory.destroy();
};

const Shared.end := fn(shared: *mut Shared, site: meta.Location) {
    shared.is_stopping.store(true, .release);
    shared.crew.ring();
    for index in 0 .. shared.changes.count {
        shared.changes[index].stop();
    }
    for index in 0 .. shared.count {
        shared.threads[index].join(site);
    }
    context.live.close(shared.object, site);
};

/// Lets every thread end the attempt it is in. What it did not begin stays queued.
#resource.Release
pub const Worker.stop := fn(worker: Worker, site: meta.Location = meta.caller()) {
    context.live.state_set(worker.object, 1);
    let shared := worker.shared;
    shared.end(site);
    shared.free();
};

/// Runs `session` until the worker stops, and anew after its database failed. The lease of what it had runs out, and
/// another attempt follows.
const sessions_run := fn(
    shared: *mut Shared,
    object: live.Object,
    failures: u64,
    broken: u64,
    $session: fn() -> Result(void, error.Error),
) {
    while not shared.is_stopping.load(.acquire) limit none {
        if let .error(failure) := session() {
            log.count("workflow.worker.failures", 1);
            log.error(
                "a worker's thread lost its database and begins anew",
                .{ thread = context.thread.name, failure },
            );
            context.live.add(object, failures);
            context.live.failed(object, f"{failure.name}: {failure.message}");
            context.live.state_set(object, broken);
            context.clock.sleep(FAILURE_WAIT);
        }
    }
};

/// Gives `body` a queue on a connection of its own, and memory that lives as long.
const connected := fn(
    shared: *mut Shared,
    $body: fn(queue: *queues.Queue, memory: *mut arena.Arena) -> Result(void, error.Error),
) -> Result(void, error.Error) {
    let mut memory := arena.Arena.create(.{ name = "worker connection", capacity_bytes = CONNECTION_BYTES_MAX })!;
    defer memory.destroy();
    // The allocator a thread starts with is its parent's, and an arena takes pushes from one thread only.
    with context.allocator = &mut memory {
        let connection := shared.database.connect(&mut memory)!;
        defer connection.close();
        let queue := queues.Queue.open(connection)!;
        defer queue.close();
        return body(&queue, &mut memory);
    }
};

/// Renews the leases of what the other threads run, so a job is taken from a thread that is gone and not from one that is
/// slow.
const leases_keep := fn(shared: *mut Shared, object: live.Object) -> Result(void, error.Error) {
    return connected(
        shared,
        fn[shared, object](queue, _) -> Result(void, error.Error) {
            context.live.state_set(object, 0);
            let crew := &mut shared.crew;
            loop limit none {
                // Read before the jobs are, so one that is taken in between ends the wait.
                let turn := crew.turn.load(.acquire);
                if shared.is_stopping.load(.acquire) {
                    return .value(.{});
                }
                let mark := context.temporary.scope_begin();
                defer context.temporary.scope_end(mark);
                let next := switch crew.renew(&queue.store) {
                    case .value(next) { next }
                    case .error(failure) {
                        if failure.name != "busy" {
                            return .error(failure);
                        }
                        log.warn("the database is busy, and leases are renewed later", .{ failure });
                        .some(RENEWAL_WAIT)
                    }
                };
                let timeout := next.map(fn(left) convert.saturate(u64, left.nanoseconds()));
                _ = context.threads.wait(&crew.turn, turn, timeout);
            }
        },
    );
};

/// Tends the queue and brings the board up to it.
const queue_keep := fn(shared: *mut Shared, object: live.Object) -> Result(void, error.Error) {
    return connected(
        shared,
        fn[shared, object](queue, memory) -> Result(void, error.Error) {
            context.live.state_set(object, 0);
            let options := &shared.options;
            let changes := &mut shared.changes[u64.(options.threads)];
            let mut board := inspect.Board.create(memory);
            defer board.close();
            let mut tended: ?time.Duration = .none;
            let mut shown: ?time.Duration = .none;
            // Something was committed since the board was brought up to it.
            let mut is_stale := true;
            while not shared.is_stopping.load(.acquire) limit none {
                let mark := context.temporary.scope_begin();
                defer context.temporary.scope_end(mark);
                let now := context.clock.elapsed();
                if is_due(tended, TEND_EVERY, now) {
                    kept(tend(queue, &options.run), "the queue was not tended")!;
                    tended = .some(now);
                    is_stale = true;
                }
                if is_stale and is_due(shown, inspect.BOARD_EVERY, now) {
                    kept(board.refresh(&queue.store, options.listed), "the jobs are not shown")!;
                    shown = .some(now);
                    is_stale = false;
                }
                let until_tend := TEND_EVERY - (now - tended.or(now));
                let until_shown := inspect.BOARD_EVERY - (now - shown.or(now));
                if changes_wait(changes, if is_stale { math.min(until_tend, until_shown) } else { until_tend }) {
                    is_stale = true;
                }
            }
        },
    );
};

/// A row that cannot be read or a busy database is told and tried again when it is due. A database that is gone ends the
/// session.
const kept := fn(done: Result(void, error.Error), complaint: String) -> Result(void, error.Error) {
    if let .error(failure) := done {
        if model.is_database_lost(&failure) and failure.name != "busy" {
            return .error(failure);
        }
        log.error("the keeper of a queue goes on", .{ complaint, failure });
    }
};

const jobs_run := fn(shared: *mut Shared, index: u64, object: live.Object) -> Result(void, error.Error) {
    return connected(
        shared,
        fn[shared, index, object](queue, memory) -> Result(void, error.Error) {
            let mut work := arena.Arena.create(.{ name = "job attempt", capacity_bytes = ATTEMPT_BYTES_MAX })!;
            defer work.destroy();
            let hand := Hand.{
                queue,
                options = &shared.options.run,
                holder = arena.print(memory, f"process {context.environment.process_id}, worker {index}")!,
                memory = &mut work,
                on = object,
                crew = .some(&mut shared.crew),
                index,
            };
            while not shared.is_stopping.load(.acquire) limit none {
                let mark := context.temporary.scope_begin();
                defer context.temporary.scope_end(mark);
                context.live.state_set(object, WORKING);
                let ran := switch run_next(&hand) {
                    case .value(ran) { ran }
                    case .error(failure) {
                        // Another thread holds the database for longer than `busy_timeout`. The connection is as good as
                        // before.
                        if failure.name != "busy" {
                            return .error(failure);
                        }
                        log.warn("the database is busy, and a worker looks again", .{ failure });
                        .none
                    }
                };
                work.reset();
                if ran is .some(_) {
                    context.live.add(object, ATTEMPTS);
                    continue;
                }
                context.live.state_set(object, WAITING);
                let due := next_due(&hand)!.since(context.clock.now()).or(TEND_EVERY);
                _ = changes_wait(&mut shared.changes[index], math.min(TEND_EVERY, due));
            }
        },
    );
};

const is_due := fn(last: ?time.Duration, every: time.Duration, now: time.Duration) -> b8 {
    return if let .some(before) := last { now - before >= every } else { true };
};

/// Until the tables of the queue changed, which gives true, `longest` passed, or the worker stops.
const changes_wait := fn(changes: *mut db.Subscription, longest: time.Duration) -> b8 {
    let end := context.clock.elapsed() + longest;
    loop limit none {
        let is_ours := switch changes.wait(end - context.clock.elapsed()) {
            case .none, .some(.stopped) { return false; }
            case .some(.missed(_)) { true }
            case .some(.change(change)) {
                let table := change.table();
                table == "workflow_jobs" or table == "workflow_kinds" or table == "workflow_schedules"
            }
        };
        if is_ours {
            // One look answers all that came with it.
            while changes.next() is .some(_) limit none {}
            return true;
        }
    }
};
