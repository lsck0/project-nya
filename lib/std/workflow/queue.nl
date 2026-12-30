//! What is queued, and every step of a job from one state to the next. Each runs in one immediate transaction of the
//! connection, or in a savepoint of the caller's, so whoever else looks sees the state before it or after it.
//!
//! What follows from the end of a job, its counters, the wake of its parent, the cancelling of its children and the next
//! undo, is written or marked by `JobRow.look_at` in the transaction that ends it. No crash comes between them. What is
//! marked a sweep does, `settle`, one row and one transaction at a time, so a row that cannot be read or a tree of any
//! shape stops nobody but itself.
scope queue;

const arena := scope "std/arena";
const convert := scope "std/convert";
const db := scope "std/db";
const digest := scope "std/crypto/hash";
const encoding := scope "std/encoding";
const error := scope "std/error";
const inspect := scope "std/workflow/inspect";
const iter := scope "std/iter";
const kinds := scope "std/workflow/kind";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const model := scope "std/workflow/model";
const orm := scope "std/orm";
const schedules := scope "std/workflow/schedule";
const text := scope "std/text";
const time := scope "std/time";
const workers := scope "std/workflow/worker";
const .{ FailureRow, JobId, JobRow, KindRow, ScheduleRow, State, Store, UndoRow, Waits, sql } := model;

/// How deep children have children.
pub const DEPTH_MAX: u32 = 32;

/// Where a counter stops.
const COUNT_MAX: s64 = s64.maximum / 2;

const AT_ONCE := time.EPOCH;

/// One for each connection, and for its thread alone.
pub const Queue := struct {
    connection: db.Connection;
    store: Store;
};

/// Brings the tables to the models. The connection stays the caller's to close.
pub const Queue.open := fn(
    connection: db.Connection,
    site: meta.Location = meta.caller(),
) -> Result(Queue, error.Error) {
    return .value(.{ connection, store = Store.open(connection, .{}, site)! });
};

#resource.Release
pub const Queue.close := fn(queue: *Queue) {
    queue.store.close();
};

// Queueing.

pub const Debounce := struct {
    key: String;
    /// It runs once nothing was pushed under the key for this long, with the last argument.
    wait: time.Duration;
    /// It runs this long after the first push at the latest.
    longest: ?time.Duration = .none;
};

/// Keys are each kind's own.
pub const Unique := union {
    no;
    /// While a job with the key has not ended, another push does nothing.
    keep: String;
    /// The same, but until it first begins it takes the new argument and time.
    replace: String;
    debounce: Debounce;
};

pub const PushOptions := struct {
    /// It runs at once without this and `delay`.
    at: ?time.Instant = .none;
    delay: ?time.Duration = .none;
    /// A job that is not running then expires, a run between its steps too, whose undos follow.
    deadline: ?time.Instant = .none;
    unique: Unique = .no;
    /// The policy's where `.none`, as the two below.
    priority: ?s32 = .none;
    attempts: ?u32 = .none;
    lease: ?time.Duration = .none;
};

pub const Pushed := struct {
    id: JobId;
    /// False where `unique` found the job that is there already.
    is_new: b8;
};

/// Queues `target`. Inside a transaction of the connection it is part of that: the job is there exactly when the
/// transaction commits. Inside a workflow `Run.child` is the call to use, or this one in a `Run.transact`.
pub const Queue.push := fn(
    queue: *Queue,
    $target: meta.Declaration,
    argument: kinds.ArgumentOf(target) = meta.default(kinds.ArgumentOf(target)),
    options: PushOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Pushed, error.Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let argument_written := model.value_write(context.temporary, argument)!;
    let mut wanted := Wanted.of(kinds.of(target), argument_written);
    wanted.options = options;
    return queue.connection.transaction(
        fn[queue, wanted]() -> Result(Pushed, error.Error) {
            return enqueue(&queue.store, &wanted, context.clock.now());
        },
        site,
    );
};

/// A job to be, whoever asks for it.
pub const Wanted := struct {
    kind: String;
    version: u32 = 0;
    policy: kinds.Policy = .{};
    argument: Slice(*u8);
    options: PushOptions = .{};
    /// Derived from its parent's where it has one, so a parent that asks twice asks for the same job.
    token: String = "";
    parent: ?*JobRow = .none;
    parent_step: String = "";
    parent_position: u32 = 0;
    undoes: ?JobId = .none;
};

pub const Wanted.of := fn(kind: *kinds.Kind, argument: Slice(*u8)) -> Wanted {
    return .{ kind = kind.name, version = kind.version, policy = kind.policy, argument };
};

/// By name, where the program may not have the kind.
const Wanted.named := fn(name: String, argument: Slice(*u8)) -> Wanted {
    return switch kinds.find(name) {
        case .some(kind): { Wanted.of(kind, argument) };
        case .none: { .{ kind = name, argument } };
    };
};

