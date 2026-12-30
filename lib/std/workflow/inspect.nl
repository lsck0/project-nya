//! What can be seen of the queue: lists, the whole history of one job, counts for each kind, the jobs in `context.live`,
//! and the replay of a run against its history. No argument, result or step's value shows a `#secret` part, and what the
//! database holds reaches a terminal through `model.plain`.
scope inspect;

const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const hash := scope "std/hash";
const io := scope "std/io";
const iter := scope "std/iter";
const kinds := scope "std/workflow/kind";
const list := scope "std/list";
const live := scope "std/live";
const math := scope "std/math";
const meta := scope "std/meta";
const model := scope "std/workflow/model";
const orm := scope "std/orm";
const queues := scope "std/workflow/queue";
const runs := scope "std/workflow/run";
const slice := scope "std/slice";
const text := scope "std/text";
const time := scope "std/time";
const workers := scope "std/workflow/worker";
const .{ FailureRow, JobId, JobRow, KindRow, SignalRow, State, StepRow, Store, UndoRow, sql } := model;

pub const LISTED_MAX: u64 = 1000;

pub const ListOptions := struct {
    state: ?State = .none;
    kind: String = "";
    /// Older than this one, for the next page.
    before: ?JobId = .none;
    count: u64 = 50;
};

/// A job of a list, and why it does not begin where its time has come.
pub const Listed := struct {
    job: JobRow;
    hindrance: queues.Hindrance = .none;
};

/// `17 order_ship pending, waits for a free worker until 2026-10-02T08:00:00Z, attempt 0 of 5 [its kind is paused]`
pub const Listed.format := fn(listed: *Listed, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{listed.job}")!;
    if listed.hindrance != .none {
        out.write(f" [{listed.hindrance.words()}]")!;
    }
};

pub const Listing := struct {
    rows: Slice(*Listed);
    /// Rows this program cannot read. They hide no other.
    refused: Slice(*orm.Unreadable);
};

pub const jobs_list := fn(
    store: *Store,
    memory: *mut arena.Arena,
    options: *ListOptions,
) -> Result(Listing, error.Error) {
    let mut filter := orm.every(JobRow);
    if let .some(state) := options.state {
        filter = filter.where(.state, .equal, state);
    }
    if options.kind.count > 0 {
        filter = filter.where(.kind, .equal, options.kind);
    }
    if let .some(before) := options.before {
        filter = filter.where(.id, .less, before);
    }
    filter = filter.order_by(.id, .descending).take(math.min(options.count, LISTED_MAX));
    let read := store.workflow_jobs.select_readable(memory, filter)!;
    let gate := queues.Gate.read(store, context.temporary)!;
    let now := context.clock.now();
    let mut rows := list.DynamicArray(Listed).create(memory);
    for job in read.rows {
        let is_due := job.state == .pending and job.run_at <= now;
        let hindrance := if is_due { gate.hindrance(job.kind, job.version_run) } else { .none };
        _ = rows.push(.{ job = *job, hindrance })!;
    }
    return .value(.{ rows = rows.items, refused = read.refused });
};

// One job.

pub const History := struct {
    job: JobRow;
    hindrance: queues.Hindrance;
    #secret
    argument: Slice(*u8);
    #secret
    result: Slice(*u8);
    /// Where the value of each step is read, one at a time, as `History.format` shows it: all of them together may be
    /// as many bytes as `VALUE_BYTES_MAX` times the steps of a run.
    store: *Store;
    /// Those that a change replaced too, `StepRow.superseded`, by position.
    steps: Slice(*StepRow);
    /// The attempts that failed, the oldest first. Before them were `job.failures_dropped` more.
    failures: Slice(*FailureRow);
    signals: Slice(*SignalRow);
    undos: Slice(*UndoRow);
    children: Slice(*JobRow);
    /// Rows of all these that this program cannot read, and which are therefore missing above.
    refused: Slice(*orm.Unreadable);
};

