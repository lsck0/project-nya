//! What a job and a workflow are given while they run.
//!
//! A workflow is ordinary code that runs from its beginning at every continuation. Each call on its `Run` is a step with
//! a place in the order: where the place is recorded the call gives what is recorded, and where it is not the call does
//! its work and records it. Every record is written in one transaction with a renewal of the lease that is conditional
//! on the claim, so a worker that lost the job writes nothing, whatever it still believes. While nobody else claimed
//! the job, what it did counts, however long it took.
//!
//! An error of any call on the run ends the attempt, even where the program catches it: the worker goes by
//! `Attempt.halt`, not by what the function returns.
scope run;

const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const hash := scope "std/hash";
const iter := scope "std/iter";
const kinds := scope "std/workflow/kind";
const list := scope "std/list";
const log := scope "std/log";
const map := scope "std/map";
const math := scope "std/math";
const meta := scope "std/meta";
const model := scope "std/workflow/model";
const orm := scope "std/orm";
const queues := scope "std/workflow/queue";
const random := scope "std/random";
const slice := scope "std/slice";
const text := scope "std/text";
const time := scope "std/time";
const .{ JobId, JobRow, SignalRow, Sort, State, StepRow, UndoRow, Waits, sql } := model;

/// Steps of one run. One that needs more goes on in a child.
pub const STEPS_MAX: u32 = 1024;
pub const WAITS_MAX: u64 = 32;

/// Why the attempt goes no further, decided once.
pub const Halt := union {
    none;
    /// The row is written: it waits, or it has ended.
    settled;
    lease_lost;
    cancelled;
    /// The code asks for other steps than the recorded ones.
    changed: String;
    /// Of a replay: the code states a higher version, so the run would go on with the new steps from here.
    replaced: String;
    /// No attempt will do better.
    refused: String;
    failed: String;
    /// Of a replay, which came to where the history ends.
    history_ended;
};

pub const Attempt := struct {
    queue: *queues.Queue;
    /// As it was claimed. `job.attempts` counts this attempt.
    job: JobRow;
    /// As it was queued, `model.value_read` reads it.
    #secret
    argument: Slice(*u8) = .{};
    /// Freed after the attempt.
    memory: *mut arena.Arena;
    halt: Halt = .none;
    is_replay: b8 = false;
};

/// The same at every attempt, for whoever has to refuse a repeat.
pub const Attempt.key := fn(attempt: *Attempt) -> String {
    return attempt.job.token;
};

pub const Attempt.is_last := fn(attempt: *Attempt) -> b8 {
    return attempt.job.attempts >= attempt.job.attempts_max;
};

/// Sets `halt` unless one is set, and gives the error for it.
pub const Attempt.stop := fn(attempt: *mut Attempt, halt: Halt) -> error.Error {
    if attempt.halt is .none {
        attempt.halt = halt;
    }
    let id := s64.(attempt.job.id);
    return switch attempt.halt {
        case .none, .settled: { error.create(.suspended, f"job {id} waits or has ended; pass this error on") };
        case .lease_lost: { error.create(.lease_lost, f"another worker may have job {id}") };
        case .cancelled: { error.create(.cancelled, f"job {id} was cancelled") };
        case .changed(reason), .replaced(reason): { error.create(.changed, reason) };
        case .refused(reason): { error.create(.refused, reason) };
        case .failed(reason): { error.create(.failed, reason) };
        case .history_ended: { error.create(.history_ended, f"the history of run {id} ends here") };
    };
};

/// An error after which there is no further attempt: `return .error(attempt.refuse("no such address"));`.
pub const Attempt.refuse := fn(attempt: *mut Attempt, reason: String) -> error.Error {
    return attempt.stop(.refused(attempt.kept_text(reason)));
};

const Attempt.kept_text := fn(attempt: *Attempt, words: String) -> String {
    return arena.print(attempt.memory, text.truncate(words, model.ERROR_BYTES_MAX)).or("no memory for the reason");
};

/// The attempt failed, unless it stopped for another reason before.
const Attempt.fail := fn(attempt: *mut Attempt, failure: *error.Error) {
    if attempt.halt is .none {
        attempt.halt = .failed(attempt.kept_text(f"{failure.name}: {failure.message}"));
    }
};

/// Takes the lease anew in one conditional statement, and with it finds out whether the job is still this attempt's:
/// `.none` where it is not, else whether somebody asked to cancel it. The number of the claim decides and not the
/// clock: a lease that ran out before anybody else took the job is as good as one that did not.
pub const Attempt.lease_take := fn(attempt: *Attempt, now: time.Instant) -> Result(?b8, error.Error) {
    // The row read lives for this call only, not for the rest of the attempt.
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let job := &attempt.job;
    let end := queues.later(now, job.lease);
    let held := attempt.queue.store.first(
        context.temporary,
        sql"update workflow_jobs set leased = {now}, lease_end = {end}
            where id = {job.id} and state = {State.running} and claim = {job.claim} returning is_cancel_asked",
    )!;
    return .value(if let .some(row) := held { .some(row.is_cancel_asked) } else { .none });
};