/// Inside a transaction.
pub const enqueue := fn(store: *Store, wanted: *Wanted, now: time.Instant) -> Result(Pushed, error.Error) {
    let options := &wanted.options;
    let policy := &wanted.policy;
    let run_at := moment_of(options, now)!;
    let attempts_max := options.attempts.or(policy.attempts);
    let lease := options.lease.or(policy.lease);
    if attempts_max == 0 or attempts_max > kinds.ATTEMPTS_MAX {
        return refused(.bad_options, f"`attempts` is 1 to {kinds.ATTEMPTS_MAX}");
    }
    if lease < time.seconds(1) or lease > time.hours(24) {
        return refused(.bad_options, "`lease` is a second to a day");
    }
    let mut depth: u32 = 0;
    if let .some(parent) := wanted.parent {
        if parent.depth >= DEPTH_MAX {
            return refused(.too_deep, f"children have children at most {DEPTH_MAX} deep");
        }
        depth = parent.depth + 1;
    }
    let key := match_key(&options.unique);
    if key.count > model.KEY_BYTES_MAX or (key.count == 0 and not (options.unique is .no)) {
        return refused(.bad_options, f"a key is 1 to {model.KEY_BYTES_MAX} bytes");
    }
    let mut row := JobRow.{
        kind = wanted.kind,
        version = wanted.version,
        // Its steps are to be those of the version that queued it, so an older program leaves it alone.
        version_run = wanted.version,
        token = if wanted.token.count > 0 { token_derived(wanted.token)! } else { token_draw()! },
        run_at,
        waits_for = if run_at > now { Waits.delay } else { Waits.turn },
        wait_from = .some(now),
        is_dated = options.at is .some(_),
        look_at = options.deadline,
        priority = options.priority.or(policy.priority),
        deadline = options.deadline,
        attempts_max,
        key,
        key_held = if key.count > 0 { .some(key_held(wanted.kind, key)) } else { .none },
        lease,
        parent = if let .some(parent) := wanted.parent { .some(parent.id) } else { .none },
        parent_step = wanted.parent_step,
        parent_position = wanted.parent_position,
        depth,
        undoes = wanted.undoes,
        trace = if let .some(parent) := &context.tracing.parent { f"{parent}" } else { "" },
        tag = context.log.tag(),
    };
    if let .debounce(debounce) := &options.unique {
        row.is_debounced = true;
        row.run_at = later(now, debounce.wait);
        row.waits_for = .delay;
        row.debounce_end = if let .some(longest) := debounce.longest { later(now, longest) } else { model.FAR };
        row.run_at = math.min(row.debounce_end, row.run_at);
        row.is_dated = false;
    }
    if let .some(held) := row.key_held {
        let filter := orm.where(JobRow, .key_held, .equal, held);
        if let .some(there) := store.workflow_jobs.first(context.temporary, filter)! {
            return met_again(store, &options.unique, there, &row, wanted.argument);
        }
    }
    store.workflow_jobs.insert(&mut row)!;
    if wanted.argument.count > 0 {
        model.value_put(store, row.id, .argument, 0, wanted.argument)!;
    }
    kind_count(store, row.kind, .{ queued = 1 })!;
    log.count("workflow.queued", 1);
    log.debug("a job was queued", .{ kind = row.kind, id = s64.(row.id), run_at = row.run_at });
    return .value(.{ id = row.id, is_new = true });
};

/// A push whose key another job holds.
const met_again := fn(
    store: *Store,
    unique: *Unique,
    found: JobRow,
    wanted: *JobRow,
    argument: Slice(*u8),
) -> Result(Pushed, error.Error) {
    let mut there := found;
    // Once it began, its argument is what the attempts work on.
    let is_untouched := there.state == .pending and there.claim == 0;
    let takes_over := switch unique {
        case .replace(_), .debounce(_): { is_untouched };
        case .no, .keep(_): { false };
    };
    if takes_over {
        // All of the second push but the end of its `longest`, which counts from the first.
        there.version = wanted.version;
        there.version_run = wanted.version_run;
        there.run_at = math.min(there.debounce_end, wanted.run_at);
        there.waits_for = wanted.waits_for;
        there.wait_from = wanted.wait_from;
        there.is_dated = wanted.is_dated;
        there.priority = wanted.priority;
        there.deadline = wanted.deadline;
        there.look_at = wanted.look_at;
        there.attempts_max = wanted.attempts_max;
        there.lease = wanted.lease;
        there.trace = wanted.trace;
        there.tag = wanted.tag;
        store.workflow_jobs.update(
            &mut there,
            .{
                .version,
                .version_run,
                .run_at,
                .waits_for,
                .wait_from,
                .is_dated,
                .priority,
                .deadline,
                .look_at,
                .attempts_max,
                .lease,
                .trace,
                .tag,
            },
        )!;
        model.value_put(store, there.id, .argument, 0, argument)!;
    }
    log.count("workflow.met_again", 1);
    return .value(.{ id = there.id, is_new = false });
};

/// No kind's name holds a `#`, so no two pairs make one text.
const key_held := fn(kind: String, key: String) -> String {
    return f"{kind}#{key}";
};

const match_key := fn(unique: *Unique) -> String {
    return switch unique {
        case .no: { "" };
        case .keep(key), .replace(key): { *key };
        case .debounce(debounce): { debounce.key };
    };
};

const moment_of := fn(options: *PushOptions, now: time.Instant) -> Result(time.Instant, error.Error) {
    if options.at is .some(_) and options.delay is .some(_) {
        return refused(.bad_options, "`at` and `delay` both say when");
    }
    if let .some(delay) := options.delay {
        return .value(later(now, delay));
    }
    return .value(options.at.or(now));
};

/// `FAR` where the sum is past what an instant holds.
pub const later := fn(now: time.Instant, wait: time.Duration) -> time.Instant {
    return now.add_checked(wait).or(model.FAR);
};

/// From the system and not from `context.random`, whose stream a workflow repeats.
const token_draw := fn() -> Result(String, error.Error) {
    let mut bytes: u8[16] = .{};
    context.entropy.fill(bytes[..])!;
    return .value(encoding.hex_encode(context.temporary, bytes[..])!);
};

/// As short as a drawn one, however deep the children are.
const token_derived := fn(from: String) -> Result(String, error.Error) {
    let sum := digest.sha256(from.bytes());
    return .value(encoding.hex_encode(context.temporary, sum.bytes[..16])!);
};

const refused := fn(name: $U, message: String) -> Result($T, error.Error) {
    return .error(error.create(name, message));
};

// The ways a job goes. Each of these runs inside a transaction, and `row` is as that transaction reads it.

/// What one change adds to the counters of a kind.
pub const Counted := struct {
    version: u32 = 0;
    queued: s64 = 0;
    attempts: s64 = 0;
    retried: s64 = 0;
    lapsed: s64 = 0;
    done: s64 = 0;
    dead: s64 = 0;
    expired: s64 = 0;
    cancelled: s64 = 0;
    changed: s64 = 0;
    reopened: s64 = 0;
    ran: time.Duration = .{};
};