/// `.none` where no job has the id.
pub const history_read := fn(store: *Store, memory: *mut arena.Arena, id: JobId) -> Result(?History, error.Error) {
    let job := switch model.job_get(store, memory, id) {
        case .value(row): { row };
        case .error(failure): {
            if failure.name == "missing" {
                return .value(.none);
            }
            return .error(failure);
        };
    };
    let gate := queues.Gate.read(store, context.temporary)!;
    let is_due := job.state == .pending and job.run_at <= context.clock.now();
    let steps := orm.where(StepRow, .job, .equal, id).order_by(.position).order_by(.id);
    let failures := orm.where(FailureRow, .job, .equal, id).order_by(.id);
    let signals := orm.where(SignalRow, .job, .equal, id).order_by(.id);
    let undos := orm.where(UndoRow, .job, .equal, id).order_by(.id);
    let children := orm.where(JobRow, .parent, .equal, id).order_by(.id);
    let mut refused := list.DynamicArray(orm.Unreadable).create(memory);
    return .value(
        .some(
            .{
                job,
                hindrance = if is_due { gate.hindrance(job.kind, job.version_run) } else { .none },
                argument = model.value_get(store, memory, id, .argument)!,
                result = model.value_get(store, memory, id, .result)!,
                store,
                steps = readable(store.workflow_steps.select_readable(memory, steps)!, &mut refused)!,
                failures = readable(store.workflow_failures.select_readable(memory, failures)!, &mut refused)!,
                signals = readable(store.workflow_signals.select_readable(memory, signals)!, &mut refused)!,
                undos = readable(store.workflow_undos.select_readable(memory, undos)!, &mut refused)!,
                children = readable(store.workflow_jobs.select_readable(memory, children)!, &mut refused)!,
                refused = refused.items,
            },
        ),
    );
};

const readable := fn(read: orm.Readable($M), refused: *mut orm.Unreadable[]) -> Result(Slice(*M), error.Error) {
    refused.append(read.refused)!;
    return .value(read.rows);
};

/// The whole of it in lines a person reads.
pub const History.format := fn(history: *History, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    let job := &history.job;
    out.write(f"{Listed.{ job = *job, hindrance = history.hindrance }}\n")!;
    out.write(f"    queued {job.queued}")!;
    if job.version > 0 {
        out.write(f" under version {job.version}, last run by {job.version_run}")!;
    }
    if let .some(parent) := job.parent {
        out.write(f", child of {s64.(parent)} by {model.plain(job.parent_step)}")!;
    }
    if let .some(undone) := job.undoes {
        out.write(f", undoes a step of {s64.(undone)}")!;
    }
    if job.trace.count > 0 {
        out.write(f", trace {model.plain(job.trace)}")!;
    }
    out.write("\n")!;
    if let .some(deadline) := job.deadline {
        out.write(f"    deadline {deadline}\n")!;
    }
    if let .some(started) := job.started {
        out.write(f"    last attempt {started}, claim {job.claim}, by {model.plain(job.holder)}\n")!;
    }
    if let .some(ended) := job.ended {
        out.write(f"    ended {ended}\n")!;
    }
    shown_write(out, "argument", history.argument)!;
    for step in history.steps {
        // One value at a time, and it is gone once shown.
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        let value := model.value_get(history.store, context.temporary, job.id, .step, s64.(step.id))!;
        step_write(out, step, value)!;
    }
    if job.failures_dropped > 0 {
        out.write(f"    {job.failures_dropped} older failed attempts are not kept\n")!;
    }
    for failure in history.failures {
        out.write(f"    failed attempt {failure.claim}, {failure.started}, took {failure.ran}, by ")!;
        let trace := model.plain(failure.trace);
        out.write(f"{model.plain(failure.holder)}, span {trace}: {model.plain(failure.error)}\n")!;
    }
    for signal in history.signals {
        out.write(f"    signal {model.plain(signal.name)}, {signal.received}\n")!;
        shown_write(out, "value", signal.value)!;
    }
    for undo in history.undos {
        let by := if let .some(id) := undo.done_by { f"job {s64.(id)}" } else if undo.is_begun {
            "a forgotten job"
        } else {
            "nobody yet"
        };
        out.write(f"    undo {model.plain(undo.name)}")!;
        if undo.repeat > 0 {
            out.write(f", argument {undo.repeat + 1} of it,")!;
        }
        out.write(f" with {model.plain(undo.kind)}, by {by}\n")!;
        shown_write(out, "argument", undo.argument)!;
    }
    for child in history.children {
        out.write(f"    child {*child}\n")!;
    }
    for refused in history.refused {
        out.write(f"    a row of {refused.table}, key {refused.key.or(.{})}, holds in `{refused.column}` ")!;
        out.write("what this program cannot read\n")!;
    }
    shown_write(out, "result", history.result)!;
};