/// `lease_take` for what only goes on with the job in hand.
pub const Attempt.hold := fn(attempt: *mut Attempt, now: time.Instant) -> Result(b8, error.Error) {
    let .some(is_cancel_asked) := attempt.lease_take(now)! else {
        return .error(attempt.stop(.lease_lost));
    };
    return .value(is_cancel_asked);
};

/// What every call that records something asks first. In a transaction of the code's own, what the call writes would be
/// undone with it while the attempt believes it. `called` and the step's `name` are only put into words where the call is
/// refused.
const Attempt.call_begin := fn(attempt: *mut Attempt, called: String, name: ?String) -> Result(void, error.Error) {
    if not (attempt.halt is .none) {
        return .error(attempt.stop(.settled));
    }
    if attempt.queue.connection.is_in_transaction() {
        let said := if let .some(step) := name {
            f"{called} `{text.truncate(step, model.NAME_BYTES_MAX)}`"
        } else {
            called
        };
        return .error(attempt.refuse(f"{said} inside a transaction that the code began; call it before or after"));
    }
};

/// `hold` before something new begins, which a cancelled job does not do.
const Attempt.hold_to_begin := fn(attempt: *mut Attempt, now: time.Instant) -> Result(void, error.Error) {
    if attempt.hold(now)! {
        return .error(attempt.stop(.cancelled));
    }
};

/// Takes the lease anew and tells whether to go on: it fails with `lease_lost` once another worker has the job, and with
/// `cancelled`; pass either on. A `Worker` renews the lease by itself while the body runs, so a long job calls this to
/// hear of a cancel, and one under `Queue.run_next` to keep its lease too. It may stand in a transaction,
/// `Run.transact`'s or the code's own: undone with that, the lease is as it was, and the claim decides.
pub const Attempt.renew := fn(attempt: *mut Attempt) -> Result(void, error.Error) {
    if attempt.is_replay {
        return .value(.{});
    }
    if not (attempt.halt is .none) {
        return .error(attempt.stop(.settled));
    }
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    attempt.hold_to_begin(context.clock.now())!;
};

/// Ends a job in the same transaction as what `body` writes through the queue's connection, so those writes happen
/// exactly once. The last thing a job does.
pub const Attempt.finish := fn(
    attempt: *mut Attempt,
    $body: fn() -> Result(void, error.Error),
    site: meta.Location = meta.caller(),
) -> Result(void, error.Error) {
    if attempt.job.version > 0 {
        return .error(attempt.refuse("a workflow ends when its function returns; its writes go in `Run.transact`"));
    }
    attempt.call_begin("`finish`", .none)!;
    let ended := attempt.queue.connection.transaction(
        fn[attempt]() -> Result(void, error.Error) {
            let now := context.clock.now();
            attempt.hold_to_begin(now)!;
            body()!;
            let store := &attempt.queue.store;
            let mut row := model.job_get(store, context.temporary, attempt.job.id)!;
            queues.end(store, &mut row, .done, "", now)!;
        },
        site,
    );
    if let .error(failure) := ended {
        // Its writes are undone, so the job is not done, even where its code catches this.
        attempt.fail(&failure);
        return .error(failure);
    }
    attempt.halt = .settled;
};

// Workflows.

pub const StepOptions := struct {
    /// Higher than what is recorded at this place, the step replaces that and everything after it, and the run goes on
    /// from here with the new code.
    version: u32 = 1;
};

/// What the body of a step is given.
pub const Step := struct {
    /// For the receiver of the effect. The same whenever this step of this run is repeated, also after a change of the
    /// steps before it.
    key: String;
    /// From 1. Above it the effect may have happened already.
    attempt: u32;
};

pub const Run := struct {
    attempt: Attempt;
    /// The recorded steps that count, by position. A value is read when its step is asked for.
    records: Slice(*StepRow) = .{};
    /// What those that are done recorded, by `StepRow.id` and only for the steps that wrote a value, read in one go.
    values: Slice(*Recorded) = .{};
    position: u32 = 0;
    /// How often each name was used by the steps so far, to tell the second `charge` from the first.
    names: map.Map(String, u32);
    is_in_step: b8 = false;
};

/// The value that one step recorded.
const Recorded := struct {
    step: s64;
    bytes: Slice(*u8);
};