/// Moves a kind's counters without reading its row, which another version of the program may have written, and stops
/// them where one more would not fit. The row is made where the kind has none.
pub const kind_count := fn(store: *Store, name: String, counted: Counted) -> Result(void, error.Error) {
    let ran_max := time.nanoseconds(COUNT_MAX);
    let ran := math.min(counted.ran, ran_max);
    _ = store.execute(
        sql"insert into workflow_kinds (name, version, is_paused, queued, attempts, retried, lapsed, done, dead, expired,
                cancelled, changed, reopened, ran)
            values ({name}, {counted.version}, {false}, {counted.queued}, {counted.attempts}, {counted.retried},
                {counted.lapsed}, {counted.done}, {counted.dead}, {counted.expired}, {counted.cancelled},
                {counted.changed}, {counted.reopened}, {ran})
            on conflict (name) do update set
                version = max(version, excluded.version),
                queued = min(queued, {COUNT_MAX}) + excluded.queued,
                attempts = min(attempts, {COUNT_MAX}) + excluded.attempts,
                retried = min(retried, {COUNT_MAX}) + excluded.retried,
                lapsed = min(lapsed, {COUNT_MAX}) + excluded.lapsed,
                done = min(done, {COUNT_MAX}) + excluded.done,
                dead = min(dead, {COUNT_MAX}) + excluded.dead,
                expired = min(expired, {COUNT_MAX}) + excluded.expired,
                cancelled = min(cancelled, {COUNT_MAX}) + excluded.cancelled,
                changed = min(changed, {COUNT_MAX}) + excluded.changed,
                reopened = min(reopened, {COUNT_MAX}) + excluded.reopened,
                ran = min(ran, {ran_max}) + excluded.ran",
    )!;
};

const ended_count := fn(state: State) -> Counted {
    return switch state {
        case .done: { .{ done = 1 } };
        case .dead: { .{ dead = 1 } };
        case .expired: { .{ expired = 1 } };
        case .cancelled: { .{ cancelled = 1 } };
        case .pending, .running, .changed, .undoing: { .{} };
    };
};

/// Keeps what went wrong with the attempt that `row` is in, and drops the oldest of the job's past the bound. The
/// caller writes `row`.
pub const failure_put := fn(
    store: *Store,
    row: *mut JobRow,
    reason: String,
    ran: time.Duration,
) -> Result(void, error.Error) {
    let mut failure := FailureRow.{
        job = row.id,
        claim = row.claim,
        started = row.started.or(row.leased),
        ran,
        holder = row.holder,
        error = text.truncate(reason, model.ERROR_BYTES_MAX),
        trace = row.trace_run,
    };
    store.workflow_failures.insert(&mut failure)!;
    let kept := store.workflow_failures.count(orm.where(FailureRow, .job, .equal, row.id))!;
    if kept > model.FAILURES_KEPT {
        let dropped := store.execute(
            sql"delete from workflow_failures where id in (
                select id from workflow_failures where job = {row.id} order by id
                limit {kept - model.FAILURES_KEPT})",
        )!;
        row.failures_dropped = math.add_saturate(row.failures_dropped, convert.exact(s64, dropped));
    }
};

/// Nobody has it any more, and it waits for nothing.
pub const release := fn(row: *mut JobRow) {
    row.lease_end = .none;
    row.waits_for = .nothing;
    row.waits_name = "";
    row.wait_from = .none;
    row.is_dated = false;
    row.look_at = .none;
};

/// Back in the queue.
pub const wait_put := fn(
    row: *mut JobRow,
    waits_for: Waits,
    waits_name: String,
    run_at: time.Instant,
    now: time.Instant,
) {
    release(row);
    row.state = .pending;
    row.waits_for = waits_for;
    row.waits_name = waits_name;
    row.run_at = run_at;
    row.wait_from = .some(now);
    row.look_at = if row.is_cancel_asked { .some(AT_ONCE) } else { row.deadline };
};

/// Ends a job, or begins to take back what it did. A run that failed or was cancelled cancels its children, and is
/// `undoing` until the last of them has ended and then until the last of its undos is done.
pub const end := fn(
    store: *Store,
    row: *mut JobRow,
    state: State,
    reason: String,
    now: time.Instant,
) -> Result(void, error.Error)
requires state.is_final()
{
    row.last_error = if state == .done { "" } else { text.truncate(reason, model.ERROR_BYTES_MAX) };
    if state != .done {
        children_cancel(store, row.id)!;
        if children_open(store, row.id)! or undos_left(store, row.id)! > 0 {
            release(row);
            row.state = .undoing;
            row.waits_for = .undo;
            row.ends_as = state;
            row.look_at = .some(AT_ONCE);
            store.workflow_jobs.update(row, model.JOB_MOVED)!;
            return .value(.{});
        }
    }
    return close(store, row, state, now);
};

const close := fn(store: *Store, row: *mut JobRow, state: State, now: time.Instant) -> Result(void, error.Error) {
    release(row);
    row.state = state;
    row.ended = .some(now);
    row.key_held = .none;
    row.aged_from = if state == .dead { .none } else { .some(lived_read(store)!) };
    store.workflow_jobs.update(row, model.JOB_MOVED)!;
    kind_count(store, row.kind, ended_count(state))!;
    ended_log(row);
    ended_tell(store, row.id, row.parent, row.undoes, now)!;
};

const lived_read := fn(store: *Store) -> Result(time.Duration, error.Error) {
    let clock := store.first(context.temporary, sql"select lived from workflow_clock where name = 'queue'")!;
    return .value(if let .some(row) := clock { row.lived } else { .{} });
};

/// Tells the runs that wait for a job that it ended or is gone. One of them is always older than the job, so a file in
/// which two rows name each other makes no circle.
const ended_tell := fn(
    store: *Store,
    id: JobId,
    parent: ?JobId,
    undoes: ?JobId,
    now: time.Instant,
) -> Result(void, error.Error) {
    if let .some(run) := parent and s64.(run) < s64.(id) {
        wake(store, run, now)!;
        look_soon(store, run)!;
    }
    if let .some(run) := undoes and s64.(run) < s64.(id) {
        look_soon(store, run)!;
    }
};

/// Has a sweep go on with the undoing of a run.
const look_soon := fn(store: *Store, run: JobId) -> Result(void, error.Error) {
    _ = store.execute(sql"update workflow_jobs set look_at = {AT_ONCE} where id = {run} and state = {State.undoing}")!;
};

const ended_log := fn(row: *JobRow) {
    let id := s64.(row.id);
    switch row.state {
        case .done: {
            log.count("workflow.done", 1);
            log.debug("a job is done", .{ kind = row.kind, id, attempts = row.attempts });
        };
        case .dead: {
            log.count("workflow.dead", 1);
            log.error("a job is dead", .{ kind = row.kind, id, attempts = row.attempts, reason = row.last_error });
        };
        case _: {
            log.count("workflow.dropped", 1);
            log.info("a job ended unfinished", .{ kind = row.kind, id, state = row.state, reason = row.last_error });
        };
    }
};