const step_write := fn(out: *mut io.Writer, step: *StepRow, value: Slice(*u8)) -> Result(void, error.Error) {
    out.write(f"    {step.position} {step.sort} {model.plain(step.name)} version {step.version} {step.state}")!;
    if step.superseded > 0 {
        out.write(f", replaced by change {step.superseded}")!;
    }
    out.write(f", {step.started}")!;
    if let .some(ended) := step.ended {
        out.write(f", took {ended.since(step.started).or(.{})}")!;
    }
    if step.attempts > 1 {
        out.write(f", {step.attempts} attempts")!;
    }
    if step.last_error.count > 0 {
        out.write(f": {model.plain(step.last_error)}")!;
    }
    out.write("\n")!;
    shown_write(out, "value", value)!;
};

/// The document of a value, each line further in than what it belongs to.
const shown_write := fn(out: *mut io.Writer, name: String, bytes: Slice(*u8)) -> Result(void, error.Error) {
    if bytes.count == 0 {
        return .value(.{});
    }
    // The text of a value is as long as the value, and no longer wanted once written.
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    out.write(f"        {name}:\n")!;
    for line in text.split(model.value_show(context.temporary, bytes), "\n") {
        if line.count > 0 {
            out.write(f"            {model.plain(line)}\n")!;
        }
    }
};

// Each kind.

pub const Statistics := struct {
    /// The counters since the database was made, and whether it is paused.
    kind: KindRow;
    /// Those that wait now, from the counters, so that nobody counts a million rows to know.
    pending: u64 = 0;
    running: u64 = 0;
    changed: u64 = 0;
    undoing: u64 = 0;
    /// Dead ones that nobody decided about yet.
    dead: u64 = 0;
    /// How long the job that is due longest has waited for its turn.
    behind: time.Duration = .{};
    /// Whether this program has the kind. What no program has stays queued.
    is_known: b8 = false;
    /// Whether the kind's own row could be read. Where not, its counters here are 0, and so is `pending`.
    is_readable: b8 = true;
};

/// `mail_send: 3 pending, 1 running, 0 changed, 0 undoing, 0 dead; behind 2s; 24 queued, 20 done, ...`
pub const Statistics.format := fn(
    statistics: *Statistics,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    let kind := &statistics.kind;
    out.write(if kind.name.count > 0 { model.plain(kind.name) } else { "every kind" })!;
    out.write(if kind.is_paused { ", paused: " } else { ": " })!;
    out.write(f"{statistics.pending} pending, {statistics.running} running, {statistics.changed} changed, ")!;
    out.write(f"{statistics.undoing} undoing, {statistics.dead} dead; behind {statistics.behind}; ")!;
    out.write(f"{kind.queued} queued, {kind.done} done, {kind.dead} died, {kind.expired} expired, ")!;
    out.write(f"{kind.cancelled} cancelled, {kind.reopened} run again; ")!;
    out.write(f"{kind.attempts} attempts, {kind.retried} retried, {kind.lapsed} lapsed, ")!;
    out.write(f"ran {kind.ran}")!;
    if not statistics.is_known {
        out.write(", not a kind of this program")!;
    }
    if not statistics.is_readable {
        out.write(", its counters cannot be read")!;
    }
};

pub const statistics_read := fn(store: *Store, memory: *mut arena.Arena) -> Result(Slice(*Statistics), error.Error) {
    let now := context.clock.now();
    let mut found := list.DynamicArray(Statistics).create(memory);
    let held := store.workflow_kinds.select_readable(memory, orm.every(KindRow))!;
    for row in held.rows {
        _ = found.push(.{ kind = *row })!;
    }
    for refused in held.refused {
        if let .some(.{ value = .text(name) }) := refused.key {
            _ = found.push(.{ kind = .{ name }, is_readable = false })!;
        }
    }
    // Few of these, and an index alone answers.
    let counted := store.all(
        memory,
        sql"select kind, state, count(*) as count from workflow_jobs
            where state in ({State.running}, {State.changed}, {State.undoing}, {State.dead}) group by state, kind",
    )!;
    for row in counted {
        let statistics := entry_of(&mut found, row.kind)!;
        let count := convert.exact(u64, row.count);
        switch row.state {
            case .running: { statistics.running = count; };
            case .changed: { statistics.changed = count; };
            case .undoing: { statistics.undoing = count; };
            case .dead: { statistics.dead = count; };
            case .pending, .done, .expired, .cancelled: {};
        }
    }
    for index in 0 .. found.items.count {
        let statistics := &mut found.items[index];
        statistics.pending = pending_of(statistics);
        statistics.behind = behind_of(store, statistics.kind.name, now)!;
    }
    for kind in kinds.KINDS {
        entry_of(&mut found, kind.name)!.is_known = true;
    }
    slice.sort_by(found.items, fn(left, right) left.kind.name.compare(&right.kind.name) == .less);
    return .value(found.items);
};