/// Reads the history of the job that was claimed.
pub const Run.create := fn(attempt: Attempt) -> Result(Run, error.Error) {
    let filter := orm.where(StepRow, .job, .equal, attempt.job.id).where(.superseded, .equal, 0).order_by(.position);
    let records := attempt.queue.store.workflow_steps.select(attempt.memory, filter)!;
    let values := values_read(&attempt.queue.store, attempt.memory, attempt.job.id)!;
    return .value(.{ attempt, records, values, names = map.Map(String, u32).create(attempt.memory) });
};

/// Every value of the steps that count, by step, in one statement and not one for each step at each continuation.
const values_read := fn(store: *Store, memory: *mut arena.Arena, job: JobId) -> Result(Slice(*Recorded), error.Error) {
    let mut values := list.DynamicArray(Recorded).create(memory);
    let rows := store.all(
        memory,
        sql"select v.step as step, v.bytes as bytes from workflow_values v join workflow_steps s on s.id = v.step
            where v.job = {job} and v.holds = {model.Holds.step} and s.superseded = 0 order by v.step",
    )!;
    for row in rows {
        _ = values.push(.{ step = row.step, bytes = row.bytes })!;
    }
    return .value(values.items);
};

/// The version the run was queued under: `if run.version() >= 2 { ... }` is a step that older runs go without.
pub const Run.version := fn(run: *Run) -> u32 {
    return run.attempt.job.version;
};

/// Where one call stands.
const Place := struct {
    position: u32;
    sort: Sort;
    version: u32;
    /// `charge`, or `charge#2`.
    label: String;
    record: ?StepRow = .none;
};

const Place.is_done := fn(place: *Place) -> b8 {
    return if let .some(record) := &place.record { record.state == .done } else { false };
};

/// How a child and an undo are found again by the call that made them.
const Place.versioned := fn(place: *Place) -> String {
    return f"{place.label}@{place.version}";
};

const Run.label_of := fn(run: *Run, name: String) -> Result(String, error.Error) {
    let .some(used) := run.names.get_pointer(name) else {
        return .value(name);
    };
    return .value(arena.print(run.attempt.memory, f"{name}#{*used + 1}")!);
};

const Run.key_of := fn(run: *Run, label: String, version: u32) -> Result(String, error.Error) {
    return .value(arena.print(run.attempt.memory, f"{run.attempt.job.token}.{label}@{version}")!);
};

/// The key the next step called `name` will have, for an undo that is registered before the step it takes back.
pub const Run.key := fn(run: *Run, name: String, options: StepOptions = .{}) -> Result(String, error.Error) {
    return run.key_of(run.label_of(name)!, options.version);
};

/// The place of the next call, held against what is recorded there.
const Run.next_place := fn(run: *mut Run, sort: Sort, name: String, version: u32) -> Result(Place, error.Error) {
    let attempt := &mut run.attempt;
    if run.is_in_step {
        return .error(attempt.refuse(f"`{name}` is a step inside another step, which a replay could not tell apart"));
    }
    attempt.call_begin("the step", .some(name))!;
    if not model.is_name(name) {
        return .error(attempt.refuse("a step's name is 1 to 63 printable ASCII characters without space, `#` and `@`"));
    }
    if run.position == STEPS_MAX {
        return .error(attempt.refuse(f"a run has at most {STEPS_MAX} steps; go on in a child"));
    }
    let label := run.label_of(name)!;
    let mut place := Place.{ position = run.position, sort, version, label };
    if run.position < run.records.count {
        let record := &run.records[run.position];
        if record.name == label and record.sort == sort and record.version == version {
            place.record = .some(*record);
        } else if version > record.version and not attempt.is_replay {
            // The code says that this step is another one now.
            run.steps_replace(&place)!;
        } else {
            let asked := f"`{label}`, {sort}, version {version}";
            let recorded := f"`{record.name}`, {record.sort}, version {record.version}";
            let reason := attempt.kept_text(
                f"step {run.position} is recorded as {recorded}, and the code asks for {asked}",
            );
            return .error(attempt.stop(if version > record.version { .replaced(reason) } else { .changed(reason) }));
        }
    }
    if attempt.is_replay and not place.is_done() {
        return .error(attempt.stop(.history_ended));
    }
    let used := run.names.ensure(name, 0)!;
    *used.value += 1;
    run.position += 1;
    return .value(place);
};

const Run.steps_replace := fn(run: *mut Run, place: *Place) -> Result(void, error.Error) {
    let attempt := &mut run.attempt;
    attempt.queue.connection.transaction(
        fn[attempt, place]() -> Result(void, error.Error) {
            attempt.hold_to_begin(context.clock.now())!;
            queues.supersede(&attempt.queue.store, attempt.job.id, place.position)!;
        },
    )!;
    log.info(
        "a run goes on with new steps",
        .{ run = s64.(attempt.job.id), from = place.position, step = place.label, version = place.version },
    );
    run.records = run.records[..place.position];
};

