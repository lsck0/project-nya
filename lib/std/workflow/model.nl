//! The tables of `std/workflow`, the rules every row keeps, and how a value lies in one.
//!
//! A row that another version of the program wrote is read or refused, and never traps: a value is an `.ns` document
//! with its own schema, R-409, and an error names the table, the row and the column.
scope model;

const arena := scope "std/arena";
const error := scope "std/error";
const io := scope "std/io";
const iter := scope "std/iter";
const list := scope "std/list";
const meta := scope "std/meta";
const orm := scope "std/orm";
const serde := scope "std/serde";
const text := scope "std/text";
const time := scope "std/time";
const .{ secret } := scope "std/text";

pub const NAME_BYTES_MAX: u64 = 63;
pub const KEY_BYTES_MAX: u64 = 255;
pub const VALUE_BYTES_MAX: u64 = 262144;
pub const ERROR_BYTES_MAX: u64 = 1024;

/// Failed attempts a job keeps, the last ones.
pub const FAILURES_KEPT: u64 = 20;

/// For what waits without an end.
pub const FAR: time.Instant = .{ count = s64.maximum };

/// How far a clock may fall back before what it wrote counts as written in the future. Below it a wait or a lease only
/// lasts as much longer.
pub const CLOCK_SLACK: time.Duration = time.seconds(60);

pub const State := enum u8 {
    /// Waits, `JobRow.waits_for` for what.
    pending;
    running;
    /// The code and the recorded steps differ. It stays until a person or a higher version decides.
    changed;
    /// It failed or was cancelled, and waits for its children to end and then for its undos, one after the other.
    undoing;
    done;
    dead;
    /// Its deadline passed before it ran.
    expired;
    cancelled;
};

pub const State.is_final := fn(state: State) -> b8 {
    return switch state {
        case .done, .dead, .expired, .cancelled: { true };
        case .pending, .running, .changed, .undoing: { false };
    };
};

pub const Waits := enum u8 {
    nothing;
    /// A free worker.
    turn;
    delay;
    retry;
    timer;
    signal;
    child;
    several;
    undo;
    person;
};

/// Behind a job's state, in a list a person reads.
pub const Waits.words := fn(waits: Waits) -> String {
    return switch waits {
        case .nothing: { "waits for nothing" };
        case .turn: { "waits for a free worker" };
        case .delay: { "waits for its time" };
        case .retry: { "waits to try again" };
        case .timer: { "waits for a timer" };
        case .signal: { "waits for a signal" };
        case .child: { "waits for a child" };
        case .several: { "waits for several things" };
        case .undo: { "waits for an undo" };
        case .person: { "waits for a person" };
    };
};

pub const Sort := enum u8 {
    step;
    transact;
    wait;
    child;
    undo;
};

pub const StepState := enum u8 {
    /// Begun. The effect may have happened.
    running;
    waiting;
    failed;
    done;
};

#orm.Model.{ table = "workflow_jobs" }
pub const JobRow := struct {
    id: orm.Id(Self) = 0;
    /// The version the program had when the job was queued, 0 for a plain job.
    version: u32 = 0;
    /// Random, the start of every key a receiver refuses a repeat by.
    #orm.Unique
    token: String;

    /// Also an index of its own, which SQLite keeps in the order of the rows' ids: `inspect.jobs_list` reads the jobs of
    /// one state newest first without sorting them.
    #orm.Index.{ group = "due" }
    #orm.Index
    state: State = .pending;
    /// As `state` is, for the jobs of one kind.
    #orm.Index.{ group = "due" }
    #orm.Index
    kind: String;
    /// The highest version that ever queued or ran it. A program of a lower one leaves it alone, and in the index steps
    /// over all of them at once.
    #orm.Index.{ group = "due" }
    version_run: u32 = 0;
    #orm.Index.{ group = "due" }
    priority: s32 = 0;
    #orm.Index.{ group = "due" }
    run_at: time.Instant;
    waits_for: Waits = .turn;
    /// The name of the wait, as the code calls it.
    waits_name: String = "";
    /// When the wait began, `.none` for what does not wait. Later than now, it was written by a clock that ran ahead,
    /// and `run_at` is set right.
    #orm.Index
    wait_from: ?time.Instant = .none;
    /// `run_at` is a moment the program named and not so long after `wait_from`.
    is_dated: b8 = false;
    /// When a sweep has to look at it though nobody runs it: at its deadline while it waits, and at once where it is to
    /// be cancelled or an undo or child it waits for has ended.
    #orm.Index
    look_at: ?time.Instant = .none;
    deadline: ?time.Instant = .none;

    attempts: u32 = 0;
    attempts_max: u32;
    last_error: String = "";

    /// As the program gave it, for a person.
    key: String = "";
    /// The kind and the key, while no other job may have them.
    #orm.Unique
    key_held: ?String = .none;
    is_debounced: b8 = false;
    debounce_end: time.Instant = FAR;

    /// Counts the claims and never goes back, so what holds an old one is known for ever.
    claim: s64 = 0;
    holder: String = "";
    /// The run of the program that has it, `program_name`. No other one is alive, since it holds the database's file.
    program: String = "";
    lease: time.Duration;
    leased: time.Instant = .{};
    /// `.none` while nobody has the job.
    lease_end: ?time.Instant = .none;
    is_cancel_asked: b8 = false;

    #orm.References.{ on_delete = .clear }
    #orm.Unique.{ group = "child" }
    parent: ?orm.Id(Self) = .none;
    #orm.Unique.{ group = "child" }
    parent_step: String = "";
    parent_position: u32 = 0;
    depth: u32 = 0;
    /// The run whose step this job takes back.
    #orm.References.{ on_delete = .clear }
    undoes: ?orm.Id(Self) = .none;
    /// What an `undoing` run is once its children have ended and its undos are done.
    ends_as: State = .dead;

    /// The trace that queued it, as a `traceparent`, and the log tag of the thread that did.
    trace: String = "";
    tag: String = "";
    #orm.CreatedAt
    queued: time.Instant = .{};
    /// The last attempt's start.
    started: ?time.Instant = .none;
    /// The span the last attempt runs under, written with its claim, so that of a worker that died is known.
    trace_run: String = "";
    /// Failed attempts older than those in `workflow_failures`.
    failures_dropped: s64 = 0;
    ended: ?time.Instant = .none;
    /// `ClockRow.lived` when it ended, `.none` for a dead one, which stays until a person decides.
    #orm.Index
    aged_from: ?time.Duration = .none;
};