/// What was queued or let run again, less what ended and what is in another state.
const pending_of := fn(statistics: *Statistics) -> u64 {
    let kind := &statistics.kind;
    let mut left := math.add_saturate(kind.queued, kind.reopened);
    for ended in (kind.done, kind.dead, kind.expired, kind.cancelled) {
        left = math.subtract_saturate(left, ended);
    }
    let elsewhere := statistics.running + statistics.changed + statistics.undoing;
    return math.subtract_saturate(convert.saturate(u64, left), elsewhere);
};

/// By the first of each priority and version, a step in the index for each.
const behind_of := fn(store: *Store, kind: String, now: time.Instant) -> Result(time.Duration, error.Error) {
    let mut first := now;
    let mut lane := queues.lane_first(store, kind, u32.maximum)!;
    while let .some(here) := lane limit none {
        if let .some(waiting) := queues.first_waiting(store, kind, &here)! {
            first = math.min(first, waiting.run_at);
        }
        lane = queues.lane_next(store, kind, &here)!;
    }
    return .value(now.since(first).or(.{}));
};

const entry_of := fn(found: *mut Statistics[], name: String) -> Result(*mut Statistics, error.Error) {
    for index in 0 .. found.items.count {
        if found.items[index].kind.name == name {
            return .value(&mut found.items[index]);
        }
    }
    _ = found.push(.{ kind = .{ name } })!;
    return .value(&mut found.items[found.items.count - 1]);
};

// In `context.live`.

/// How often at most a worker brings what is shown up to the table, after something in it changed.
pub const BOARD_EVERY: time.Duration = time.seconds(1);

const JOB: live.Kind = .{
    name = "job",
    numbers = .{
        .{ name = "attempts" },
        // Since 1970, so that it is told apart from a duration by its size.
        .{ name = "next run", unit = .nanoseconds },
        .{ name = "claims" },
    },
    states = .{
        "running",
        "waits for a free worker",
        "waits for its time",
        "waits to try again",
        "waits for a timer",
        "waits for a signal",
        "waits for a child",
        "waits for several things",
        "waits for an undo",
        "waits for a person",
        "dead",
        "no kind of this program",
        "a higher version of the program had it",
        "its kind is paused",
        "as many of its kind run as may",
        "a row this program cannot read",
    },
    links = .{ "child of" },
};
const DEAD: u64 = 10;
const UNREADABLE: u64 = 15;

const board_state := fn(state: State, waits_for: model.Waits, hindrance: queues.Hindrance) -> u64 {
    return if state == .dead {
        DEAD
    } else if hindrance != .none {
        // In the order of `Hindrance` behind it.
        DEAD + u64.(meta.enum_value(hindrance))
    } else {
        u64.(meta.enum_value(waits_for))
    };
};

const KIND: live.Kind = .{
    name = "job kind",
    numbers = .{
        .{ name = "pending" },
        .{ name = "running" },
        .{ name = "changed" },
        .{ name = "undoing" },
        .{ name = "dead" },
        .{ name = "behind", unit = .nanoseconds },
        .{ name = "queued" },
        .{ name = "attempts" },
        .{ name = "retried" },
        .{ name = "lapsed" },
        .{ name = "done" },
        .{ name = "expired" },
        .{ name = "cancelled" },
        .{ name = "run again" },
    },
    states = .{ "open", "paused", "not of this program" },
};

const Shown := struct {
    id: s64;
    object: live.Object;
    /// Of the last error it showed.
    failure: u64 = 0;
    /// Of what is set in the object now, so that a refresh that finds the same sets nothing. 0 where nothing is.
    digest: u64 = 0;
};

const ShownKind := struct {
    name: String;
    object: live.Object;
};

/// The jobs that have not ended or are dead, as objects of `context.live`, for the process whose worker keeps it. What
/// runs in this process is there besides as `job attempt`, from its first moment to its last.
pub const Board := struct {
    memory: *mut arena.Arena;
    /// By id.
    jobs: Shown[];
    kinds: ShownKind[];
};