/// Writes the place's record, inside the transaction that holds the lease.
const Run.record_put := fn(
    run: *mut Run,
    place: *mut Place,
    now: time.Instant,
    $change: fn(row: *mut StepRow),
) -> Result(void, error.Error) {
    let store := &run.attempt.queue.store;
    if let .some(record) := place.record {
        let mut row := record;
        change(&mut row);
        store.workflow_steps.update(&mut row, .{ .state, .met, .failures, .attempts, .last_error, .started, .ended })!;
        place.record = .some(row);
    } else {
        let mut row := StepRow.{
            job = run.attempt.job.id,
            position = place.position,
            name = place.label,
            sort = place.sort,
            version = place.version,
            state = .running,
            started = now,
        };
        change(&mut row);
        store.workflow_steps.insert(&mut row)!;
        place.record = .some(row);
    }
};

/// The record of a call that is done, with its value. The job's attempts count from here again, since it got further.
const Run.done_put := fn(
    run: *mut Run,
    place: *mut Place,
    now: time.Instant,
    value: Slice(*u8),
    $change: fn(row: *mut StepRow),
) -> Result(void, error.Error) {
    run.record_put(
        place,
        now,
        fn[now](row) {
            row.state = .done;
            row.ended = .some(now);
            row.last_error = "";
            change(row);
        },
    )!;
    let job := &run.attempt.job;
    let store := &run.attempt.queue.store;
    if value.count > 0 {
        let .some(record) := &place.record else {
            unreachable("it was put just now");
        };
        model.value_put(store, job.id, .step, s64.(record.id), value)!;
    }
    if job.attempts > 1 {
        _ = store.execute(sql"update workflow_jobs set attempts = 1 where id = {job.id}")!;
        job.attempts = 1;
    }
};

/// An error leaves its mark on the attempt, so a program that catches it cannot go on along a path that no replay would
/// find again.
const Run.marked := fn(run: *mut Run, result: Result($T, error.Error)) -> Result(T, error.Error) {
    if let .error(failure) := &result {
        run.attempt.fail(failure);
    }
    return result;
};

const Run.recorded := fn(run: *Run, T: type, place: *Place) -> Result(T, error.Error) {
    let .some(record) := &place.record else {
        unreachable("only a place with a record is done");
    };
    // Nothing is read of a value that is none.
    if T == void {
        return .value(.{});
    }
    // Written before this attempt began, so what `Run.create` read is all there is.
    let at := slice.partition_point(run.values, fn[record](held) held.step < s64.(record.id));
    let is_there := at < run.values.count and run.values[at].step == s64.(record.id);
    let bytes: Slice(*u8) = if is_there { run.values[at].bytes } else { .{} };
    return step_read(T, bytes, run.attempt.memory, record);
};

/// Of a step whose value may have been written during this attempt, as a wait's.
const step_value := fn(
    T: type,
    queue: *queues.Queue,
    memory: *mut arena.Arena,
    record: *StepRow,
) -> Result(T, error.Error) {
    if T == void {
        return .value(.{});
    }
    let bytes := model.value_get(&queue.store, memory, record.job, .step, s64.(record.id))!;
    return step_read(T, bytes, memory, record);
};

const step_read := fn(
    T: type,
    bytes: Slice(*u8),
    memory: *mut arena.Arena,
    record: *StepRow,
) -> Result(T, error.Error) {
    let where := f"value of `{record.name}`, step {record.position} of workflow_jobs {s64.(record.job)}";
    return model.value_read(T, bytes, memory, where);
};

/// Runs `body` and records its value. Outside a transaction, so a crash between the effect and the record runs it again,
/// at least once, with the same `step.key`.
///
/// What it expects to fail it returns as a value. An error is tried again and at last ends the run.
pub const Run.step := fn(
    run: *mut Run,
    name: String,
    $body: fn(step: *mut Step) -> Result($T, error.Error),
    options: StepOptions = .{},
) -> Result(T, error.Error) {
    return run.marked(run.step_run(name, body, options));
};

const Run.step_run := fn(
    run: *mut Run,
    name: String,
    $body: fn(step: *mut Step) -> Result($T, error.Error),
    options: StepOptions,
) -> Result(T, error.Error) {
    let mut place := run.next_place(.step, name, options.version)!;
    if place.is_done() {
        return run.recorded(T, &place);
    }
    let attempt := &mut run.attempt;
    let connection := attempt.queue.connection;
    connection.transaction(
        fn[run, mut place]() -> Result(void, error.Error) {
            let now := context.clock.now();
            run.attempt.hold_to_begin(now)!;
            run.record_put(
                &mut place,
                now,
                fn(row) {
                    row.state = .running;
                    row.attempts = math.add_saturate(row.attempts, 1);
                },
            )!;
        },
    )!;
    let value := switch run.body_run(&place, body) {
        case .value(value): { value };
        case .error(failure): {
            run.step_failed(&mut place, &failure);
            return .error(failure);
        };
    };
    let written := switch model.value_write(attempt.memory, value) {
        case .value(written): { written };
        // The effect is there, and doing it again gives no smaller value.
        case .error(failure): return .error(attempt.refuse(f"the value of step `{place.label}`: {failure.message}"));
    };
    connection.transaction(
        fn[run, mut place, written]() -> Result(void, error.Error) {
            let now := context.clock.now();
            // Whether cancelled or not: the effect happened, and its undo may need the value.
            _ = run.attempt.hold(now)!;
            run.done_put(&mut place, now, written, fn(_) {})!;
        },
    )!;
    return .value(value);
};