pub const JobId := orm.Id(JobRow);

/// What a job's way from one state to the next may write. Every writer reads the row in its own immediate transaction,
/// so no other change comes between.
pub const JOB_MOVED: Slice(*meta.Field(JobRow)) = .{
    .state,
    .run_at,
    .waits_for,
    .waits_name,
    .wait_from,
    .is_dated,
    .look_at,
    .deadline,
    .attempts,
    .last_error,
    .key_held,
    .lease_end,
    .is_cancel_asked,
    .ends_as,
    .failures_dropped,
    .ended,
    .aged_from,
};

/// What a value belongs to.
pub const Holds := enum u8 {
    argument;
    result;
    step;
};

/// The large part of a job, apart from its row, which is written anew at each change of its state.
#orm.Model.{ table = "workflow_values" }
pub const ValueRow := struct {
    id: orm.Id(Self) = 0;
    #orm.References.{ on_delete = .cascade }
    #orm.Unique.{ group = "place" }
    job: JobId;
    #orm.Unique.{ group = "place" }
    holds: Holds;
    /// `StepRow.id`, 0 for the job's own two.
    #orm.Unique.{ group = "place" }
    step: s64 = 0;
    #secret
    bytes: Slice(*u8);
};

/// `17 order_ship pending, waits for a signal (packed) until 2026-10-02T08:00:00Z, attempt 0 of 5: ...`
pub const JobRow.format := fn(job: *JobRow, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{s64.(job.id)} {plain(job.kind)} {job.state}")!;
    if not (job.waits_for is .nothing) {
        out.write(f", {job.waits_for.words()}")!;
        if job.waits_name.count > 0 {
            out.write(f" ({plain(job.waits_name)})")!;
        }
    }
    if job.state == .pending and job.run_at != FAR {
        out.write(f" until {job.run_at}")!;
    }
    if job.state == .running {
        out.write(f" on {plain(job.holder)} until {job.lease_end.or(job.run_at)}")!;
    }
    out.write(f", attempt {job.attempts} of {job.attempts_max}")!;
    if job.key.count > 0 {
        out.write(f", key {plain(job.key)}")!;
    }
    if job.last_error.count > 0 {
        out.write(f": {plain(job.last_error)}")!;
    }
};

#orm.Model.{ table = "workflow_steps" }
pub const StepRow := struct {
    id: orm.Id(Self) = 0;
    #orm.References.{ on_delete = .cascade }
    #orm.Unique.{ group = "place" }
    job: JobId;
    /// 0 for a step that counts, else the how-manieth change replaced it.
    #orm.Unique.{ group = "place" }
    superseded: u32 = 0;
    #orm.Unique.{ group = "place" }
    position: u32;
    /// `charge`, and `charge#2` for the second of the name.
    name: String;
    sort: Sort;
    version: u32;
    state: StepState;
    /// The wait that was met, or the child's id.
    met: s64 = 0;
    failures: s64 = 0;
    attempts: u32 = 0;
    last_error: String = "";
    started: time.Instant;
    ended: ?time.Instant = .none;
};