/// Lets a run look at what it waits for. One that is running looks before it waits, in the transaction that would have
/// it wait, so nothing is lost between the two.
pub const wake := fn(store: *Store, id: JobId, now: time.Instant) -> Result(void, error.Error) {
    _ = store.execute(
        sql"update workflow_jobs set run_at = {now}, wait_from = {now}, waits_for = {Waits.turn}
            where id = {id} and state = {State.pending} and run_at > {now}
            and waits_for in ({Waits.signal}, {Waits.child}, {Waits.several})",
    )!;
};

/// Asks all children to end, without reading them. A sweep ends those that nobody runs.
const children_cancel := fn(store: *Store, parent: JobId) -> Result(void, error.Error) {
    let reason := "the run that started it ended";
    _ = store.execute(
        sql"update workflow_jobs set is_cancel_asked = {true}, last_error = {reason},
            look_at = case when state = {State.running} then look_at else {AT_ONCE} end
            where parent = {parent} and id > {parent} and ended is null and state <> {State.undoing}",
    )!;
};

const children_open := fn(store: *Store, parent: JobId) -> Result(b8, error.Error) {
    let open := store.first(
        context.temporary,
        sql"select id from workflow_jobs where parent = {parent} and id > {parent} and ended is null limit 1",
    )!;
    return .value(open is .some(_));
};

const cancel_row := fn(store: *Store, row: *mut JobRow, reason: String, now: time.Instant) -> Result(b8, error.Error) {
    switch row.state {
        case .pending, .changed: { end(store, row, .cancelled, reason, now)!; };
        case .running: {
            row.is_cancel_asked = true;
            row.last_error = text.truncate(reason, model.ERROR_BYTES_MAX);
            store.workflow_jobs.update(row, .{ .is_cancel_asked, .last_error })!;
        };
        case .undoing, .done, .dead, .expired, .cancelled: { return .value(false); };
    }
    return .value(true);
};

/// What `JobRow.look_at` asks for.
pub const settle := fn(store: *Store, row: *mut JobRow, now: time.Instant) -> Result(void, error.Error) {
    if row.state == .undoing {
        return undo_next(store, row, now);
    }
    let is_waiting := row.state == .pending or row.state == .changed;
    if is_waiting and row.is_cancel_asked {
        // Copied, since `end` writes the field the words stand in.
        return end(store, row, .cancelled, f"{row.last_error}", now);
    }
    let deadline := row.deadline.or(model.FAR);
    if row.state == .pending and deadline <= now {
        return end(store, row, .expired, f"its deadline {deadline} passed before it ran", now);
    }
    row.look_at = if row.state == .pending { row.deadline } else { .none };
    store.workflow_jobs.update(row, .{ .look_at })!;
};

/// Puts a wait that a clock running ahead wrote back to where it would be without that. What was to run at once does, a
/// retry or delay lasts as long as it was meant to, a run looks again at what it waits for, and a moment the program
/// named stays.
pub const time_right := fn(store: *Store, row: *mut JobRow, now: time.Instant) -> Result(void, error.Error) {
    let ahead := row.wait_from.or(now).since(now).or(.{});
    if ahead <= model.CLOCK_SLACK {
        return .value(.{});
    }
    row.wait_from = if row.state == .pending { .some(now) } else { .none };
    row.run_at = switch row.waits_for {
        case .delay, .retry: {
            if row.is_dated { row.run_at } else { row.run_at.subtract_checked(ahead).or(now) }
        };
        case _: { now };
    };
    if row.debounce_end != model.FAR {
        row.debounce_end = row.debounce_end.subtract_checked(ahead).or(now);
    }
    store.workflow_jobs.update(row, .{ .wait_from, .run_at, .debounce_end })!;
    log.count("workflow.times_set_right", 1);
    log.warn("a clock ran ahead, and a job's time was set right", .{ kind = row.kind, id = s64.(row.id), ahead });
};

// Undos.

const undos_left := fn(store: *Store, run: JobId) -> Result(u64, error.Error) {
    let left := orm.where(UndoRow, .job, .equal, run).where(.is_begun, .equal, false);
    return .value(store.workflow_undos.count(left)!);
};

const UndoJob := struct {
    id: JobId;
    kind: String;
    is_open: b8;
    is_done: b8;
};

/// The job of the undo that was begun last, `.none` where there is none or somebody forgot it. Nothing here fails to be
/// read, whatever wrote it.
const undo_job := fn(store: *Store, run: JobId) -> Result(?UndoJob, error.Error) {
    let found := store.first(
        context.temporary,
        sql"select j.id, j.kind, j.ended is null as is_open, j.state = {State.done} as is_done
            from workflow_undos u join workflow_jobs j on j.id = u.done_by
            where u.job = {run} and u.is_begun = {true} and j.id > {run} order by u.id limit 1",
    )!;
    let .some(row) := found else {
        return .value(.none);
    };
    return .value(.some(.{ id = row.id, kind = row.kind, is_open = row.is_open, is_done = row.is_done }));
};

/// Goes on with an `undoing` run as far as it can: it waits for its children, then does its undos, the one registered
/// last first and one at a time, since each may stand on what the one registered before it did, and then ends. All it
/// goes by is in the tables, so it may be called at any time and any number of times.
const undo_next := fn(store: *Store, run: *mut JobRow, now: time.Instant) -> Result(void, error.Error) {
    if children_open(store, run.id)! {
        return undo_awaits(store, run, .child, "");
    }
    if let .some(job) := undo_job(store, run.id)! and not job.is_done {
        if job.is_open {
            return undo_awaits(store, run, .undo, job.kind);
        }
        // The next one would take back what this one still stands on.
        log.error("an undo did not get done", .{ run = s64.(run.id), undo = s64.(job.id), kind = job.kind });
        return undo_awaits(store, run, .person, job.kind);
    }
    let left := orm.where(UndoRow, .job, .equal, run.id).where(.is_begun, .equal, false).order_by(.id, .descending);
    let .some(found) := store.workflow_undos.first(context.temporary, left)! else {
        return close(store, run, if run.ends_as.is_final() { run.ends_as } else { .dead }, now);
    };
    let mut undo := found;
    let mut wanted := Wanted.named(undo.kind, undo.argument);
    // By the undo's row and a sign no step's name holds, so it is no other job's.
    wanted.token = f"{run.token}#undo#{s64.(undo.id)}";
    wanted.undoes = .some(run.id);
    let pushed := enqueue(store, &wanted, now)!;
    undo.is_begun = true;
    undo.done_by = .some(pushed.id);
    store.workflow_undos.update(&mut undo, .{ .is_begun, .done_by })!;
    return undo_awaits(store, run, .undo, undo.kind);
};