pub const Board.create := fn(memory: *mut arena.Arena) -> Board {
    return .{ memory, jobs = .create(memory), kinds = .create(memory) };
};

pub const Board.close := fn(board: *mut Board) {
    for shown in board.jobs.items {
        context.live.close(shown.object);
    }
    for shown in board.kinds.items {
        context.live.close(shown.object);
    }
    board.jobs.truncate(0);
    board.kinds.truncate(0);
};

/// What the board shows of a job: the columns of a row that it reads, and no other.
const BoardJob := struct {
    state: State;
    waits_for: model.Waits;
    kind: String;
    version_run: u32;
    run_at: time.Instant;
    attempts: u32;
    attempts_max: u32;
    claim: s64;
    parent: ?JobId;
    last_error: String;
};

const BoardRow := struct {
    id: s64;
    /// `.none` where this program cannot read the row, as after a newer one wrote it.
    job: ?BoardJob;
};

/// What runs, is undone, set aside or dead, and as many of those that wait as there is room for, by kind, version and
/// priority. Each state is read from the index up to the room left, so a million that wait cost no more than those shown.
const board_rows := fn(store: *Store, count_max: u32) -> Result(Slice(*mut BoardRow), error.Error) {
    let mut rows := list.DynamicArray(BoardRow).create(context.temporary);
    let order: State[5] = .{ .running, .undoing, .changed, .dead, .pending };
    for state in order {
        let room := u64.(count_max) - rows.items.count;
        // The columns shown are read alone, and the rows whole only where one of them cannot be read.
        if not board_state_read(store, *state, room, &mut rows)! {
            board_state_read_whole(store, *state, room, &mut rows)!;
        }
    }
    slice.sort_by(rows.items, fn(left, right) left.id < right.id);
    return .value(rows.items);
};

/// Whether the rows could be read, `false` where one of them holds what this program cannot read.
const board_state_read := fn(
    store: *Store,
    state: State,
    room: u64,
    rows: *mut list.DynamicArray(BoardRow),
) -> Result(b8, error.Error) {
    let read := switch store.all(
        context.temporary,
        sql"select id, state, waits_for, kind, version_run, run_at, attempts, attempts_max, claim, parent, last_error
            from workflow_jobs where state = {state} order by kind, version_run, priority, run_at limit {room}",
    ) {
        case .value(read): { read };
        case .error(.unreadable(_)): { return .value(false); };
        case .error(failure): { return .error(failure); };
    };
    for job in read {
        let held := BoardJob.{
            state = job.state,
            waits_for = job.waits_for,
            kind = job.kind,
            version_run = job.version_run,
            run_at = job.run_at,
            attempts = job.attempts,
            attempts_max = job.attempts_max,
            claim = job.claim,
            parent = job.parent,
            last_error = job.last_error,
        };
        _ = rows.push(.{ id = s64.(job.id), job = .some(held) })!;
    }
    return .value(true);
};

const board_state_read_whole := fn(
    store: *Store,
    state: State,
    room: u64,
    rows: *mut list.DynamicArray(BoardRow),
) -> Result(void, error.Error) {
    let sorted := orm.where(JobRow, .state, .equal, state).order_by(.kind).order_by(.version_run);
    let filter := sorted.order_by(.priority).order_by(.run_at).take(room);
    let read := store.workflow_jobs.select_readable(context.temporary, filter)!;
    for job in read.rows {
        let held := BoardJob.{
            state = job.state,
            waits_for = job.waits_for,
            kind = job.kind,
            version_run = job.version_run,
            run_at = job.run_at,
            attempts = job.attempts,
            attempts_max = job.attempts_max,
            claim = job.claim,
            parent = job.parent,
            last_error = job.last_error,
        };
        _ = rows.push(.{ id = s64.(job.id), job = .some(held) })!;
    }
    for refused in read.refused {
        if let .some(.{ value = .integer(id) }) := refused.key {
            _ = rows.push(.{ id, job = .none })!;
        }
    }
};