/// One attempt that failed or whose worker was lost, written in the transaction that decides what follows. A job has at
/// most `FAILURES_KEPT`, and counts the older ones in `JobRow.failures_dropped`.
#orm.Model.{ table = "workflow_failures" }
pub const FailureRow := struct {
    id: orm.Id(Self) = 0;
    #orm.References.{ on_delete = .cascade }
    #orm.Unique.{ group = "claim" }
    job: JobId;
    /// `JobRow.claim` of the attempt.
    #orm.Unique.{ group = "claim" }
    claim: s64;
    started: time.Instant;
    /// Of a lost worker: until it last renewed its lease.
    ran: time.Duration;
    holder: String;
    error: String;
    /// The span it ran under, as a `traceparent`, to look it up by. Attempts of one job share the trace and not the span.
    trace: String;
};

#orm.Model.{ table = "workflow_signals" }
pub const SignalRow := struct {
    id: orm.Id(Self) = 0;
    #orm.References.{ on_delete = .cascade }
    #orm.Unique.{ group = "name" }
    job: JobId;
    #orm.Unique.{ group = "name" }
    name: String;
    #secret
    value: Slice(*u8);
    #orm.CreatedAt
    received: time.Instant = .{};
};

#orm.Model.{ table = "workflow_undos" }
pub const UndoRow := struct {
    id: orm.Id(Self) = 0;
    #orm.References.{ on_delete = .cascade }
    #orm.Unique.{ group = "name" }
    job: JobId;
    /// Of the step that registered it, with its version.
    #orm.Unique.{ group = "name" }
    name: String;
    /// Counts from 0 where a step that was replaced comes to other values, and each has to be taken back.
    #orm.Unique.{ group = "name" }
    repeat: u32 = 0;
    kind: String;
    #secret
    argument: Slice(*u8);
    /// The job that does it, once the run failed.
    #orm.References.{ on_delete = .clear }
    done_by: ?JobId = .none;
    is_begun: b8 = false;
};

/// What the threads agree on about a kind, and its counters, each moved in the transaction it counts.
#orm.Model.{ table = "workflow_kinds" }
pub const KindRow := struct {
    /// `""` stands for all kinds, to pause them together.
    #orm.Key
    name: String;
    version: u32 = 0;
    is_paused: b8 = false;
    queued: s64 = 0;
    attempts: s64 = 0;
    retried: s64 = 0;
    /// Attempts whose worker died or lost the lease.
    lapsed: s64 = 0;
    done: s64 = 0;
    dead: s64 = 0;
    expired: s64 = 0;
    cancelled: s64 = 0;
    changed: s64 = 0;
    /// Ended ones that a person let run again. With it the counters tell how many have not ended.
    reopened: s64 = 0;
    ran: time.Duration = .{};
};

/// How long the queue has been looked after, one row. It goes on only as `context.clock.monotonic` does, so no jump of
/// the wall clock makes a job old enough to be deleted.
#orm.Model.{ table = "workflow_clock" }
pub const ClockRow := struct {
    #orm.Key
    name: String = "queue";
    lived: time.Duration = .{};
    /// `context.clock.monotonic` when `lived` was last moved.
    monotonic: time.Duration = .{};
};

#orm.Model.{ table = "workflow_schedules" }
pub const ScheduleRow := struct {
    #orm.Key
    name: String;
    kind: String;
    /// Zero where `cron` says when.
    every: time.Duration = .{};
    cron: String = "";
    #secret
    argument: Slice(*u8) = .{};
    /// From a tag, so it goes when the tag does.
    is_declared: b8 = false;
    #orm.Index
    next: time.Instant;
    last: ?time.Instant = .none;
    last_job: s64 = 0;
    /// Times it was due while the job before had not ended.
    skipped: s64 = 0;
    /// Why it did not fire the last time, empty where it did.
    last_error: String = "";
};

pub const .{ sql, Store } := scope "std/orm/schema"(
    .{ models = .{ JobRow, ValueRow, StepRow, FailureRow, SignalRow, UndoRow, KindRow, ScheduleRow, ClockRow } },
);

pub const id_of := fn(number: s64) -> JobId {
    return JobId.(number);
};

/// The job, or an error that names it.
pub const job_get := fn(store: *Store, memory: *mut arena.Arena, id: JobId) -> Result(JobRow, error.Error) {
    return switch store.workflow_jobs.find(memory, id) {
        case .value(.some(row)): { .value(row) };
        case .value(.none): { .error(error.create(.missing, f"no row {s64.(id)} in workflow_jobs")) };
        case .error(.unreadable(place)): {
            let where := f"row {s64.(id)} of workflow_jobs";
            .error(error.create(.unreadable, f"{where} holds in `{place.column}` what this program cannot read"))
        };
        case .error(failure): { .error(failure) };
    };
};