const undo_awaits := fn(store: *Store, run: *mut JobRow, waits_for: Waits, name: String) -> Result(void, error.Error) {
    run.waits_for = waits_for;
    run.waits_name = name;
    run.look_at = .none;
    store.workflow_jobs.update(run, .{ .waits_for, .waits_name, .look_at })!;
};

// What a person or a program does to a job.

/// Hands a run what it waits for, now or later. The first of a name wins: false for one after it, and for a job that
/// has ended.
pub const Queue.signal := fn(
    queue: *Queue,
    id: JobId,
    name: String,
    value: $T,
    site: meta.Location = meta.caller(),
) -> Result(b8, error.Error) {
    model.name_check(name)!;
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let written := model.value_write(context.temporary, value)!;
    return queue.connection.transaction(
        fn[queue, id, name, written]() -> Result(b8, error.Error) {
            let store := &queue.store;
            let found := store.first(context.temporary, sql"select state from workflow_jobs where id = {id}")!;
            let .some(job) := found else {
                return .error(error.create(.missing, f"no row {s64.(id)} in workflow_jobs"));
            };
            if job.state.is_final() {
                return .value(false);
            }
            let now := context.clock.now();
            // One statement: the unique pair of job and name says whether the signal was there already.
            let inserted := store.execute(
                sql"insert into workflow_signals (job, name, value, received) values ({id}, {name}, {written}, {now})
                    on conflict (job, name) do nothing",
            )!;
            if inserted == 0 {
                return .value(false);
            }
            wake(store, id, now)!;
            log.debug("a run was signalled", .{ id = s64.(id), name });
            return .value(true);
        },
        site,
    );
};

/// Runs `$change` over the job in one transaction.
const Queue.changed := fn(
    queue: *Queue,
    id: JobId,
    $change: fn(store: *Store, row: *mut JobRow, now: time.Instant) -> Result($T, error.Error),
    site: meta.Location,
) -> Result(T, error.Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    return queue.connection.transaction(
        fn[queue, id]() -> Result(T, error.Error) {
            let mut row := model.job_get(&queue.store, context.temporary, id)!;
            return change(&queue.store, &mut row, context.clock.now());
        },
        site,
    );
};

/// False where it has ended already or is being undone. A job that runs stops at its next step or `renew`, and where it
/// ends before either, what it did stands.
pub const Queue.cancel := fn(
    queue: *Queue,
    id: JobId,
    reason: String,
    site: meta.Location = meta.caller(),
) -> Result(b8, error.Error) {
    return queue.changed(id, fn[reason](store, row, now) cancel_row(store, row, reason, now), site);
};

/// Runs a dead, expired, cancelled or changed job again, its attempts counted anew. With `from`, a run forgets its
/// steps from that position on and does them again. Without, it goes on behind the last step that is done. Children
/// that were cancelled with a run stay so: retry them before it. An `undoing` run goes on with its undos, the one that
/// did not get done first.
pub const Queue.retry := fn(
    queue: *Queue,
    id: JobId,
    from: ?u32 = .none,
    site: meta.Location = meta.caller(),
) -> Result(void, error.Error) {
    return queue.changed(
        id,
        fn[id, from](store, row, now) -> Result(void, error.Error) {
            let shown := s64.(id);
            switch row.state {
                case .dead, .expired, .cancelled, .changed: {};
                case .undoing: {
                    if from is .some(_) {
                        return refused(
                            .undone,
                            f"steps of run {shown} are being taken back; it goes on without `from`",
                        );
                    }
                    return undo_retry(store, id, now);
                };
                case _: return refused(.not_ended, f"job {shown} is {row.state}, and only an ended one runs again");
            }
            let undone := orm.where(UndoRow, .job, .equal, id).where(.is_begun, .equal, true);
            if store.workflow_undos.count(undone)! > 0 {
                let help := "its history no longer tells what is; push a new one";
                return refused(.undone, f"steps of run {shown} were taken back, so {help}");
            }
            // A debounced job gave its key up when it began, and a push under it is another job.
            if row.key.count > 0 and row.state != .changed and not row.is_debounced {
                let held := key_held(row.kind, row.key);
                let other := store.workflow_jobs.first(context.temporary, orm.where(JobRow, .key_held, .equal, held))!;
                if let .some(holder) := other {
                    return refused(.key_taken, f"job {s64.(holder.id)} has the key `{row.key}` of job {shown} now");
                }
                row.key_held = .some(held);
            }
            if let .some(position) := from {
                supersede(store, id, position)!;
            }
            reopen(store, row, now)!;
        },
        site,
    );
};

/// Back in the queue as if it had never been tried.
const reopen := fn(store: *Store, row: *mut JobRow, now: time.Instant) -> Result(void, error.Error) {
    if row.ended is .some(_) {
        kind_count(store, row.kind, .{ reopened = 1 })!;
    }
    // It would expire again at once.
    row.deadline = if row.deadline.or(model.FAR) <= now { .none } else { row.deadline };
    row.is_cancel_asked = false;
    wait_put(row, .turn, "", now, now);
    row.attempts = 0;
    row.ended = .none;
    row.aged_from = .none;
    store.workflow_jobs.update(row, model.JOB_MOVED)!;
    if let .some(run) := row.undoes {
        look_soon(store, run)!;
    }
    log.info("a job runs again", .{ kind = row.kind, id = s64.(row.id) });
};

const undo_retry := fn(store: *Store, run: JobId, now: time.Instant) -> Result(void, error.Error) {
    if let .some(job) := undo_job(store, run)! and not job.is_open and not job.is_done {
        let mut row := model.job_get(store, context.temporary, job.id)!;
        reopen(store, &mut row, now)!;
    }
    look_soon(store, run)!;
};