/// Runs `body` in the transaction that records it: what it writes through the queue's connection happens exactly once.
/// It holds the database's one write lock meanwhile, so it calls nobody outside.
pub const Run.transact := fn(
    run: *mut Run,
    name: String,
    $body: fn(step: *mut Step) -> Result($T, error.Error),
    options: StepOptions = .{},
) -> Result(T, error.Error) {
    return run.marked(run.transact_run(name, body, options));
};

const Run.transact_run := fn(
    run: *mut Run,
    name: String,
    $body: fn(step: *mut Step) -> Result($T, error.Error),
    options: StepOptions,
) -> Result(T, error.Error) {
    let mut place := run.next_place(.transact, name, options.version)!;
    if place.is_done() {
        return run.recorded(T, &place);
    }
    let result := run.attempt.queue.connection.transaction(
        fn[run, mut place]() -> Result(T, error.Error) {
            let now := context.clock.now();
            run.attempt.hold_to_begin(now)!;
            let value := run.body_run(&place, body)!;
            let written := model.value_write(run.attempt.memory, value)!;
            // A copy, so a transaction that fails later leaves the place as it was.
            let mut recorded := place;
            run.done_put(&mut recorded, now, written, fn(row) { row.attempts = math.add_saturate(row.attempts, 1); })!;
            return .value(value);
        },
    );
    if let .error(failure) := result {
        run.step_failed(&mut place, &failure);
    }
    return result;
};

/// A step draws from a stream of its own, so the one of the code around it goes on the same whether the step runs or its
/// record is read.
const Run.body_run := fn(
    run: *mut Run,
    place: *Place,
    $body: fn(step: *mut Step) -> Result($T, error.Error),
) -> Result(T, error.Error) {
    let before := if let .some(record) := &place.record { record.attempts } else { 0 };
    let is_counted := place.sort == .step;
    let mut step := Step.{
        key = run.key_of(place.label, place.version)!,
        attempt = if is_counted { math.max(before, 1) } else { math.add_saturate(before, 1) },
    };
    run.is_in_step = true;
    defer run.is_in_step = false;
    with context.random = stream_of(step.key) {
        return @trace("workflow.step") { body(&mut step) };
    }
};

pub const stream_of := fn(key: String) -> random.Generator {
    return random.create(.{ seed = hash.xxh3(key.bytes()), name = "workflow" });
};

/// Notes on the record why the step failed. That is for whoever looks; the job's own row is what decides.
const Run.step_failed := fn(run: *mut Run, place: *mut Place, failure: *error.Error) {
    let attempt := &mut run.attempt;
    if not (attempt.halt is .none or attempt.halt is .refused) {
        return;
    }
    let reason := attempt.kept_text(f"{failure.name}: {failure.message}");
    let is_transact := place.sort == .transact;
    let noted := attempt.queue.connection.transaction(
        fn[run, place, reason, is_transact]() -> Result(void, error.Error) {
            let now := context.clock.now();
            _ = run.attempt.hold(now)!;
            run.record_put(
                place,
                now,
                fn[is_transact, reason](row) {
                    row.state = .failed;
                    // The transaction that would have counted it was undone.
                    row.attempts = math.add_saturate(row.attempts, if is_transact { 1 } else { 0 });
                    row.last_error = reason;
                },
            )!;
        },
    );
    if let .error(problem) := noted {
        log.warn("a step's failure was not recorded", .{ run = s64.(attempt.job.id), step = place.label, problem });
    }
};

// Undos and children.

/// Should the run fail or be cancelled, `target` is queued with the argument, the last registered first and each after
/// the one before it is done. It is a job, so it runs even where the workflow's code no longer can. Registered after the
/// step it takes back, it misses the effect of a step that never got recorded; `Run.key` lets it come first. Where steps
/// are replaced and this one comes to another argument, both are taken back.
pub const Run.undo := fn(
    run: *mut Run,
    name: String,
    $target: meta.Declaration,
    argument: kinds.ArgumentOf(target) = meta.default(kinds.ArgumentOf(target)),
    options: StepOptions = .{},
) -> Result(void, error.Error) {
    return run.marked(run.undo_put(name, kinds.of(target), argument, options));
};