/// The numbers of the kinds count all jobs, those that are not shown too.
pub const Board.refresh := fn(board: *mut Board, store: *Store, count_max: u32) -> Result(void, error.Error) {
    board.kinds_refresh(store)!;
    let rows := board_rows(store, count_max)!;
    let gate := queues.Gate.read(store, context.temporary)!;
    let now := context.clock.now();
    // Both lists go up by id, so one walk over both finds what is new and what is gone.
    let before := context.temporary.copy(board.jobs.items)!;
    board.jobs.truncate(0);
    let mut old: u64 = 0;
    for row in rows {
        let id := row.id;
        while old < before.count and before[old].id < id limit none {
            context.live.close(before[old].object);
            old += 1;
        }
        let mut shown := if old < before.count and before[old].id == id {
            old += 1;
            before[old - 1]
        } else {
            let name := if let .some(job) := &row.job { model.plain(job.kind) } else { "job" };
            Shown.{ id, object = context.live.open(&JOB, f"{name} {id}") }
        };
        let job: ?*BoardJob = if let .some(held) := &row.job { .some(held) } else { .none };
        shown.failure = board.job_show(&mut shown, job, &gate, now);
        _ = board.jobs.push(shown)!;
    }
    for gone in before[old..] {
        context.live.close(gone.object);
    }
};

/// Gives which error it shows now. What is set in the object is set again only where it differs from the last time.
const Board.job_show := fn(
    board: *Board,
    shown: *mut Shown,
    job: ?*BoardJob,
    gate: *queues.Gate,
    now: time.Instant,
) -> u64 {
    let object := shown.object;
    let .some(row) := job else {
        context.live.state_set(object, UNREADABLE);
        shown.digest = 0;
        return shown.failure;
    };
    let is_due := row.state == .pending and row.run_at <= now;
    let hindrance := if is_due { gate.hindrance(row.kind, row.version_run) } else { .none };
    let state := board_state(row.state, row.waits_for, hindrance);
    let parent := if let .some(parent) := row.parent { board.object_of(s64.(parent)) } else { live.Object.{} };
    let run_at := convert.saturate(u64, row.run_at.since(time.EPOCH).or(.{}).nanoseconds());
    let mut hasher := hash.Hasher.create(0);
    hasher.write_word(u64.(row.attempts));
    hasher.write_word(u64.(row.attempts_max));
    hasher.write_word(run_at);
    hasher.write_word(convert.saturate(u64, row.claim));
    hasher.write_word(state);
    hasher.write_word(u64.(parent.index));
    hasher.write_word(u64.(parent.generation));
    let digest := math.max(hasher.finish(), 1);
    if digest != shown.digest {
        context.live.set(object, 0, row.attempts);
        context.live.capacity_set(object, 0, row.attempts_max);
        context.live.set(object, 1, run_at);
        context.live.set(object, 2, convert.saturate(u64, row.claim));
        context.live.state_set(object, state);
        if row.parent is .some(_) {
            context.live.link_set(object, 0, parent);
        }
        shown.digest = digest;
    }
    let failure := if row.last_error.count > 0 { hash.xxh3(row.last_error.bytes()) } else { 0 };
    if failure != shown.failure and failure != 0 {
        context.live.failed(object, model.plain(row.last_error));
    }
    return failure;
};