/// Steps from `position` on count no longer. They stay for whoever looks.
pub const supersede := fn(store: *Store, id: JobId, position: u32) -> Result(void, error.Error) {
    let last := store.first(
        context.temporary,
        sql"select max(superseded) as change from workflow_steps where job = {id}",
    )!;
    let before := if let .some(row) := last { row.change.or(0) } else { 0 };
    let .value(change) := math.add_checked(before, 1) else {
        return refused(.too_many, f"the steps of run {s64.(id)} were replaced {before} times");
    };
    _ = store.execute(
        sql"update workflow_steps set superseded = {change}
            where job = {id} and superseded = 0 and position >= {position}",
    )!;
};

/// Deletes a job that has ended, with its history, or one whose row this program cannot read. A run that waited for it
/// goes on: with the next undo where it was one, and as after a child that failed where it was that. A run that is
/// `undoing` is deleted with the undos that did not get done, unless one of them is at work.
pub const Queue.forget := fn(
    queue: *Queue,
    id: JobId,
    site: meta.Location = meta.caller(),
) -> Result(void, error.Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    queue.connection.transaction(
        fn[queue, id]() -> Result(void, error.Error) {
            let store := &queue.store;
            switch model.job_get(store, context.temporary, id) {
                case .value(row): { forget_check(store, &row)!; };
                case .error(failure): {
                    if failure.name != "unreadable" {
                        return .error(failure);
                    }
                };
            }
            // Of these no version of the program makes something another one cannot read.
            let found := store.first(
                context.temporary,
                sql"select kind, parent, undoes, ended is null as is_open from workflow_jobs where id = {id}",
            )!;
            let .some(gone) := found else {
                return refused(.missing, f"no row {s64.(id)} in workflow_jobs");
            };
            let left := undos_left(store, id)!;
            store.workflow_jobs.delete(id)!;
            if gone.is_open {
                kind_count(store, gone.kind, .{ cancelled = 1 })!;
            }
            ended_tell(store, id, gone.parent, gone.undoes, context.clock.now())!;
            if left > 0 {
                log.warn("a run was forgotten with undos that never ran", .{ id = s64.(id), kind = gone.kind, left });
            }
        },
        site,
    )!;
    log.info("a job was forgotten", .{ id = s64.(id) });
};

const forget_check := fn(store: *Store, row: *JobRow) -> Result(void, error.Error) {
    let shown := s64.(row.id);
    if row.state == .undoing {
        if let .some(job) := undo_job(store, row.id)! and job.is_open {
            return refused(.not_ended, f"job {s64.(job.id)} takes back a step of run {shown}; cancel that first");
        }
    } else if not row.state.is_final() {
        return refused(.not_ended, f"job {shown} is {row.state}; cancel it first");
    }
};

/// Nothing of the kind begins until `resume`; `""` stands for every kind. What runs goes on.
pub const Queue.pause := fn(
    queue: *Queue,
    kind: String = "",
    site: meta.Location = meta.caller(),
) -> Result(void, error.Error) {
    return queue.pause_set(kind, true, site);
};

pub const Queue.resume := fn(
    queue: *Queue,
    kind: String = "",
    site: meta.Location = meta.caller(),
) -> Result(void, error.Error) {
    return queue.pause_set(kind, false, site);
};

const Queue.pause_set := fn(
    queue: *Queue,
    kind: String,
    is_paused: b8,
    site: meta.Location,
) -> Result(void, error.Error) {
    queue.connection.transaction(
        fn[queue, kind, is_paused]() -> Result(void, error.Error) {
            let is_there := queue.store.workflow_kinds.count(orm.where(KindRow, .name, .equal, kind))! > 0;
            if kind.count > 0 and not is_there and kinds.find(kind) is .none {
                return refused(.missing, f"no kind is called `{text.truncate(kind, model.NAME_BYTES_MAX)}`");
            }
            kind_count(&queue.store, kind, .{})!;
            _ = queue.store.execute(sql"update workflow_kinds set is_paused = {is_paused} where name = {kind}")!;
        },
        site,
    )!;
    log.info("a kind was paused or resumed", .{ kind, is_paused });
};

// Schedules.

/// Queues `target` again and again, never a second while one has not ended. What was missed while no program ran
/// happens once. A schedule of the name is replaced, and keeps its next time where `when` is the same. The name of a kind
/// whose tag has a schedule is that one's.
pub const Queue.schedule := fn(
    queue: *Queue,
    name: String,
    when: schedules.Schedule,
    $target: meta.Declaration,
    argument: kinds.ArgumentOf(target) = meta.default(kinds.ArgumentOf(target)),
    site: meta.Location = meta.caller(),
) -> Result(void, error.Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    model.name_check(name)!;
    if let .some(kind) := kinds.find(name) and not (kind.policy.schedule is .never) {
        return refused(.name_taken, f"`{name}` is the schedule in the tag of the kind of that name");
    }
    let written := model.value_write(context.temporary, argument)!;
    queue.connection.transaction(
        fn[queue, name, when, written]() -> Result(void, error.Error) {
            schedule_put(&queue.store, name, &when, kinds.of(target).name, written, false)!;
        },
        site,
    )!;
};

/// False where there is none of the name. What it queued stays.
pub const Queue.unschedule := fn(queue: *Queue, name: String) -> Result(b8, error.Error) {
    return .value(queue.store.workflow_schedules.delete_where(orm.where(ScheduleRow, .name, .equal, name))! > 0);
};

const schedule_put := fn(
    store: *Store,
    name: String,
    when: *schedules.Schedule,
    kind: String,
    argument: Slice(*u8),
    is_declared: b8,
) -> Result(void, error.Error) {
    let now := context.clock.now();
    let .some(next) := when.next(now)! else {
        return refused(.never, f"the schedule `{name}` names no time that comes");
    };
    let mut row := ScheduleRow.{ name, kind, argument, is_declared, next };
    switch when {
        case .never: {};
        case .every(gap): { row.every = *gap; };
        case .cron(source): { row.cron = *source; };
    }
    let .some(there) := store.workflow_schedules.find(context.temporary, name)! else {
        store.workflow_schedules.insert(&mut row)!;
        return .value(.{});
    };
    // Every start of a program declares its schedules, which must not put their next time off for ever.
    let is_same := there.every == row.every and there.cron == row.cron;
    row.next = if is_same { there.next } else { row.next };
    store.workflow_schedules.update(&mut row, .{ .kind, .every, .cron, .argument, .is_declared, .next })!;
};