const Run.undo_put := fn(
    run: *mut Run,
    name: String,
    kind: *kinds.Kind,
    argument: $T,
    options: StepOptions,
) -> Result(void, error.Error) {
    let mut place := run.next_place(.undo, name, options.version)!;
    if place.is_done() {
        return .value(.{});
    }
    let written := model.value_write(run.attempt.memory, argument)!;
    run.attempt.queue.connection.transaction(
        fn[run, mut place, kind, written]() -> Result(void, error.Error) {
            let now := context.clock.now();
            _ = run.attempt.hold(now)!;
            let store := &run.attempt.queue.store;
            let registered := place.versioned();
            let job := run.attempt.job.id;
            // What a step that was replaced since did still has to be taken back, and so has what its successor did. Only
            // the same undo with the same argument stands once.
            let filter := orm.where(UndoRow, .job, .equal, job).where(.name, .equal, registered).order_by(.repeat);
            let before := store.workflow_undos.select(context.temporary, filter)!;
            let is_there := before
                |> iter.any(fn[kind, written](undo) undo.kind == kind.name and slice.equal(undo.argument, written));
            if is_there {
                log.info("an undo is registered already", .{ run = s64.(job), undo = registered });
            } else {
                let repeat := convert.exact(u32, before.count);
                let mut row := UndoRow.{ job, name = registered, repeat, kind = kind.name, argument = written };
                store.workflow_undos.insert(&mut row)!;
            }
            run.done_put(&mut place, now, .{}, fn(_) {})!;
        },
    )!;
};

/// Queues a job of this run's own, once however often the step is repeated. When the run ends otherwise than done, its
/// children are cancelled; when a child ends, a run that waits for it goes on.
pub const Run.child := fn(
    run: *mut Run,
    name: String,
    $target: meta.Declaration,
    argument: kinds.ArgumentOf(target) = meta.default(kinds.ArgumentOf(target)),
    options: queues.PushOptions = .{},
    step: StepOptions = .{},
) -> Result(JobId, error.Error) {
    return run.marked(run.child_put(name, kinds.of(target), argument, options, step));
};

const Run.child_put := fn(
    run: *mut Run,
    name: String,
    kind: *kinds.Kind,
    argument: $T,
    options: queues.PushOptions,
    step: StepOptions,
) -> Result(JobId, error.Error) {
    if not (options.unique is .no) {
        return .error(run.attempt.refuse("a child is unique by its step; `unique` would give another run's job"));
    }
    let mut place := run.next_place(.child, name, step.version)!;
    if place.is_done() {
        let .some(record) := &place.record else {
            unreachable("only a place with a record is done");
        };
        return .value(model.id_of(record.met));
    }
    let mut wanted := queues.Wanted.of(kind, model.value_write(run.attempt.memory, argument)!);
    wanted.options = options;
    wanted.parent_step = arena.print(run.attempt.memory, place.versioned())!;
    wanted.parent_position = place.position;
    wanted.token = run.key_of(place.label, place.version)!;
    return run.attempt.queue.connection.transaction(
        fn[run, mut place, mut wanted]() -> Result(JobId, error.Error) {
            let now := context.clock.now();
            run.attempt.hold_to_begin(now)!;
            let store := &run.attempt.queue.store;
            let id := if let .some(there) := run.child_found(&wanted)! {
                there
            } else {
                wanted.parent = .some(&run.attempt.job);
                queues.enqueue(store, &wanted, now)!.id
            };
            run.done_put(&mut place, now, .{}, fn[id](row) { row.met = s64.(id); })!;
            return .value(id);
        },
    );
};

/// The child this step started before its record was replaced. Its receiver knows it by the key of this step, so a second
/// one is not started, and one of another kind is a change of the code.
const Run.child_found := fn(run: *mut Run, wanted: *queues.Wanted) -> Result(?JobId, error.Error) {
    let attempt := &mut run.attempt;
    let store := &attempt.queue.store;
    let found := store.first(
        context.temporary,
        sql"select id, kind from workflow_jobs where parent = {attempt.job.id} and parent_step = {wanted.parent_step}",
    )!;
    let .some(there) := found else {
        return .value(.none);
    };
    let id := s64.(there.id);
    if there.kind != wanted.kind {
        let asked := f"the code asks for a `{wanted.kind}`; raise the step's version";
        let said := f"child {id}, {wanted.parent_step}, is a `{model.plain(there.kind)}`, and {asked}";
        return .error(attempt.stop(.changed(attempt.kept_text(said))));
    }
    if not slice.equal(model.value_get(store, context.temporary, there.id, .argument)!, wanted.argument) {
        log.warn(
            "a child keeps its first argument; raise the step's version for another child",
            .{ run = s64.(attempt.job.id), child = id, step = wanted.parent_step },
        );
    }
    return .value(.some(there.id));
};