/// A parent is older than its child, so it is in the list by then.
const Board.object_of := fn(board: *Board, id: s64) -> live.Object {
    let mut low: u64 = 0;
    let mut high := board.jobs.items.count;
    while low < high limit iterations 64 {
        let middle := low + (high - low) / 2;
        if board.jobs.items[middle].id < id {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    let is_there := low < board.jobs.items.count and board.jobs.items[low].id == id;
    return if is_there { board.jobs.items[low].object } else { .{} };
};

const Board.kinds_refresh := fn(board: *mut Board, store: *Store) -> Result(void, error.Error) {
    let all := statistics_read(store, context.temporary)!;
    let is_all_paused := all |> iter.any(fn(statistics) statistics.kind.name == "" and statistics.kind.is_paused);
    for statistics in all {
        let kind := &statistics.kind;
        if kind.name == "" {
            continue;
        }
        let object := board.kind_object(kind.name)!;
        let numbers: u64[14] = .{
            statistics.pending,
            statistics.running,
            statistics.changed,
            statistics.undoing,
            statistics.dead,
            convert.saturate(u64, statistics.behind.nanoseconds()),
            convert.saturate(u64, kind.queued),
            convert.saturate(u64, kind.attempts),
            convert.saturate(u64, kind.retried),
            convert.saturate(u64, kind.lapsed),
            convert.saturate(u64, kind.done),
            convert.saturate(u64, kind.expired),
            convert.saturate(u64, kind.cancelled),
            convert.saturate(u64, kind.reopened),
        };
        for index in 0 .. numbers.count {
            context.live.set(object, index, numbers[index]);
        }
        let is_paused := kind.is_paused or is_all_paused;
        context.live.state_set(object, if not statistics.is_known { 2 } else if is_paused { 1 } else { 0 });
    }
};

const Board.kind_object := fn(board: *mut Board, name: String) -> Result(live.Object, error.Error) {
    for shown in board.kinds.items {
        if shown.name == name {
            return .value(shown.object);
        }
    }
    let object := context.live.open(&KIND, model.plain(name));
    _ = board.kinds.push(.{ name = arena.print(board.memory, name)!, object })!;
    return .value(object);
};

// Replaying.

pub const Replayed := struct {
    /// Steps where the code asked for what is recorded.
    matched: u64;
    recorded: u64;
    /// The first difference in words, `.none` where there is none. A run that has not ended has none where the code
    /// asks for a step after the last recorded one.
    difference: ?String;
    /// Whether a worker of this program would take the run and go on with it: its version is no lower than the one that
    /// had the run, and there is no difference, or the code states it by a higher version of a step.
    goes_on: b8;
};

pub const replay := fn(queue: *queues.Queue, memory: *mut arena.Arena, id: JobId) -> Result(Replayed, error.Error) {
    let job := model.job_get(&queue.store, memory, id)!;
    let .some(kind) := kinds.find(job.kind) else {
        return .error(error.create(.missing, f"no kind of this program is called `{job.kind}`"));
    };
    if not kind.is_workflow {
        return .error(error.create(.no_workflow, f"job {s64.(id)} is a plain job, which has no recorded steps"));
    }
    let argument := model.value_get(&queue.store, memory, id, .argument)!;
    let mut run := runs.Run.create(.{ queue, job, argument, memory, is_replay = true })!;
    let result := workers.called(kind, &mut run);
    let mut done: u64 = 0;
    for record in run.records {
        done += if record.state == .done { 1 } else { 0 };
    }
    let matched := math.min(run.position, done);
    let mut difference: ?String = switch run.attempt.halt {
        case .changed(difference), .replaced(difference): { .some(difference) };
        case .history_ended: {
            if job.state == .done {
                .some(arena.print(memory, f"the run was done after {done} steps, and the code asks for more")!)
            } else {
                .none
            }
        };
        // The run would end here, which it did before where the reason is the same.
        case .refused(reason): {
            let is_known := (job.state == .dead or job.state == .undoing) and job.last_error == text.truncate(
                reason,
                model.ERROR_BYTES_MAX,
            );
            if is_known { .none } else { .some(arena.print(memory, f"the code refuses: {reason}")!) }
        };
        case .failed(reason): { .some(arena.print(memory, f"the code cannot go on: {reason}")!) };
        case .none, .settled, .lease_lost, .cancelled: { ending_difference(&run, &job, &result, done)! };
    };
    let is_newer := job.version_run > kind.version;
    if is_newer and difference is .none {
        let versions := f"version {job.version_run}, and this program has version {kind.version}";
        difference = .some(arena.print(memory, f"no worker of this program takes it: it was at {versions}")!);
    }
    let goes_on := not is_newer and (difference is .none or run.attempt.halt is .replaced);
    return .value(.{ matched, recorded = done, difference, goes_on });
};

/// Of code that came to its end without a step that differs.
const ending_difference := fn(
    run: *runs.Run,
    job: *JobRow,
    result: *Result(Slice(*u8), error.Error),
    done: u64,
) -> Result(?String, error.Error) {
    let memory := run.attempt.memory;
    if run.position < run.records.count {
        let next := &run.records[run.position];
        let ends := f"the code ends after {run.position} steps, and step {run.position} is recorded as";
        return .value(.some(arena.print(memory, f"{ends} `{next.name}`, {next.sort}")!));
    }
    if job.state != .done {
        return .value(.none);
    }
    return .value(
        switch result {
            case .error(failure): { .some(
                arena.print(memory, f"the run was done, and the code fails: {failure.message}")!,
            ) };
            case .value(value): {
                let recorded := model.value_get(&run.attempt.queue.store, memory, job.id, .result)!;
                // Both are the canonical bytes of a value, and neither is shown, since it may hold a secret.
                if slice.equal(*value, recorded) { .none } else { .some("the results differ") }
            };
        },
    );
};