/// Brings the schedules of the tags into the table, takes out those whose tag went, and moves back a time that a clock
/// running ahead put too far away. Each in a transaction of its own, so one that fails holds up no other.
pub const schedules_tend := fn(queue: *Queue) -> Result(void, error.Error) {
    let store := &queue.store;
    for kind in kinds.KINDS {
        if not (kind.policy.schedule is .never) {
            let written := queue.connection.transaction(
                fn[store, kind]() -> Result(void, error.Error) {
                    schedule_put(store, kind.name, &kind.policy.schedule, kind.name, .{}, true)!;
                },
            );
            schedule_checked(kind.name, written)!;
        }
    }
    for row in store.all(context.temporary, sql"select name from workflow_schedules")! {
        let name := row.name;
        let written := queue.connection.transaction(
            fn[store, name]() -> Result(void, error.Error) { schedule_tend(store, name, context.clock.now())!; },
        );
        schedule_checked(name, written)!;
    }
};

const schedule_checked := fn(name: String, written: Result(void, error.Error)) -> Result(void, error.Error) {
    if let .error(failure) := written {
        if model.is_database_lost(&failure) {
            return .error(failure);
        }
        log.error("a schedule was not tended", .{ schedule = name, failure });
    }
};

const schedule_tend := fn(store: *Store, name: String, now: time.Instant) -> Result(void, error.Error) {
    let .some(found) := store.workflow_schedules.find(context.temporary, name)! else {
        return .value(.{});
    };
    let mut row := found;
    let is_tagged := switch kinds.find(row.kind) {
        case .some(kind): { not (kind.policy.schedule is .never) };
        // An older version of the program ran before a newer one, which has it.
        case .none: { true };
    };
    if row.is_declared and not is_tagged {
        store.workflow_schedules.delete(name)!;
        return .value(.{});
    }
    let latest := schedule_next(&row, now)!.or(model.FAR);
    if row.next > latest {
        row.next = latest;
        store.workflow_schedules.update(&mut row, .{ .next })!;
        log.warn("a clock ran ahead, and a schedule was set right", .{ schedule = name, next = latest });
    }
};

/// The first time after `now`, had it been made now.
const schedule_next := fn(row: *ScheduleRow, now: time.Instant) -> Result(?time.Instant, error.Error) {
    let when := if row.cron.count > 0 {
        schedules.Schedule.cron(row.cron)
    } else {
        schedules.Schedule.every(row.every)
    };
    return .value(when.next(now)!);
};

/// Queues what a schedule has due and moves it on, in one transaction, so a time comes once however many look.
pub const schedule_fire := fn(store: *Store, name: String, now: time.Instant) -> Result(void, error.Error) {
    let .some(found) := store.workflow_schedules.find(context.temporary, name)! else {
        return .value(.{});
    };
    let mut row := found;
    if row.next > now or kinds.find(row.kind) is .none {
        return .value(.{});
    }
    let mut wanted := Wanted.named(row.kind, row.argument);
    wanted.options.unique = .keep(f"schedule:{name}");
    let pushed := enqueue(store, &wanted, now)!;
    if pushed.is_new {
        row.last = .some(now);
        row.last_job = s64.(pushed.id);
    } else {
        row.skipped = math.add_saturate(row.skipped, 1);
    }
    // Before the grid, which counts in whole gaps: this refuses a gap that is none.
    let made_now := schedule_next(&row, now)!;
    let next := if row.cron.count > 0 { made_now } else { schedules.grid_next(row.next, row.every, now) };
    row.next = next.or(model.FAR);
    row.last_error = "";
    store.workflow_schedules.update(&mut row, .{ .next, .last, .last_job, .skipped, .last_error })!;
};

/// Leaves a schedule that did not fire alone for a while, without reading its row.
pub const schedule_put_off := fn(
    store: *Store,
    name: String,
    reason: String,
    next: time.Instant,
) -> Result(void, error.Error) {
    let said := text.truncate(reason, model.ERROR_BYTES_MAX);
    _ = store.execute(sql"update workflow_schedules set next = {next}, last_error = {said} where name = {name}")!;
};

// Whose turn it is.

/// Why a job whose time has come does not begin.
pub const Hindrance := enum u8 {
    none;
    /// This program has no such kind.
    unknown;
    /// A higher version of the program queued or ran it.
    newer;
    paused;
    /// As many of its kind run as may.
    full;
};

pub const Hindrance.words := fn(hindrance: Hindrance) -> String {
    return switch hindrance {
        case .none: { "nothing holds it up" };
        case .unknown: { "no kind of this program" };
        case .newer: { "a higher version of the program had it" };
        case .paused: { "its kind is paused" };
        case .full: { "as many of its kind run as may" };
    };
};

/// Which kinds may begin a job now.
pub const Gate := struct {
    is_all_paused: b8 = false;
    paused: String[];
    full: String[];
};

pub const Gate.read := fn(store: *Store, memory: *mut arena.Arena) -> Result(Gate, error.Error) {
    let mut gate := Gate.{ paused = .create(memory), full = .create(memory) };
    for kind in store.all(memory, sql"select name from workflow_kinds where is_paused = {true}")! {
        if kind.name == "" {
            gate.is_all_paused = true;
        } else {
            _ = gate.paused.push(kind.name)!;
        }
    }
    // One statement counts what runs of every kind, and not one for each kind that has a bound.
    for counted in store.all(
        memory,
        sql"select kind, count(*) as count from workflow_jobs where state = {State.running} group by kind",
    )! {
        let .some(kind) := kinds.find(counted.kind) else {
            continue;
        };
        if kind.policy.concurrency > 0 and convert.exact(u64, counted.count) >= kind.policy.concurrency {
            _ = gate.full.push(kind.name)!;
        }
    }
    return .value(gate);
};