// Waiting.

pub const Wait := union {
    /// From `Queue.signal`.
    signal: String;
    /// Counted from when the run first came to this step.
    timer: time.Duration;
    until: time.Instant;
    /// That it ended, however it did.
    child: JobId;
    /// That every child started before this step ended.
    children;
};

pub const Waited := struct {
    /// Of the first in the list that was met. 0 where all were waited for.
    index: u64;
    /// Children that ended otherwise than done.
    failures: u64;
    record: StepRow;
    queue: *queues.Queue;
    memory: *mut arena.Arena;
};

/// What came with the signal, or the child's result.
pub const Waited.read := fn(waited: *Waited, T: type) -> Result(T, error.Error) {
    return step_value(T, waited.queue, waited.memory, &waited.record);
};

/// What one look came to.
const Look := struct {
    is_met: b8 = false;
    failures: u64 = 0;
    value: Slice(*u8) = .{};
    /// When it is met without anybody doing anything.
    due: time.Instant = model.FAR;
};

/// Goes on once one of `waits` is met. Which one is decided in one transaction and recorded, so a signal that comes in
/// the same moment as a timeout is either in time or late, and stays so.
pub const Run.wait_any := fn(
    run: *mut Run,
    name: String,
    waits: Slice(*Wait),
    options: StepOptions = .{},
) -> Result(Waited, error.Error) {
    return run.marked(run.wait(name, waits, false, options));
};

/// Goes on once every one of `waits` is met. What came with a signal is read by a `wait_signal` after it.
pub const Run.wait_all := fn(
    run: *mut Run,
    name: String,
    waits: Slice(*Wait),
    options: StepOptions = .{},
) -> Result(Waited, error.Error) {
    return run.marked(run.wait(name, waits, true, options));
};

pub const Run.sleep := fn(
    run: *mut Run,
    name: String,
    duration: time.Duration,
    options: StepOptions = .{},
) -> Result(void, error.Error) {
    let waits: Wait[1] = .{ .timer(duration) };
    _ = run.wait_any(name, waits[..], options)!;
};

/// What came with the signal `name`, `.none` once `timeout` has passed.
pub const Run.wait_signal := fn(
    run: *mut Run,
    name: String,
    T: type,
    timeout: ?time.Duration = .none,
    options: StepOptions = .{},
) -> Result(?T, error.Error) {
    let waits: Wait[2] = .{ .signal(name), .timer(timeout.or(.{})) };
    let count: u64 = if timeout is .some(_) { 2 } else { 1 };
    let waited := run.wait_any(name, waits[..count], options)!;
    if waited.index == 1 {
        return .value(.none);
    }
    return .value(.some(run.marked(waited.read(T))!));
};

/// The child's result, `.none` where it ended otherwise than done.
pub const Run.wait_child := fn(
    run: *mut Run,
    name: String,
    $target: meta.Declaration,
    id: JobId,
    options: StepOptions = .{},
) -> Result(?kinds.ResultOf(target), error.Error) {
    let waits: Wait[1] = .{ .child(id) };
    let waited := run.wait_any(name, waits[..], options)!;
    if waited.failures > 0 {
        return .value(.none);
    }
    return .value(.some(run.marked(waited.read(kinds.ResultOf(target)))!));
};

/// Waits for all children started so far and gives how many ended otherwise than done.
pub const Run.wait_children := fn(run: *mut Run, name: String, options: StepOptions = .{}) -> Result(u64, error.Error) {
    let waits: Wait[1] = .{ .children };
    return .value(run.wait_any(name, waits[..], options)!.failures);
};

const Run.wait := fn(
    run: *mut Run,
    name: String,
    waits: Slice(*Wait),
    is_all: b8,
    options: StepOptions,
) -> Result(Waited, error.Error) {
    if waits.count == 0 or waits.count > WAITS_MAX {
        return .error(run.attempt.refuse(f"`{name}` waits for {waits.count} things, and may for 1 to {WAITS_MAX}"));
    }
    let mut place := run.next_place(.wait, name, options.version)!;
    if not place.is_done() {
        let is_met := run.attempt.queue.connection.transaction(
            fn[run, mut place, name, waits, is_all]() -> Result(b8, error.Error) {
                return run.wait_decide(&mut place, name, waits, is_all);
            },
        )!;
        if not is_met {
            return .error(run.attempt.stop(.settled));
        }
    }
    let .some(record) := place.record else {
        unreachable("a wait that is met is recorded");
    };
    return .value(
        .{
            index = convert.exact(u64, math.max(record.met, 0)),
            failures = convert.exact(u64, math.max(record.failures, 0)),
            record,
            queue = run.attempt.queue,
            memory = run.attempt.memory,
        },
    );
};