/// This run of the program, unlike every earlier one: a process id comes again, and in a container it is always the same.
pub const program_name := fn() -> String {
    return f"{context.environment.process_id}.{context.clock.started.nanoseconds()}";
};

/// Whether the database itself failed, so that no other row fares better. Any other failure is of one row.
pub const is_database_lost := fn(failure: *error.Error) -> b8 {
    const LOST: Slice(*String) = .{
        "not_found",
        "refused",
        "busy",
        "wrong_key",
        "corrupt",
        "disk_full",
        "failed_io",
        "stopped",
        "out_of_memory",
    };
    return LOST |> iter.any(fn[failure](name) *name == failure.name);
};

// Values.

/// Writes a value over the one that is there.
pub const value_put := fn(
    store: *Store,
    job: JobId,
    holds: Holds,
    step: s64,
    bytes: Slice(*u8),
) -> Result(void, error.Error) {
    _ = store.execute(
        sql"insert into workflow_values (job, holds, step, bytes) values ({job}, {holds}, {step}, {bytes})
            on conflict (job, holds, step) do update set bytes = excluded.bytes",
    )!;
};

/// Empty where there is none, as for a `void`.
pub const value_get := fn(
    store: *Store,
    memory: *mut arena.Arena,
    job: JobId,
    holds: Holds,
    step: s64 = 0,
) -> Result(Slice(*u8), error.Error) {
    let found := store.first(
        memory,
        sql"select bytes from workflow_values where job = {job} and holds = {holds} and step = {step}",
    )!;
    return .value(if let .some(row) := found { row.bytes } else { .{} });
};

/// `T` as the bytes a row holds.
pub const value_write := fn(memory: *mut arena.Arena, value: $T) -> Result(Slice(*u8), error.Error)
requires T == void
{
    _ = memory;
    return .value(.{});
};

pub const value_write := fn(memory: *mut arena.Arena, value: $T) -> Result(Slice(*u8), error.Error)
requires T: serde.Serializable
{
    let mut bytes := list.DynamicArray(u8).create(memory);
    serde.ns_write_binary(&mut bytes, value)!;
    if bytes.items.count > VALUE_BYTES_MAX {
        let message := f"{bytes.items.count} bytes, and a row takes {VALUE_BYTES_MAX}; store it apart and pass its key";
        return .error(error.create(.value_too_large, message));
    }
    return .value(bytes.items);
};

/// `place` names what it is, `argument of workflow_jobs 17`, and stands before what is wrong.
pub const value_read := fn(
    T: type,
    bytes: Slice(*u8),
    memory: *mut arena.Arena,
    place: String,
) -> Result(T, error.Error)
requires T == void
{
    _ = (bytes, memory, place);
    return .value(.{});
};

pub const value_read := fn(
    T: type,
    bytes: Slice(*u8),
    memory: *mut arena.Arena,
    place: String,
) -> Result(T, error.Error)
requires T: serde.Serializable
{
    if bytes.count == 0 {
        return .error(error.create(.no_value, f"{place}: empty, and a value was expected"));
    }
    return .value(serde.ns_parse(T, bytes, memory, place)!);
};

/// A written value as text, which its own schema tells without its type, `#secret` parts as `<redacted>`.
pub const value_show := fn(memory: *mut arena.Arena, bytes: Slice(*u8)) -> String {
    if bytes.count == 0 {
        return "";
    }
    let mut out := text.Buffer.create(memory);
    if let .error(failure) := serde.ns_dump(&mut out, bytes) {
        return arena.print(memory, f"unreadable: {failure}").or("unreadable");
    }
    return out.view();
};

/// Text of the database for a terminal: quoted and escaped where it holds what a terminal obeys.
pub const plain := fn(content: String) -> String {
    for character in content {
        if text.is_unprintable(character.value()) {
            return f"{content:?}";
        }
    }
    return content;
};

/// What a person called something: 1 to 63 printable ASCII characters without a space and without the `#` and `@` that
/// `std/workflow` puts behind one.
pub const name_check := fn(name: String) -> Result(void, error.Error) {
    if not is_name(name) {
        let shown := text.truncate(name, NAME_BYTES_MAX);
        let rule := f"{NAME_BYTES_MAX} printable ASCII characters without space, `#` and `@`";
        return .error(error.create(.bad_name, f"`{shown}` is no name: 1 to {rule}"));
    }
};

pub const is_name := fn(name: String) -> b8 {
    for byte in name.bytes() {
        if *byte <= ' ' or *byte > '~' or *byte == '#' or *byte == '@' {
            return false;
        }
    }
    return name.count > 0 and name.count <= NAME_BYTES_MAX;
};