/// What holds up one kind, read for it alone: the answer of `Gate.hindrance`, for a thread that knows which kind it
/// is about to claim.
pub const Gate.read_kind := fn(store: *Store, kind: *kinds.Kind) -> Result(Hindrance, error.Error) {
    let paused := store.first(
        context.temporary,
        sql"select name from workflow_kinds where is_paused = {true} and name in ('', {kind.name})",
    )!;
    if paused is .some(_) {
        return .value(.paused);
    }
    if kind.policy.concurrency > 0 {
        let running := orm.where(JobRow, .state, .equal, .running).where(.kind, .equal, kind.name);
        if store.workflow_jobs.count(running)! >= kind.policy.concurrency {
            return .value(.full);
        }
    }
    return .value(.none);
};

pub const Gate.hindrance := fn(gate: *Gate, name: String, version_run: u32) -> Hindrance {
    let .some(kind) := kinds.find(name) else {
        return .unknown;
    };
    return if version_run > kind.version {
        .newer
    } else if gate.is_all_paused or (gate.paused.items |> iter.any(fn[name](paused) *paused == name)) {
        .paused
    } else if gate.full.items |> iter.any(fn[name](full) *full == name) {
        .full
    } else {
        .none
    };
};

/// Waiting jobs of one kind that stand in the index side by side, by the time they may begin.
pub const Lane := struct {
    version_run: u32;
    priority: s32;
};

const lane_in := fn(store: *Store, kind: String, version_run: u32, below: ?s32) -> Result(?Lane, error.Error) {
    let found := if let .some(bound) := below {
        store.first(
            context.temporary,
            sql"select max(priority) as priority from workflow_jobs where state = {State.pending} and kind = {kind}
                and version_run = {version_run} and priority < {bound}",
        )!
    } else {
        store.first(
            context.temporary,
            sql"select max(priority) as priority from workflow_jobs where state = {State.pending} and kind = {kind}
                and version_run = {version_run}",
        )!
    };
    if let .some(row) := found and let .some(priority) := row.priority {
        return .value(.some(.{ version_run, priority }));
    }
    return .value(.none);
};

/// The highest priority of the highest version up to `version`. This and the next two are a step or two in the index,
/// however many jobs wait and whatever higher versions queued.
pub const lane_first := fn(store: *Store, kind: String, version: u32) -> Result(?Lane, error.Error) {
    let found := store.first(
        context.temporary,
        sql"select max(version_run) as version_run from workflow_jobs
            where state = {State.pending} and kind = {kind} and version_run <= {version}",
    )!;
    if let .some(row) := found and let .some(version_run) := row.version_run {
        return lane_in(store, kind, version_run, .none);
    }
    return .value(.none);
};

/// The first one of the versions before that of `lane`.
pub const lane_older := fn(store: *Store, kind: String, lane: *Lane) -> Result(?Lane, error.Error) {
    return if lane.version_run == 0 { .value(.none) } else { lane_first(store, kind, lane.version_run - 1) };
};

/// The next priority of the same version, and after the last one `lane_older`.
pub const lane_next := fn(store: *Store, kind: String, lane: *Lane) -> Result(?Lane, error.Error) {
    if let .some(lower) := lane_in(store, kind, lane.version_run, .some(lane.priority))! {
        return .value(.some(lower));
    }
    return lane_older(store, kind, lane);
};

pub const First := struct {
    id: JobId;
    priority: s32;
    run_at: time.Instant;
};

/// The job of the lane whose time comes first.
pub const first_waiting := fn(store: *Store, kind: String, lane: *Lane) -> Result(?First, error.Error) {
    let found := store.first(
        context.temporary,
        sql"select id, run_at from workflow_jobs where state = {State.pending} and kind = {kind}
            and version_run = {lane.version_run} and priority = {lane.priority} order by run_at, id limit 1",
    )!;
    let .some(row) := found else {
        return .value(.none);
    };
    return .value(.some(.{ id = row.id, priority = lane.priority, run_at = row.run_at }));
};

// What the other parts do with a queue, here because functions travel with the type from its own file alone.

/// Does what is due on the calling thread: takes back what was lost, ends what is to end, fires schedules, and runs at
/// most one attempt. `.none` where there was none to run. For tests, a simulation and a program with a loop of its own.
/// Nobody renews the lease meanwhile but the job itself.
pub const Queue.run_next := fn(queue: *Queue, options: workers.RunOptions = .{}) -> Result(?JobId, error.Error) {
    return workers.run_next_here(queue, &options);
};

/// When `run_next` next has something to do if nobody changes anything before. `FAR`, the last instant there is, where
/// that is never.
pub const Queue.next_due := fn(queue: *Queue, options: workers.RunOptions = .{}) -> Result(time.Instant, error.Error) {
    return workers.next_due_here(queue, &options);
};

/// Declares the schedules of the tags, lets changed runs go on under a higher version and deletes what ended long ago.
/// A `Worker` does it when it starts and every 30 s.
pub const Queue.tend := fn(queue: *Queue, options: workers.RunOptions = .{}) -> Result(void, error.Error) {
    return workers.tend(queue, &options);
};

/// The newest first, and beside them the rows this program cannot read, which hide no other.
pub const Queue.list := fn(
    queue: *Queue,
    memory: *mut arena.Arena,
    options: inspect.ListOptions = .{},
) -> Result(inspect.Listing, error.Error) {
    return inspect.jobs_list(&queue.store, memory, &options);
};

/// All that is known of one job.
pub const Queue.history := fn(
    queue: *Queue,
    memory: *mut arena.Arena,
    id: JobId,
) -> Result(?inspect.History, error.Error) {
    return inspect.history_read(&queue.store, memory, id);
};

/// One for each kind that this program or the database knows.
pub const Queue.statistics := fn(
    queue: *Queue,
    memory: *mut arena.Arena,
) -> Result(Slice(*inspect.Statistics), error.Error) {
    return inspect.statistics_read(&queue.store, memory);
};

pub const Queue.schedules := fn(
    queue: *Queue,
    memory: *mut arena.Arena,
) -> Result(orm.Readable(ScheduleRow), error.Error) {
    return .value(queue.store.workflow_schedules.select_readable(memory, orm.every(ScheduleRow).order_by(.next))!);
};

/// Runs this program's code of a workflow over the recorded steps of a run. No step's body runs and nothing is written,
/// so it tells before a deployment whether the new code goes on with the runs there are.
pub const Queue.replay := fn(
    queue: *Queue,
    memory: *mut arena.Arena,
    id: JobId,
) -> Result(inspect.Replayed, error.Error) {
    return inspect.replay(queue, memory, id);
};