/// Looks, and in the same transaction either records what was decided or gives the job back until something moves.
/// Whoever brings a signal or ends a child writes before this transaction, and is seen, or after it, and wakes the job.
const Run.wait_decide := fn(
    run: *mut Run,
    place: *mut Place,
    name: String,
    waits: Slice(*Wait),
    is_all: b8,
) -> Result(b8, error.Error) {
    let now := context.clock.now();
    run.attempt.hold_to_begin(now)!;
    let written := if let .some(record) := &place.record { record.started } else { now };
    // A clock that ran ahead wrote it, and a timer counted from there would come so much too late.
    let started := if written > queues.later(now, model.CLOCK_SLACK) { now } else { written };
    let mut first: ?u64 = .none;
    let mut value: Slice(*u8) = .{};
    let mut met: u64 = 0;
    let mut failures: u64 = 0;
    // The next time worth a look: the earliest of the ones waited for.
    let mut due := model.FAR;
    for index in 0 .. waits.count {
        let look := run.look(&waits[index], place, started, now)!;
        if look.is_met {
            met += 1;
            if first is .none {
                first = .some(index);
                value = look.value;
            }
            if is_all or first == .some(index) {
                failures += look.failures;
            }
        } else {
            due = math.min(due, look.due);
        }
    }
    let is_met := if is_all { met == waits.count } else { met > 0 };
    if is_met {
        let index := if is_all { 0 } else { convert.exact(s64, first.or(0)) };
        let kept: Slice(*u8) = if is_all { .{} } else { value };
        run.done_put(
            place,
            now,
            kept,
            fn[index, failures](row) {
                row.met = index;
                row.failures = convert.exact(s64, failures);
            },
        )!;
        return .value(true);
    }
    run.record_put(
        place,
        now,
        fn[started](row) {
            row.state = .waiting;
            row.started = started;
        },
    )!;
    let store := &run.attempt.queue.store;
    let mut row := model.job_get(store, context.temporary, run.attempt.job.id)!;
    queues.wait_put(&mut row, waits_kind(waits), name, due, now);
    row.attempts = 0;
    store.workflow_jobs.update(&mut row, model.JOB_MOVED)!;
    return .value(false);
};

const Run.look := fn(
    run: *mut Run,
    wait: *Wait,
    place: *Place,
    started: time.Instant,
    now: time.Instant,
) -> Result(Look, error.Error) {
    let store := &run.attempt.queue.store;
    let job := run.attempt.job.id;
    switch wait {
        case .signal(name): {
            let filter := orm.where(SignalRow, .job, .equal, job).where(.name, .equal, *name);
            let .some(signal) := store.workflow_signals.first(run.attempt.memory, filter)! else {
                return .value(.{});
            };
            return .value(.{ is_met = true, value = signal.value });
        };
        case .timer(duration): {
            let due := queues.later(started, *duration);
            return .value(.{ is_met = due <= now, due });
        };
        case .until(due): { return .value(.{ is_met = *due <= now, due = *due }); };
        case .child(id): {
            // Without the rest of the row: a child that this program cannot read has not ended for it.
            let found := store.first(
                run.attempt.memory,
                sql"select parent, ended is null as is_open, state = {State.done} as is_done
                    from workflow_jobs where id = {*id}",
            )!;
            let .some(child) := found else {
                // Somebody forgot it, so nobody will ever know more.
                return .value(.{ is_met = true, failures = 1 });
            };
            if child.parent != .some(job) {
                return .error(run.attempt.refuse(f"job {s64.(*id)} is no child of this run, and would not wake it"));
            }
            if child.is_open {
                return .value(.{});
            }
            let value := model.value_get(store, run.attempt.memory, *id, .result)!;
            return .value(.{ is_met = true, failures = if child.is_done { 0 } else { 1 }, value });
        };
        case .children: {
            let mine := orm.where(JobRow, .parent, .equal, job).where(.id, .greater, job).where(
                .parent_position,
                .less,
                place.position,
            );
            if store.workflow_jobs.count(mine.where_none(.ended))! > 0 {
                return .value(.{});
            }
            return .value(
                .{ is_met = true, failures = store.workflow_jobs.count(mine.where(.state, .not_equal, .done))! },
            );
        };
    }
};

/// What a person reads as the reason. `Queue` wakes the last three of them.
const waits_kind := fn(waits: Slice(*Wait)) -> Waits {
    let mut kind: ?Waits = .none;
    for wait in waits {
        let own: Waits = switch wait {
            case .signal(_): { .signal };
            case .timer(_), .until(_): { .timer };
            case .child(_), .children: { .child };
        };
        // A timeout beside it does not change what is waited for.
        kind = if kind is .none or kind == .some(.timer) or kind == .some(own) {
            .some(own)
        } else if own == .timer {
            kind
        } else {
            .some(.several)
        };
    }
    return kind.or(.several);
};
