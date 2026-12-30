//! Threads and what they share, R-235, R-250. Every start, join, sleep and wake crosses `context.threads`, R-224, and
//! in `test` and `fuzz` builds so does every lock and atomic, so a simulation chooses each interleaving from its seed.
//!
//! ```nya
//! let total := thread.Mutex.create(u64, 0)!;
//! defer total.destroy();
//! let worker := thread.start(.{ name = "sum", context = context.for_thread(.{}) }, fn[total]() {
//!     total.locked(fn(value) { *value += 1; });
//! })!;
//! worker.join();
//! ```
//!
//! `context.live` lists every thread, channel and semaphore, and every lock that has a name or that a thread ever
//! waited for. `Mutex.statistics` and `Mutex.waiters` say who holds a lock and who waits. Threads that wait for one
//! another through locks and joins are a deadlock: every one of them is printed with what it waits for and its stack,
//! and the program traps. Every other long wait but a join is logged, and so is that all threads that have not finished
//! wait without an end, which only something outside the program can then change.
scope thread;

const allocation := scope "std/allocation";
const arena := scope "std/arena";
const atomic := scope "std/atomic";
const build := scope "std/build";
const contexts := scope "std/context";
const convert := scope "std/convert";
const crash := scope "std/crash";
const error := scope "std/error";
const io := scope "std/io";
const linux := scope "std/os/linux/thread";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const profile := scope "std/profile";
const raw := scope "std/os/raw";
const time := scope "std/time";
const windows := scope "std/os/windows/thread";

/// How many threads a program can have at one time.
pub const THREADS_MAX: u64 = 16384;

/// How long a thread waits for a lock before it looks whether that is a deadlock, which costs more than most waits do.
const LOOK_AFTER_NANOSECONDS: u64 = 10000000;

/// How long a thread waits before the wait is logged. Each further line of one wait comes after twice as long.
pub const WAIT_REPORT_NANOSECONDS: u64 = 1000000000;

/// The longest chain of waits a deadlock check follows.
const CHAIN_MAX: u64 = 1024;

/// Pauses between two looks at a held spin lock double up to here, about a microsecond, and then the waiter yields.
const SPIN_PAUSES_MAX: u32 = 64;

/// Pauses between two looks at a held lock double up to here, a few microseconds in all, before the waiter sleeps.
const LOCK_SPIN_PAUSES_MAX: u32 = 128;

const CROSSES: b8 = switch build.mode {
    case .test, .fuzz: { true };
    case _: { false };
};

/// Tells the table that something is taken, where it wants to know.
const crossed := fn(kind: CrossingKind, address: u64) -> Decision {
    if CROSSES or context.threads.follows_locks {
        return context.threads.cross(.{ kind, address });
    }
    return .proceeds;
};

// The effect table.

/// What the system answers when it refuses a thread, its own number for the reason.
pub const Refused := union {
    refused: s32;
};

pub const CrossingKind := enum u8 {
    load;
    store;
    change;
    compare_exchange;
    compare_exchange_weak;
    fence;
    lock;
    /// Comes before something is taken that may not come: a lock without a wait for it, or a semaphore.
    attempt;
    /// Comes after a lock or a semaphore was taken, so that a recording knows in which order threads took it.
    locked;
    /// Comes after an attempt that took nothing.
    refused;
    unlock;
};

/// An operation on shared memory that is about to happen, where a schedule may run another thread first.
pub const Crossing := struct {
    kind: CrossingKind;
    /// 0 for a fence.
    address: u64 = 0;
    ordering: atomic.Ordering = .sequential;
    /// What stands at `address`, live, so a schedule reads it once it has chosen, and keeps what a write replaces.
    current: Slice(*u8) = .{};
    /// Where a load takes an older value from, when the schedule answers `.older`.
    older: Slice(*mut u8) = .{};
};

pub const Decision := enum u8 {
    proceeds;
    /// The load reads what the schedule wrote to `older`.
    older;
    /// The weak exchange fails, although the value is the expected one, or the attempt takes nothing.
    fails;
    /// The attempt succeeds, so it waits as long as that takes: a replay, whose recording has it taken.
    waits;
};

/// What `std/thread` and `std/atomic` ask of a system.
@synchronizes
pub const Table := struct {
    /// Runs `begun.run()` on a new thread. The handle goes to one `join` or one `detach`.
    start: fn(table: *mut Table, begun: *mut Start) -> Result(u64, Refused);
    join: fn(table: *mut Table, handle: u64) -> Result(void, Refused);
    detach: fn(table: *mut Table, handle: u64) -> Result(void, Refused);
    /// Sleeps while `word` holds `expected`; false only when `timeout_nanoseconds` ran out. It may return early.
    wait: fn(table: *mut Table, word: *atomic.Atomic(u32), expected: u32, timeout_nanoseconds: ?u64) -> b8;
    wake: fn(table: *mut Table, word: *atomic.Atomic(u32), count: u32);
    yield: fn(table: *mut Table);
    /// Called before each lock and atomic operation in `test` and `fuzz` builds only, but for `follows_locks`.
    cross: fn(table: *mut Table, crossing: Crossing) -> Decision;
    /// The index of the next thread that starts, from 1. `number_next` counts them.
    number: fn(table: *mut Table) -> u32;
    /// Whether `cross` is asked around each lock and semaphore that is taken, `lock`, `attempt`, `locked` and `refused`,
    /// in every build. A recording has to know which thread came first, and who got nothing.
    follows_locks: b8 = false;
    /// What `number_next` counts.
    started_count: atomic.Atomic(u32) = .{};
    /// The threads that run on this table. One that wraps another leaves it out and has those of the inner one.
    records: ?*mut Records = .none;
    /// The table this one wraps.
    inner: ?*mut Table = .none;
    /// What a table that stands in for the system's keeps, as a simulated one of `std/sim`.
    state: ?meta.Any = .none;
    /// Whether one thread runs at a time, chosen by a schedule. What waits where no crossing sees it, as the workers of
    /// a C library do, then waits for good. A table that wraps another is what that one is.
    is_simulated: b8 = false;
};

pub const number_next := fn(table: *mut Table) -> u32 {
    return table.started_count.add(1, .relaxed) + 1;
};

/// The table of the machine the program runs on, which a program starts with in `context.threads`.
pub const system := fn(records: *mut Records) -> Table {
    return switch build.target.os {
        case .linux, .android: {
            .{
                start = linux_start,
                join = linux_join,
                detach = linux_detach,
                wait = linux_wait,
                wake = linux_wake,
                yield = linux_yield,
                cross = system_cross,
                number = number_next,
                records = .some(records),
            }
        };
        case .windows: {
            .{
                start = windows_start,
                join = windows_join,
                detach = windows_detach,
                wait = windows_wait,
                wake = windows_wake,
                yield = windows_yield,
                cross = system_cross,
                number = number_next,
                records = .some(records),
            }
        };
        case .none, .web: { unimplemented("this target has no thread table") };
    };
};

@trace(false)
const system_cross := fn(_: *mut Table, _: Crossing) -> Decision {
    return .proceeds;
};

const linux_start := fn(_: *mut Table, begun: *mut Start) -> Result(u64, Refused) {
    return linux.start(begun)!;
};

const linux_join := fn(_: *mut Table, handle: u64) -> Result(void, Refused) {
    linux.join(handle)!;
};

const linux_detach := fn(_: *mut Table, handle: u64) -> Result(void, Refused) {
    linux.detach(handle)!;
};

const linux_wait := fn(_: *mut Table, word: *atomic.Atomic(u32), expected: u32, timeout_nanoseconds: ?u64) -> b8 {
    return linux.wait(word, expected, timeout_nanoseconds);
};

const linux_wake := fn(_: *mut Table, word: *atomic.Atomic(u32), count: u32) {
    linux.wake(word, count);
};

const linux_yield := fn(_: *mut Table) {
    linux.yield();
};

const windows_start := fn(_: *mut Table, begun: *mut Start) -> Result(u64, Refused) {
    return windows.start(begun)!;
};

const windows_join := fn(_: *mut Table, handle: u64) -> Result(void, Refused) {
    windows.join(handle)!;
};

const windows_detach := fn(_: *mut Table, handle: u64) -> Result(void, Refused) {
    windows.detach(handle)!;
};

const windows_wait := fn(_: *mut Table, word: *atomic.Atomic(u32), expected: u32, timeout_nanoseconds: ?u64) -> b8 {
    return windows.wait(word, expected, timeout_nanoseconds);
};

const windows_wake := fn(_: *mut Table, word: *atomic.Atomic(u32), count: u32) {
    windows.wake(word, count);
};

const windows_yield := fn(_: *mut Table) {
    windows.yield();
};

/// Lets another thread that is ready have the processor.
pub const yield := fn() {
    context.threads.yield();
};

/// The return addresses of the calling thread, innermost first, in every build, and how many there are.
pub const stack_read := fn(into: Slice(*mut u64)) -> u64 {
    return switch build.target.os {
        case .linux, .android: { linux.stack_read(into) };
        case .windows: { windows.stack_read(into) };
        case .none, .web: { 0 };
    };
};

/// The number the system and its tools know the calling thread by, which `context.thread.index` is not.
pub const system_id := fn() -> u64 {
    return switch build.target.os {
        case .linux, .android: { linux.id() };
        case .windows: { windows.id() };
        case .none, .web: { context.thread.index };
    };
};

/// `system_id`, without asking the system where the thread is known already.
pub const own_id := fn() -> u64 {
    if let .some(record) := own_record() {
        return record.system_id;
    }
    return system_id();
};

/// The `context.thread.index` of the running thread that the system knows by `id`, `.none` for one of C, whose index is
/// that of the main thread.
pub const index_of := fn(id: u64) -> ?u32 {
    let records := book();
    return records.guarded(
        fn[records, id]() -> ?u32 {
            let record := records.running(id)?;
            return if record.is_started or id == records.main_id { .some(record.index) } else { .none };
        },
    );
};

const now := fn() -> u64 {
    return looking(fn() convert.exact(u64, context.clock.elapsed().nanoseconds()));
};

// What is listed.

const THREAD_WAITS: u64 = 0;
const THREAD_WAITED: u64 = 1;
const THREAD_WAITING_SINCE: u64 = 2;
const THREAD_STACK: u64 = 3;
const THREAD_ABANDONED: u64 = 4;
const THREAD_SYSTEM_ID: u64 = 5;

/// After the waits of `Wait`, in their order.
const THREAD_FINISHED: u64 = 9;

const THREAD_WAITS_FOR: u64 = 0;

const THREAD: live.Kind = .{
    name = "thread",
    numbers = .{
        .{ name = "waits" },
        .{ name = "waited", unit = .nanoseconds },
        .{ name = "waiting since", unit = .nanoseconds },
        .{ name = "stack", unit = .bytes },
        .{ name = "abandoned" },
        // What debuggers, `/proc` and the stacks of a crash report know it by. 0 in a simulation, where it would differ
        // between two runs of one seed.
        .{ name = "system id", has_peak = false },
    },
    states = .{
        "running",
        "waiting for a lock",
        "joining",
        "waiting on a semaphore",
        "sending",
        "receiving",
        "sleeping",
        "waiting for a job",
        "waiting for its turn in a replay",
        "finished",
    },
    links = .{ "waits for" },
    sample = stack_sample,
    // `leaks_report` tells of the threads that are left.
    is_reported_apart = true,
};

/// A thread nobody gave a size runs on the system's own, which is not known here.
const stack_sample := fn(_: u64, readings: Slice(*mut live.Reading)) {
    readings[THREAD_STACK].is_known = readings[THREAD_STACK].value > 0;
};

const LOCK_WAITING: u64 = 0;
const LOCK_CONTENDED: u64 = 1;
const LOCK_WAITED: u64 = 2;
const LOCK_WAITED_LONGEST: u64 = 3;
const LOCK_HELD_LONGEST: u64 = 4;

const LOCK_HELD_BY: u64 = 0;

const LOCK: live.Kind = .{
    name = "lock",
    numbers = .{
        .{ name = "waiting" },
        .{ name = "contended" },
        .{ name = "waited", unit = .nanoseconds },
        .{ name = "waited longest", unit = .nanoseconds },
        .{ name = "held longest", unit = .nanoseconds, measured_only = true },
    },
    links = .{ "held by" },
};

const SEMAPHORE_COUNT: u64 = 0;
const SEMAPHORE_WAITING: u64 = 1;
const SEMAPHORE_WAITED: u64 = 2;

const SEMAPHORE: live.Kind = .{
    name = "semaphore",
    numbers = .{ .{ name = "count" }, .{ name = "waiting" }, .{ name = "waited", unit = .nanoseconds } },
};

const CHANNEL_QUEUED: u64 = 0;
const CHANNEL_SENT: u64 = 1;
const CHANNEL_RECEIVED: u64 = 2;
const CHANNEL_SENDERS_WAITING: u64 = 3;
const CHANNEL_RECEIVERS_WAITING: u64 = 4;
const CHANNEL_SEND_WAITED: u64 = 5;
const CHANNEL_RECEIVE_WAITED: u64 = 6;

const CHANNEL_CLOSED: u64 = 1;

const CHANNEL: live.Kind = .{
    name = "channel",
    numbers = .{
        .{ name = "queued" },
        .{ name = "sent" },
        .{ name = "received" },
        .{ name = "senders waiting" },
        .{ name = "receivers waiting" },
        .{ name = "send waited", unit = .nanoseconds },
        .{ name = "receive waited", unit = .nanoseconds },
    },
    states = .{ "open", "closed" },
};

// The threads themselves.

/// What a thread is blocked on.
pub const Wait := enum u32 {
    none = 0;
    lock = 1;
    join = 2;
    semaphore = 3;
    send = 4;
    receive = 5;
    sleep = 6;
    job = 7;
    /// In a replay, for what another thread did first in the recording.
    turn = 8;
};

/// One wait of a thread.
const Pause := struct {
    wait: Wait = .none;
    target: live.Listed = .{};
    site: meta.Location = error.NOWHERE;
    since: u64 = 0;
    /// Whether it goes on until another thread ends it.
    is_endless: b8 = false;
};

/// What is known of one thread. It alone writes it, but for what `Records.lock` guards. Another thread reads the rest
/// while that lock is held and `waiting_lock` or `waiting_thread` names something, since both stand still then.
@synchronizes
pub const Record := struct {
    index: u32 = 0;
    name: allocation.Name = .{};
    system_id: u64 = 0;
    listed: live.Listed = .{};
    pause: Pause = .{};
    /// Where it waits, taken once a wait is long.
    stack: error.Stack = .{};
    /// The parts of `pause` that others read at any time.
    waiting: atomic.Atomic(u32) = .{};
    waiting_since: atomic.Atomic(u64) = .{};
    is_endless: atomic.Atomic(b8) = .{};
    /// The body of a started thread has returned, so it wakes nobody any more. Its record stands until the join. Also set
    /// for a thread of C that has ended, just before its record is taken back.
    is_finished: atomic.Atomic(b8) = .{};
    waits_count: atomic.Atomic(u64) = .{};
    /// Set while a line about a wait is written, since the logger may wait for a lock of its own.
    is_reporting: b8 = false;
    /// Its last records, which stand in its own context, so only while the thread has not ended.
    log: ?*log.Thread = .none;

    // What `Records.lock` guards.
    place: u32 = 0;
    free_next: u32 = 0;
    is_used: b8 = false;
    /// By `start`. Any other is the main thread or one that C started.
    is_started: b8 = false;
    /// What a deadlock check follows from this thread to the next. It stands only while the thread is inside the wait,
    /// so the lock it points at is not destroyed and the thread not joined.
    waiting_lock: ?*Lock = .none;
    waiting_thread: ?*Record = .none;
    /// The thread is part of a deadlock that is being printed, so nothing of it may change any more.
    is_in_circle: b8 = false;
};

pub const Record.wait := fn(record: *Record) -> Wait {
    return Wait.from_value(record.waiting.load(.relaxed)).or(.none);
};

/// What the thread waits for in words. Only the thread itself may ask, or one that knows it stands still.
pub const Record.waits_text := fn(record: *Record, memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    let made := &record.pause;
    if made.wait == .none {
        return "runs";
    }
    if made.wait == .sleep {
        return "sleeps";
    }
    if made.wait == .turn {
        return "waits for its turn in a replay";
    }
    let place := f"waits at {made.site.file}:{made.site.line}:{made.site.column}";
    let mut target := "";
    if let .some(found) := made.target.read() {
        let site := found.site;
        target = f"{found.kind.name} {found.name()} made at {site.file}:{site.line}:{site.column}";
    }
    let words := switch made.wait {
        case .none, .sleep, .turn: { "" };
        case .lock: { if let .some(lock) := record.waiting_lock { lock.words() } else { f"for {target}" } };
        case .join: { f"for the end of {target}" };
        case .semaphore: { f"on {target}" };
        case .send: { f"to send, the queue full, on {target}" };
        case .receive: { f"to receive, the queue empty, on {target}" };
        // One that has not begun is on no thread yet.
        case .job: { if target.count == 0 { "for a job" } else { f"for a job on {target}" } };
    };
    return arena.print(memory, f"{place} {words}");
};

/// Which lock, who holds it and where that thread took it, for a thread that waits for it.
const Lock.words := fn(lock: *Lock) -> String {
    // Both in one look, so the place is where this holder took it.
    let (held_by, taken) := lock.guarded(
        fn[lock]() -> (?Holding, meta.Location) { return (lock.holder_read(), lock.held_site); },
    );
    let .some(holder) := held_by else {
        return f"for lock {lock.label()}";
    };
    let place := if live.IS_MEASURING { f", taken at {taken.file}:{taken.line}:{taken.column}" } else { "" };
    return f"for lock {lock.label()}, held by thread {holder.name.view()}{place}";
};

/// The records of all threads. They stand in memory that lives as long as the table, so whoever follows one thread to
/// another reads a record and never what took its place.
@synchronizes
pub const Records := struct {
    /// Taken to give out or take back a record, and to change or follow who waits for whom.
    lock: SpinLock = .{};
    slots: Slice(*mut Record);
    /// One more than the place of the last record given back, 0 for none.
    free_first: u32 = 0;
    used_count: u32 = 0;
    /// The system's id of the thread that made this.
    main_id: u64;
    /// A simulated schedule sees by itself that nobody is left to run, so no wait has to wake up to look.
    is_simulated: b8 = false;
    /// The system's slot in which each thread keeps one more than the place of its record, whatever context it runs with.
    /// `.none` where the records are searched for the id instead, as in a simulation.
    slot: ?u32 = .none;
};

/// Called on the thread that is the main one of the table.
pub const Records.create := fn(memory: *mut arena.Arena, count: u64) -> Result(Records, arena.OutOfMemory) {
    return .{ slots = memory.push_uninitialized(Record, count)!, main_id = system_id() };
};

/// Lets each thread find its record without a search, for the records that last as long as the program.
pub const Records.slot_open := fn(records: *mut Records) {
    records.slot = switch build.target.os {
        case .linux, .android: { linux.slot_create() };
        case .windows: { windows.slot_create() };
        case .none, .web: { .none };
    };
};

/// Keeps `record` as that of the calling thread, `.none` once it has none any more: in the slot, or without one in the
/// context. False where the system could not, so that the thread searches for it each time.
const Records.own_set := fn(records: *Records, record: ?*mut Record) -> b8 {
    let .some(slot) := records.slot else {
        context.thread.record = record;
        return true;
    };
    let value := if let .some(own) := record { u64.(own.place) + 1 } else { 0 };
    return switch build.target.os {
        case .linux, .android: { linux.slot_set(slot, value) };
        case .windows: { windows.slot_set(slot, value) };
        case .none, .web: { false };
    };
};

/// What `own_set` kept.
const Records.own_read := fn(records: *Records) -> ?*mut Record {
    let slot := records.slot?;
    let value := switch build.target.os {
        case .linux, .android: { linux.slot_read(slot) };
        case .windows: { windows.slot_read(slot) };
        case .none, .web: { 0 };
    };
    return if value > 0 { .some(&mut records.slots[value - 1]) } else { .none };
};

/// Runs `body` with the records to itself. It must not wait, and as a look at the program it gives nobody a turn.
const Records.guarded := fn(records: *mut Records, $body: fn() -> $R) -> R {
    return looking(
        fn[records]() {
            records.lock.acquire();
            defer records.lock.release();
            return body();
        },
    );
};

const Records.take := fn(records: *mut Records, made: Record) -> ?*mut Record {
    return records.guarded(
        fn[records, made]() -> ?*mut Record {
            let mut place := records.used_count;
            if records.free_first != 0 {
                place = records.free_first - 1;
                records.free_first = records.slots[place].free_next;
            } else if records.used_count < records.slots.count {
                records.used_count += 1;
            } else {
                return .none;
            }
            let record := &mut records.slots[place];
            *record = made;
            record.place = place;
            record.is_used = true;
            return .some(record);
        },
    );
};

/// Takes a record back once its thread has ended or will never run again.
pub const Records.release := fn(records: *mut Records, record: *mut Record) {
    record.listed.close();
    records.guarded(
        fn[records, record]() {
            assert record.is_used;
            record.is_used = false;
            record.waiting_lock = .none;
            record.waiting_thread = .none;
            record.free_next = records.free_first;
            records.free_first = record.place + 1;
        },
    );
};

/// The record of the calling thread where `own_record` has none: that of the main thread at first, that of a thread
/// of C, or without a slot that of a thread whose callback of C runs with another context, R-315. A thread has one
/// record, whatever contexts run on it, or the search for a deadlock would follow a wait of one record and a lock of
/// the other.
const Records.of_caller := fn(records: *mut Records) -> *mut Record {
    let id := system_id();
    let known := records.guarded(fn[records, id]() records.running(id));
    if let .some(record) := known {
        if not record.is_started {
            // It may be that of an ended thread of C which had the same id, and whose context is gone.
            record.log = .some(&context.log);
        }
        // One that could not be kept is found again each time, perhaps in the middle of a wait. Any other is new to the
        // thread, and whoever had it before may have been stopped in a wait.
        if records.own_set(.some(record)) and not record.is_started {
            records.resumed(record);
        }
        return record;
    }

    records.sweep();
    let name := if id == records.main_id { context.thread.name } else { "foreign" };
    let taken := records.take(.{ index = context.thread.index, name = allocation.Name.of(name), system_id = id });
    let .some(record) := taken else {
        meta.trap(.out_of_memory, f"the program has more than {records.slots.count} threads");
    };
    // Set first, since listing it may take a lock, which asks for the record again.
    _ = records.own_set(.some(record));
    record.log = .some(&context.log);
    record.listed = live.Listed.open(&THREAD, name);
    record.system_id_list();
    return record;
};

/// The record of the running thread that the system knows by `id`, to be asked inside `guarded`. The system gives the id
/// of an ended thread to another one, and nothing tells when a thread of C ends, so one that was started goes first.
///
/// It takes no lock and no memory itself, and has to stay so: a crash report alone asks it outside `guarded`, from a
/// signal handler, as a thread that stands still may have the lock.
pub const Records.running := fn(records: *mut Records, id: u64) -> ?*mut Record {
    let mut foreign: ?*mut Record = .none;
    for record in records.slots[..records.used_count] {
        if not record.is_used or record.system_id != id or record.is_finished.load(.relaxed) {
            continue;
        }
        if record.is_started {
            return .some(record);
        }
        foreign = .some(record);
    }
    return foreign;
};

/// Clears what a wait left in a record that was found again: a test may have caught a trap in the middle of one, or
/// another thread of C, killed in one, had the id of this one.
const Records.resumed := fn(records: *mut Records, record: *mut Record) {
    records.guarded(
        fn[record]() {
            record.is_reporting = false;
            record.is_in_circle = false;
            record.waiting_lock = .none;
            record.waiting_thread = .none;
        },
    );
    record.show(.{});
};

const Record.system_id_list := fn(record: *Record) {
    if not book().is_simulated {
        record.listed.set(THREAD_SYSTEM_ID, record.system_id);
    }
};

/// Takes back the records of the threads of C that have ended, since nothing tells when they do. One pass over the
/// records, the question to the system outside `Records.lock`, which every other thread takes to find its record.
const Records.sweep := fn(records: *mut Records) {
    let mut place: u32 = 0;
    while let .some(candidate) := records.guarded(fn[records, place]() records.foreign_find(place)) limit none {
        place = candidate.place + 1;
        if system_has(candidate.system_id) {
            continue;
        }
        let ended := records.guarded(fn[records, candidate]() records.foreign_end(candidate));
        if let .some(record) := ended {
            records.release(record);
        }
    }
};

/// A record of a thread of C that has not been asked about since `place`, and the id it had.
const ForeignCandidate := struct {
    place: u32;
    system_id: u64;
};

/// The first record from `place` on that may be that of a thread of C which has ended, to be asked inside `guarded`.
const Records.foreign_find := fn(records: *Records, place: u32) -> ?ForeignCandidate {
    for index in place .. records.used_count {
        let record := &records.slots[index];
        if records.is_foreign_unfinished(record) {
            return .some(.{ place = index, system_id = record.system_id });
        }
    }
    return .none;
};

/// Marks the record of a thread of C as finished, so that no other thread finds it too, one that got its id included.
/// `.none` where the record is another thread's by now, or already marked. To be asked inside `guarded`.
const Records.foreign_end := fn(records: *mut Records, candidate: ForeignCandidate) -> ?*mut Record {
    let record := &mut records.slots[candidate.place];
    if not records.is_foreign_unfinished(record) or record.system_id != candidate.system_id {
        return .none;
    }
    record.is_finished.store(true, .relaxed);
    return .some(record);
};

/// Whether the record is that of a thread of C which no `sweep` has found ended yet.
const Records.is_foreign_unfinished := fn(records: *Records, record: *Record) -> b8 {
    let is_foreign := record.is_used and not record.is_started and record.system_id != records.main_id;
    return is_foreign and not record.is_finished.load(.relaxed);
};

/// Whether a thread of this program with that id of the system still runs.
pub const system_has := fn(id: u64) -> b8 {
    return switch build.target.os {
        case .linux, .android: { linux.is_running(id) };
        case .windows: { windows.is_running(id) };
        case .none, .web: { true };
    };
};

/// How many waits there were so far when every thread is in one that only another thread ends, otherwise `.none`. The
/// same number twice means that nothing happened in between. A thread that has finished wakes nobody, joined or not.
const Records.standstill := fn(records: *mut Records) -> ?u64 {
    // Threads of C that ended are taken back first, outside the lock, so that the pass below asks the system nothing.
    records.sweep();
    return records.guarded(
        fn[records]() -> ?u64 {
            let mut count: u64 = 0;
            for record in records.slots[..records.used_count] {
                if not record.is_used {
                    continue;
                }
                let is_waiting := record.is_endless.load(.relaxed);
                if not is_waiting and not record.is_finished.load(.acquire) {
                    return .none;
                }
                count += record.waits_count.load(.relaxed);
            }
            return .some(count);
        },
    );
};

/// The records of the table in use.
const book := fn() -> *mut Records {
    let .some(records) := records_find() else {
        meta.trap(.assert, "a table of threads has neither records nor an inner table");
    };
    return records;
};

/// The records of the table in use, for the report of a trap too, which reads them without their lock, since a stopped
/// thread may hold it, and must not trap again.
pub const records_find := fn() -> ?*mut Records {
    let mut table := context.threads;
    loop limit none {
        if let .some(records) := table.records {
            return .some(records);
        }
        table = table.inner?;
    }
};

/// The calling thread, in `context.thread`.
#context.Field.{ name = "thread" }
pub const Current := struct {
    /// In the order the threads were started, the main thread 0.
    index: u32 = 0;
    name: String = "main";
    /// Set in what `for_thread` makes without an arena, until the thread's start gives it one.
    needs_allocator: b8 = false;
    /// Set only where the records have no slot, as in a simulation, and `.none` until the thread first needs it.
    /// Whoever puts another table's threads under the calling one sets it to `.none` for as long, as `std/sim` does.
    record: ?*Record = .none;
    /// What it does now only watches the program, which `looking` sets.
    is_looking: b8 = false;
};

/// Runs `body`, which looks at the program and is no part of it: a log line, a span, a statistic. A simulation gives no
/// other thread a turn meanwhile, lets no time pass, draws nothing and fails nothing, and a recording keeps none of its
/// calls, so a run is the same whether or not somebody looks. A lock taken in it is given back in it, and it waits for
/// no other thread, which would never get its turn.
pub const looking := fn($body: fn() -> $R) -> R {
    with context.thread.is_looking = true {
        return body();
    }
};

const current := fn() -> *Record {
    if let .some(record) := own_record() {
        return record;
    }
    return book().of_caller();
};

/// The record of the calling thread, `.none` while none is known. Where the records have a slot, it alone is
/// believed: a callback of C runs with the context it was given, R-227, which another thread may have used before it,
/// one that has ended and whose id this one has got included.
const own_record := fn() -> ?*mut Record {
    if let .some(records) := records_find() and records.slot is .some(_) {
        return records.own_read();
    }
    return context.thread.record;
};

/// Gives the calling thread its record now and not at its first wait, so that `own_id` never has to ask the system.
pub const record_ready := fn() {
    _ = current();
};

/// Shows what the calling thread waits for, or with the default that it runs.
const Record.show := fn(record: *Record, new: Pause) {
    record.pause = new;
    record.waiting_since.store(new.since, .relaxed);
    record.waiting.store(meta.enum_value(new.wait), .relaxed);
    record.is_endless.store(new.is_endless, .relaxed);
    record.listed.set(THREAD_WAITING_SINCE, new.since);
    record.listed.state_set(meta.enum_value(new.wait));
    record.listed.link_set(THREAD_WAITS_FOR, &new.target);
};

/// Marks the calling thread as waiting until `wait_end`, which takes what this returns.
const Record.wait_begin := fn(
    record: *Record,
    wait: Wait,
    target: live.Listed,
    site: meta.Location,
    is_endless: b8 = true,
) -> u64 {
    let since := now();
    record.waits_count.add(1, .relaxed);
    record.show(.{ wait, target, site, since, is_endless });
    return since;
};

/// How long the wait took.
const Record.wait_end := fn(record: *Record, since: u64) -> u64 {
    let waited := math.subtract_saturate(now(), since);
    record.show(.{});
    record.listed.add(THREAD_WAITS);
    record.listed.add(THREAD_WAITED, waited);
    return waited;
};

/// Logs a wait that is taking long. Waiting for something to do is what a worker is for, so that alone is no warning.
/// Says whether it took back what `publish` had put down.
const Record.wait_report := fn(record: *Record, waited: u64, is_standstill: b8 = false) -> b8 {
    if record.is_reporting {
        return false;
    }
    let mut stack: error.Stack = .{};
    stack.count = stack_read(stack.frames[..]);
    let waits := record.waits_text(context.temporary).or("");
    // The logger may wait for a lock of its own, which writes over what this wait has put down.
    let put_down := record.pause;
    if not record.withdraw() {
        return false;
    }
    record.is_reporting = true;
    let fields := .{
        thread = record.name.view(),
        system_id = record.system_id,
        waits,
        waited = time.nanoseconds(convert.saturate(s64, waited)),
        stack,
    };
    if is_standstill {
        log.warn(
            "every thread waits or has finished, and only something outside the program can end that",
            fields,
            put_down.site,
        );
    } else if put_down.wait == .lock or put_down.wait == .send {
        log.warn("a thread waits long", fields, put_down.site);
    } else {
        log.debug("a thread waits long", fields, put_down.site);
    }
    record.is_reporting = false;
    record.show(put_down);
    return true;
};

/// Shows the calling thread as asleep while `body` runs, which `std/clock` puts around a sleep.
pub const sleeping := fn($body: fn()) {
    let record := current();
    let since := record.wait_begin(.sleep, .{}, error.NOWHERE, false);
    @trace("thread.sleep") {
        body();
    }
    record.wait_end(since);
};

/// Shows the calling thread as waiting for `target` of `context.live` while `body` runs, which `std/job` puts around a
/// wait for a job and an idle worker's for the next. Only another thread ends either, so both count for a standstill: a
/// program whose threads all wait, idle workers among them, goes on only if something outside it does.
pub const waiting_for := fn(target: live.Object, $body: fn(), site: meta.Location = meta.caller()) {
    let record := current();
    let since := record.wait_begin(.job, .{ registry = .some(context.live), object = target }, site);
    body();
    record.wait_end(since);
};

/// How the calling thread stands in `context.live`, `.{}` where it is listed in another registry.
pub const object := fn() -> live.Object {
    let listed := &current().listed;
    let is_here := if let .some(registry) := listed.registry { meta.same(registry, context.live) } else { false };
    return if is_here { listed.object } else { .{} };
};

pub const StartOptions := struct {
    /// What debuggers, reports and `context.live` call the thread. Linux shows its first 15 bytes.
    name: String;
    /// Made by `context.for_thread`. The thread allocates in an arena of its own unless that was given one.
    context: contexts.Context;
    /// 0 takes what the frame sizes of its calls need, R-316, or the system's own size where they have no bound.
    stack_bytes: u64 = 0;
};

/// The bits of `Start.ending`.
const FINISHED: u32 = 1;
const ABANDONED: u32 = 2;

/// All a started thread is given. It lives in the arena of the thread that started it, `context.allocator`, so it is
/// there until that arena is reset, which must not happen before the join.
@synchronizes
pub const Start := struct {
    index: u32;
    name: String;
    /// Given back at the join, or at the end of an abandoned thread.
    record: *mut Record;
    context: contexts.Context;
    /// What `context.temporary` is on the thread, `.none` where `is_carrier`.
    temporary: ?*mut arena.Arena = .none;
    /// What `context.allocator` is on the thread, handed to whoever joins it, `.none` where the caller named an arena.
    allocator: ?*mut arena.Child = .none;
    body: fn();
    stack_bytes: u64;
    /// Its `body` runs another `Start`, which does all the rest: a simulated thread is a real one that waits its turn.
    is_carrier: b8 = false;
    /// Whichever of the two bits comes second gives the record back.
    ending: atomic.Atomic(u32) = .{};
    /// Set by the one `join` or `abandon` it gets.
    is_claimed: atomic.Atomic(b8) = .{};
    handle: u64 = 0;
};

/// What runs on the new thread, called by `Table.start` once `context` stands.
pub const Start.run := fn(begun: *mut Start) {
    if begun.is_carrier {
        begun.body();
        return;
    }
    let record := begun.record;
    let records := book();
    // Guarded, since another thread that has no record yet searches for its own id.
    records.guarded(fn[record]() { record.system_id = system_id(); });
    _ = records.own_set(.some(record));
    record.system_id_list();
    record.log = .some(&context.log);
    begun.body();
    profile.thread_end();
    // As a look, so that a simulated run cannot stop the thread with an arena half destroyed.
    looking(
        fn[begun]() {
            arena.scratch_release();
            if let .some(temporary) := begun.temporary {
                temporary.destroy();
            }
            begun.temporary = .none;
        },
    );
    record.log = .none;
    record.listed.state_set(THREAD_FINISHED);
    // What still runs on this thread as it ends must not find a record that is another thread's by then.
    _ = records.own_set(.none);
    record.is_finished.store(true, .release);
    begun.leave(FINISHED);
};

/// A thread that was started, to be joined once by whoever holds it.
@synchronizes
pub const Thread := struct {
    begun: *mut Start;
};

/// Starts a thread that runs `body`, whose captures are copied and must be `Sendable`, R-250. A thread neither joined
/// nor abandoned is a leak, reported at shutdown. What it allocated belongs to the `context.allocator` of the thread
/// that joins it, R-200, and one that is abandoned keeps it until the process ends.
pub const start := fn(
    options: StartOptions,
    body: fn(),
    site: meta.Location = meta.caller(),
) -> Result(Thread, error.Error) {
    let kept := meta.clone_deep(&body, context.allocator)!;
    return started(options, kept, site)!;
};

const started := fn(options: StartOptions, body: fn(), site: meta.Location) -> Result(Thread, error.Error) {
    let memory := context.allocator;
    let records := book();
    let index := context.threads.number();
    let begun := memory.push_uninitialized(Start, 1)!.start;
    let temporary := memory.push_uninitialized(arena.Arena, 1)!.start;
    let name := options.name.copy(memory)!;
    *temporary = arena.Arena.create(contexts.TEMPORARY)!;
    defer(.error) temporary.destroy();
    let mut allocator: ?*mut arena.Child = .none;
    let mut allocator_arena: ?*mut arena.Arena = .none;
    if options.context.thread.needs_allocator {
        let child := memory.child(site)!;
        allocator = .some(child);
        allocator_arena = .some(&mut child.memory);
    }
    defer(.error) {
        if let .some(child) := allocator {
            child.destroy();
        }
    }
    let taken := records.take(.{ index, name = allocation.Name.of(name), is_started = true });
    let .some(record) := taken else {
        log.error("a thread is one too many", .{ thread = name, threads_max = records.slots.count }, site);
        return .error(error.create(.thread_refused, f"there is no room for thread {name}"));
    };
    *begun = .{
        index,
        name,
        record,
        context = options.context,
        temporary = .some(temporary),
        allocator,
        body,
        stack_bytes = options.stack_bytes,
    };
    begun.context.begin(allocator_arena, temporary, index, name);
    record.listed = live.Listed.open(&THREAD, name, site);
    record.listed.set(THREAD_STACK, options.stack_bytes);

    switch context.threads.start(begun) {
        case .value(handle): { begun.handle = handle; };
        case .error(.refused(code)): {
            records.release(record);
            log.error("the system refused to start a thread", .{ thread = name, code }, site);
            return .error(error.create(.thread_refused, f"the system refused to start thread {name}, code {code}"));
        };
    }
    log.debug("thread started", .{ thread = name, index }, site);
    return Thread.{ begun };
};

/// A second `join` or `abandon` would reach a thread that the system has given the same handle since.
const Thread.claim := fn(thread: Thread) {
    let is_second := thread.begun.is_claimed.exchange(true, .acquire_release);
    meta.check(not is_second, .memory, "a thread was joined or abandoned before");
};

/// Waits until the thread has ended. What it allocated then belongs to the caller's `context.allocator`.
#resource.Release
pub const Thread.join := fn(thread: Thread, site: meta.Location = meta.caller()) {
    thread.claim();
    let begun := thread.begun;
    let record := current();
    let target := begun.record;
    if meta.same(record, target) {
        meta.trap(.assert, "a thread joins itself, which never ends");
    }
    let since := record.wait_begin(.join, target.listed, site);
    if not thread.is_finished() {
        record.publish(.none, .some(target));
    }
    @trace("thread.join") {
        if let .error(.refused(code)) := context.threads.join(begun.handle) {
            _ = record.withdraw();
            meta.trap(.memory, f"the system refused to join thread {begun.name}, code {code}");
        }
    }
    // As a look, so that a simulated run cannot stop this thread while nobody holds what the ended one leaves.
    looking(
        fn[record, target, begun, site]() {
            _ = record.withdraw();
            book().release(target);
            if let .some(child) := begun.allocator {
                context.allocator.adopt(child, site);
            }
        },
    );
    let waited := record.wait_end(since);
    log.debug("thread joined", .{ thread = begun.name, index = begun.index, waited });
};

/// Lets the thread run on without anyone to join it, as one stuck in a call that never returns. It stays listed until
/// it ends, and all it was given must stay alive as long. Its arena stays listed until the process ends, and is no
/// leak.
#resource.Release
pub const Thread.abandon := fn(thread: Thread) {
    thread.claim();
    let begun := thread.begun;
    if let .error(.refused(code)) := context.threads.detach(begun.handle) {
        meta.trap(.memory, f"the system refused to abandon thread {begun.name}, code {code}");
    }
    // A look, as at the join.
    looking(
        fn[begun]() {
            if let .some(child) := begun.allocator {
                child.memory.leave_open();
            }
            // Until the bit of `leave` stands the record is not given back.
            begun.record.listed.set(THREAD_ABANDONED, 1);
            begun.leave(ABANDONED);
        },
    );
    log.warn("thread abandoned", .{ thread = begun.name, index = begun.index });
};

/// Says that the thread has ended or was abandoned, and gives its record back once both are so. As a look, so that a
/// simulated run stops no thread between the two.
const Start.leave := fn(begun: *mut Start, bit: u32) {
    looking(
        fn[begun, bit]() {
            let record := begun.record;
            if (begun.ending.or(bit, .acquire_release) | bit) == (FINISHED | ABANDONED) {
                book().release(record);
            }
        },
    );
};

pub const Thread.is_finished := fn(thread: Thread) -> b8 {
    return (thread.begun.ending.load(.acquire) & FINISHED) != 0;
};

pub const Thread.name := fn(thread: Thread) -> String {
    return thread.begun.name;
};

pub const Thread.index := fn(thread: Thread) -> u32 {
    return thread.begun.index;
};

/// What the thread is blocked on now, `.none` once it was joined or abandoned.
pub const Thread.wait := fn(thread: Thread) -> Wait {
    return if thread.begun.is_claimed.load(.acquire) { .none } else { thread.begun.record.wait() };
};

/// Traps on every thread but the main one, for what the system lets only that one do. `what` names it.
pub const main_only := fn(what: String) {
    // A thread of C has the index 0 too.
    let record := current();
    if record.index != 0 or record.system_id != book().main_id {
        meta.trap(.assert, f"{what} is the main thread's, and this is thread {record.name.view()}");
    }
};

/// Prints `leak: thread <name> not joined` for each thread nobody joined or abandoned, R-206, and where it was started.
/// `std/start` calls it as the program ends.
pub const leaks_report := fn() {
    for resource in context.live.walk(.{ kind = .some(THREAD.name) }) {
        let is_abandoned := resource.readings[THREAD_ABANDONED].value != 0;
        if is_abandoned or resource.object == current().listed.object {
            continue;
        }
        io.eprintln(f"leak: thread {resource.name()} not joined");
        io.eprintln(f"    {resource.site.file}:{resource.site.line}:{resource.site.column} started here");
    }
};

// Groups.

const Worker := struct {
    thread: Thread;
    /// The arena its options named, `.none` for one of its own. What its context says changes as it runs.
    named: ?*mut arena.Arena;
    next: ?*mut Worker;
    /// The one spawned before it among those that named an arena, so a check walks no other.
    named_next: ?*mut Worker;
};

/// How many `Worker`s a group takes from its arena at once.
const WORKERS_PER_SLAB: u64 = 16;

/// The threads of one `group` block.
pub const Group := struct {
    /// The last one spawned.
    last: ?*mut Worker = .none;
    /// The last one spawned that named an arena.
    last_named: ?*mut Worker = .none;
    /// What is taken from the arena for workers, `slab_used` of it handed out.
    slab: Slice(*mut Worker) = .{};
    slab_used: u64 = 0;
};

/// Runs `body`, which spawns workers, and joins them all before it returns, also when `body` fails. What the workers
/// allocated then belongs to the caller's `context.allocator`, R-235. A body that may fail while workers wait on a
/// channel closes it in a `defer(.error)`, or they wait for good.
pub const group := fn($body: fn(workers: *mut Group) -> Result(void, error.Error)) -> Result(void, error.Error) {
    let mut workers: Group = .{};
    let result := body(&mut workers);
    @trace("thread.group.join") {
        while let .some(worker) := workers.last limit none {
            worker.thread.join();
            workers.last = worker.next;
        }
    }
    return result;
};

/// Starts a worker. `body` may write through what it captures by pointer, since the block outlives it; that no two
/// workers write the same place is what the race detector of R-297 checks. Traps with kind `assert` for a context that
/// names the arena of another worker or of the caller, since they all run at once.
pub const Group.spawn := fn(
    workers: *mut Group,
    options: StartOptions,
    body: fn(),
    site: meta.Location = meta.caller(),
) -> Result(void, error.Error) {
    let memory := context.allocator;
    let named: ?*mut arena.Arena = if options.context.thread.needs_allocator {
        .none
    } else {
        .some(options.context.allocator)
    };
    if let .some(shared) := named {
        workers.allocator_check(shared);
    }
    let worker := workers.worker_take(memory)!;
    worker.thread = started(options, body, site)!;
    worker.named = named;
    worker.next = workers.last;
    workers.last = .some(worker);
    if named is .some(_) {
        worker.named_next = workers.last_named;
        workers.last_named = .some(worker);
    }
};

/// The next free `Worker` of the group's slab, which a new push of a few of them follows once it is used up.
const Group.worker_take := fn(workers: *mut Group, memory: *mut arena.Arena) -> Result(*mut Worker, arena.OutOfMemory) {
    if workers.slab_used == workers.slab.count {
        workers.slab = memory.push_uninitialized(Worker, WORKERS_PER_SLAB)!;
        workers.slab_used = 0;
    }
    let worker := &mut workers.slab[workers.slab_used];
    workers.slab_used += 1;
    worker.named_next = .none;
    return worker;
};

const Group.allocator_check := fn(workers: *Group, named: *arena.Arena) {
    let mut is_shared := meta.same(named, context.allocator);
    let mut next := workers.last_named;
    while let .some(worker) := next limit none {
        if let .some(other) := worker.named {
            is_shared = is_shared or meta.same(named, other);
        }
        next = worker.named_next;
    }
    if is_shared {
        meta.trap(.assert, "two threads of a group name one arena, which takes pushes from one thread alone");
    }
};

// Locks.

const FREE: u32 = 0;
const HELD: u32 = 1;
/// Held, and a thread may be asleep on it.
const HELD_WAITED: u32 = 2;
const DESTROYED: u32 = 3;

/// A thread in the queue of a lock, in that thread's own frame.
const Waiting := struct {
    record: *Record;
    site: meta.Location;
    since: u64;
    next: ?*mut Waiting = .none;
};

/// Exclusion alone, which `Mutex` puts around a value. An uncontended pass is one exchange each way.
@synchronizes
pub const Lock := struct {
    word: atomic.Atomic(u32) = .{};
    /// Set only while the lock is held, so its record is that of a thread which still runs.
    holder: atomic.Atomic(?*Record) = .{};
    name: allocation.Name = .{};
    created: meta.Location = meta.zero(meta.Location);
    /// Guards the queue, the listing and the place of the holder.
    guard: SpinLock = .{};
    queue: ?*mut Waiting = .none;
    /// Stands once `is_listed` is 1.
    listing: live.Listed = .{};
    is_listed: atomic.Atomic(u32) = .{};
    held_site: meta.Location = meta.zero(meta.Location);
    held_since: u64 = 0;
    acquired: atomic.Atomic(u64) = .{};
    contended: atomic.Atomic(u64) = .{};
    waited: atomic.Atomic(u64) = .{};
    waited_longest: atomic.Atomic(u64) = .{};
    held_longest: atomic.Atomic(u64) = .{};
};

/// A lock with a name is listed from here on, any other from the first wait for it.
pub const Lock.create := fn(name: String = "", site: meta.Location = meta.caller()) -> Lock {
    if name.count == 0 {
        return .{ created = site };
    }
    return .{
        name = allocation.Name.of(name),
        created = site,
        listing = live.Listed.open(&LOCK, name, site),
        is_listed = .{ value = 1 },
    };
};

/// Runs `body` with the queue, the listing and the place of the holder to itself. It gives nobody a turn, since a
/// thread that looks at the lock could not wait for one that has the guard.
const Lock.guarded := fn(lock: *Lock, $body: fn() -> $R) -> R {
    return looking(
        fn[lock]() {
            lock.guard.acquire();
            defer lock.guard.release();
            return body();
        },
    );
};

pub const Lock.acquire := fn(lock: *Lock, site: meta.Location = meta.caller()) {
    _ = crossed(.lock, meta.address(&lock.word));
    let record := current();
    if lock.word.compare_exchange(FREE, HELD, .acquire) is .error(_) and not lock.spin_take() {
        lock.wait(record, site);
    }
    lock.taken(record, site);
};

/// Looks at a held lock for a short while, and takes it if it comes free, so that a critical section of a few hundred
/// nanoseconds costs the waiter no sleep, no clock read and no entry in the queue. False where the lock stayed held,
/// and where a simulation runs, whose schedule gives the holder its turn only when this thread waits.
const Lock.spin_take := fn(lock: *Lock) -> b8 {
    if book().is_simulated {
        return false;
    }
    let mut pauses: u32 = 1;
    while pauses <= LOCK_SPIN_PAUSES_MAX limit none {
        // The exchange comes only on a lock seen free, so waiters share its cache line instead of passing it round.
        if lock.word.load(.relaxed) == FREE and lock.word.compare_exchange(FREE, HELD, .acquire) is .value(_) {
            return true;
        }
        for _ in 0 .. pauses {
            pause();
        }
        pauses *= 2;
    }
    return false;
};

/// Whether the lock was free, and is now held.
pub const Lock.acquire_now := fn(lock: *Lock, site: meta.Location = meta.caller()) -> b8 {
    let address := meta.address(&lock.word);
    let decision := crossed(.attempt, address);
    if decision == .fails {
        return false;
    }
    let record := current();
    if lock.word.compare_exchange(FREE, HELD, .acquire) is .error(_) {
        if decision != .waits {
            _ = crossed(.refused, address);
            return false;
        }
        lock.wait(record, site);
    }
    lock.taken(record, site);
    return true;
};

const Lock.taken := fn(lock: *Lock, record: *Record, site: meta.Location) {
    lock.holder.store(.some(record), .relaxed);
    if live.IS_MEASURING {
        lock.acquired.add(1, .relaxed);
        lock.guarded(
            fn[lock, site]() {
                lock.held_site = site;
                lock.held_since = now();
            },
        );
    }
    if lock.is_listed.load(.acquire) == 1 {
        lock.listing.link_set(LOCK_HELD_BY, &record.listed);
    }
    _ = crossed(.locked, meta.address(&lock.word));
};

pub const Lock.release := fn(lock: *Lock) {
    if live.IS_MEASURING {
        // Read before the `assert`, whose condition is pure, R-240, and an atomic read is not.
        let is_held := lock.is_held();
        assert is_held;
        looking(
            fn[lock]() {
                // Only the holder writes `held_since`. The registry is written only when the longest hold grew.
                let held := math.subtract_saturate(now(), lock.held_since);
                if held > lock.held_longest.load(.relaxed) {
                    raise(&lock.held_longest, held);
                    lock.listed().set(LOCK_HELD_LONGEST, lock.held_longest.load(.relaxed));
                }
            },
        );
    }
    if lock.is_listed.load(.acquire) == 1 {
        lock.listing.link_set(LOCK_HELD_BY, &live.Listed.{});
    }
    if CROSSES {
        _ = context.threads.cross(.{ kind = .unlock, address = meta.address(&lock.word) });
    }
    lock.holder.store(.none, .relaxed);
    if lock.word.exchange(FREE, .release) == HELD_WAITED {
        // Another thread may have taken and destroyed the lock by now, so only its address is used.
        context.threads.wake(&lock.word, 1);
    }
};

/// Whether the calling thread holds the lock.
pub const Lock.is_held := fn(lock: *Lock) -> b8 {
    let .some(holder) := lock.holder.load(.relaxed) else {
        return false;
    };
    return meta.same(holder, current());
};

/// The locks the calling thread holds, each with its name and the place that made it. A lock without a name stands
/// among them once a thread had to wait for it.
pub const held_locks := fn() -> HeldLocks {
    let own := current().listed;
    return .{ locks = own.registry.or(context.live).walk(.{ kind = .some(LOCK.name) }), holder = own.object };
};

pub const HeldLocks := struct {
    locks: live.Walk;
    holder: live.Object;
};

pub const HeldLocks.Item := live.Resource;

pub const HeldLocks.next := fn(held: *mut HeldLocks) -> ?live.Resource {
    while let .some(lock) := held.locks.next() limit none {
        if lock.links[LOCK_HELD_BY] == held.holder {
            return .some(lock);
        }
    }
    return .none;
};

#resource.Release
pub const Lock.destroy := fn(lock: *Lock) {
    let found := lock.word.exchange(DESTROYED, .acquire_release);
    meta.check(found != DESTROYED, .memory, "a lock was destroyed twice");
    meta.check(found == FREE, .memory, "a lock was destroyed while a thread held it");
    lock.listed().close();
};

/// Sleeps until the lock is this thread's.
const Lock.wait := fn(lock: *Lock, record: *Record, site: meta.Location) {
    meta.check(lock.word.load(.relaxed) != DESTROYED, .memory, "a lock was used after its destroy");
    lock.list();
    let since := record.wait_begin(.lock, lock.listed(), site);
    let mut entry: Waiting = .{ record, site, since };
    lock.enter_queue(&mut entry);

    let is_simulated := book().is_simulated;
    if is_simulated {
        record.publish(.some(lock), .none);
    }
    let mut look_after := LOOK_AFTER_NANOSECONDS;
    let mut is_long := false;
    @trace("thread.lock.wait") {
        loop:taking limit none {
            // Whoever takes the lock here leaves it marked, since others may still sleep on it.
            let found := lock.word.exchange(HELD_WAITED, .acquire);
            if found == FREE {
                break taking;
            }
            if found == DESTROYED {
                lock.word.store(DESTROYED, .relaxed);
                _ = record.withdraw();
                meta.trap(.memory, "a lock was destroyed while a thread waited for it");
            }
            let mut left: ?u64 = .none;
            if not is_simulated {
                let waited := math.subtract_saturate(now(), since);
                if waited >= look_after {
                    if not is_long or record.wait_report(waited) {
                        record.publish(.some(lock), .none);
                    }
                    look_after = if is_long {
                        math.multiply_saturate(look_after, 2)
                    } else {
                        WAIT_REPORT_NANOSECONDS
                    };
                    is_long = true;
                }
                left = .some(math.subtract_saturate(look_after, waited));
            }
            context.threads.wait(&lock.word, HELD_WAITED, left);
        }
    }

    if is_simulated or is_long {
        _ = record.withdraw();
    }
    let waited := record.wait_end(since);
    lock.leave_queue(&mut entry);
    lock.contended.add(1, .relaxed);
    lock.waited.add(waited, .relaxed);
    raise(&lock.waited_longest, waited);
    lock.listed().add(LOCK_CONTENDED);
    lock.listed().add(LOCK_WAITED, waited);
    lock.listed().set(LOCK_WAITED_LONGEST, lock.waited_longest.load(.relaxed));
};

/// Lists a lock without a name from its first wait on. The holder took it unlisted, so its link is set here.
const Lock.list := fn(lock: *Lock) {
    lock.guarded(
        fn[lock]() {
            if lock.is_listed.load(.relaxed) == 0 {
                lock.listing = live.Listed.open(&LOCK, "", lock.created);
                lock.is_listed.store(1, .release);
                if let .some(holder) := lock.holder_read() {
                    lock.listing.link_set(LOCK_HELD_BY, &holder.listed);
                }
            }
        },
    );
};

/// A copy of the holder's record, since that thread may let the lock go and end at any time.
const Lock.holder_read := fn(lock: *Lock) -> ?Holding {
    return book().guarded(
        fn[lock]() -> ?Holding {
            let record := lock.holder.load(.relaxed)?;
            return .some(.{ index = record.index, name = record.name, listed = record.listed });
        },
    );
};

const Holding := struct {
    index: u32;
    name: allocation.Name;
    listed: live.Listed;
};

/// A lock without a name that nobody waited for yet gives the default.
const Lock.listed := fn(lock: *Lock) -> live.Listed {
    return if lock.is_listed.load(.acquire) == 1 { lock.listing } else { .{} };
};

const Lock.enter_queue := fn(lock: *Lock, entry: *mut Waiting) {
    lock.guarded(
        fn[lock, entry]() {
            entry.next = lock.queue;
            lock.queue = .some(entry);
        },
    );
    lock.listed().add(LOCK_WAITING);
};

const Lock.leave_queue := fn(lock: *Lock, entry: *mut Waiting) {
    lock.guarded(
        fn[lock, entry]() {
            let mut place := &mut lock.queue;
            while let .some(found) := *place limit none {
                if meta.same(found, entry) {
                    *place = entry.next;
                    return;
                }
                place = &mut found.next;
            }
        },
    );
    lock.listed().subtract(LOCK_WAITING);
};

/// Its name, or the place that made it.
const Lock.label := fn(lock: *Lock) -> String {
    return if lock.name.count > 0 { lock.name.view() } else { f"of {lock.created.file}:{lock.created.line}" };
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

pub const Holder := struct {
    index: u32;
    name: allocation.Name;
    /// Where it took the lock and when, by `context.clock.elapsed()`, in builds that measure, R-259; zero in others.
    site: meta.Location;
    since_nanoseconds: u64;
};

pub const LockStatistics := struct {
    name: String;
    created: meta.Location;
    /// Whoever holds the lock now.
    holder: ?Holder;
    waiting_count: u64;
    /// How often it was taken, and the longest it was held, in builds that measure; 0 in others.
    acquired_count: u64;
    held_longest_nanoseconds: u64;
    /// How often a thread had to wait, how long all of them did together, and the longest one.
    contended_count: u64;
    waited_nanoseconds: u64;
    waited_longest_nanoseconds: u64;
};

pub const Lock.statistics := fn(lock: *Lock) -> LockStatistics {
    return lock.guarded(
        fn[lock]() -> LockStatistics {
            let mut waiting_count: u64 = 0;
            let mut next := lock.queue;
            while let .some(entry) := next limit none {
                waiting_count += 1;
                next = entry.next;
            }
            return .{
                name = lock.name.view(),
                created = lock.created,
                holder = lock.holder_read().map(
                    fn[lock](holding) Holder.{
                        index = holding.index,
                        name = holding.name,
                        site = lock.held_site,
                        since_nanoseconds = lock.held_since,
                    },
                ),
                waiting_count,
                acquired_count = lock.acquired.load(.relaxed),
                held_longest_nanoseconds = lock.held_longest.load(.relaxed),
                contended_count = lock.contended.load(.relaxed),
                waited_nanoseconds = lock.waited.load(.relaxed),
                waited_longest_nanoseconds = lock.waited_longest.load(.relaxed),
            };
        },
    );
};

pub const Waiter := struct {
    index: u32 = 0;
    name: allocation.Name = .{};
    site: meta.Location = error.NOWHERE;
    since_nanoseconds: u64 = 0;
};

/// Writes who waits for the lock into `out`, the last to come first, and returns the part it filled.
pub const Lock.waiters := fn(lock: *Lock, out: Slice(*mut Waiter)) -> Slice(*mut Waiter) {
    return lock.guarded(
        fn[lock, out]() -> Slice(*mut Waiter) {
            let mut count: u64 = 0;
            let mut next := lock.queue;
            while let .some(entry) := next and count < out.count limit iterations out.count {
                out[count] = .{
                    index = entry.record.index,
                    name = entry.record.name,
                    site = entry.site,
                    since_nanoseconds = entry.since,
                };
                count += 1;
                next = entry.next;
            }
            return out[..count];
        },
    );
};

// Deadlocks.
//
// A long wait is published under `Records.lock` and followed there in the same step. While that lock is held no thread
// leaves a published wait, so each thread on the way still holds what it held, and a circle found is one that stands.
// The last thread to publish sees all the others, so none is missed.

/// Puts down what the calling thread waits for, and traps when it thereby waits for itself.
const Record.publish := fn(record: *Record, lock: ?*Lock, thread: ?*Record) {
    record.stack.count = stack_read(record.stack.frames[..]);
    let count := book().guarded(
        fn[record, lock, thread]() {
            record.waiting_lock = lock;
            record.waiting_thread = thread;
            return record.circle_mark();
        },
    );
    if count > 0 {
        deadlock_report(record, count);
    }
};

/// Takes back what `publish` put down. False in a deadlock that another thread prints, where it has to stand.
const Record.withdraw := fn(record: *Record) -> b8 {
    return book().guarded(
        fn[record]() {
            if record.is_in_circle {
                return false;
            }
            record.waiting_lock = .none;
            record.waiting_thread = .none;
            return true;
        },
    );
};

/// Who a published wait waits for: the holder of its lock or the thread it joins.
const Record.waits_for := fn(record: *Record) -> ?*Record {
    return if let .some(lock) := record.waiting_lock { lock.holder.load(.relaxed) } else { record.waiting_thread };
};

/// How many threads wait in a circle through `record`, 0 for none. It marks each of them.
const Record.circle_mark := fn(record: *Record) -> u64 {
    let mut count: u64 = 1;
    let mut next := record.waits_for();
    while let .some(waiting) := next and not meta.same(waiting, record) limit none {
        count += 1;
        // Longer than there are threads, it has run into a circle this one is not part of.
        if count > THREADS_MAX {
            return 0;
        }
        next = waiting.waits_for();
    }
    if next is .none {
        return 0;
    }
    let mut marked := record;
    for _ in 0 .. count {
        marked.is_in_circle = true;
        marked = marked.waits_for().or(record);
    }
    return count;
};

const deadlock_report := fn(record: *Record, count: u64) -> noreturn {
    // The circle stands still, so its records are read as they are. The logger may need one of these locks, so the
    // lines go to standard error without it.
    record.is_reporting = true;
    io.eprintln(f"deadlock: {count} threads wait for one another");
    let mut waiting := record;
    for _ in 0 .. count {
        let words := waiting.waits_text(context.temporary).or("waits");
        io.eprintln(f"  thread {waiting.name.view()}, index {waiting.index}, system id {waiting.system_id}, {words}");
        waiting.stack.print();
        waiting = waiting.waits_for().or(record);
    }
    // A test may catch the trap, and its thread goes on.
    record.is_reporting = false;
    book().guarded(
        fn[record]() {
            record.is_in_circle = false;
            record.waiting_lock = .none;
            record.waiting_thread = .none;
        },
    );
    meta.trap(.assert, "deadlock");
};

// The mutex.

@synchronizes
const MutexState := struct(T: type) {
    lock: Lock;
    value: T;
};

/// A value only one thread at a time reads or writes. A copy is another handle on the same lock and value. The state
/// lives in the `context.allocator` of `create`, so it is there until that arena is reset.
@synchronizes
pub const Mutex := struct(T: type) {
    state: *mut MutexState(T);
};

pub const MutexOptions := struct {
    /// Lists the lock in `context.live` from the start.
    name: String = "";
};

pub const Mutex.create := fn(
    T: type,
    value: T,
    options: MutexOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Mutex(T), error.Error) {
    let state := context.allocator.push_uninitialized(MutexState(T), 1)!.start;
    *state = .{ lock = Lock.create(options.name, site), value };
    return Mutex(T).{ state };
};

/// Runs `body` on the value while no other thread can. The pointer must not outlive the call. Locking it again inside
/// `body` is a deadlock.
pub const Mutex.locked := fn(mutex: Mutex($T), $body: fn(value: *mut T), site: meta.Location = meta.caller()) {
    mutex.state.lock.acquire(site);
    defer mutex.state.lock.release();
    body(&mut mutex.state.value);
};

/// As `locked`, but answers false at once, without running `body`, when the lock is held.
pub const Mutex.locked_now := fn(
    mutex: Mutex($T),
    $body: fn(value: *mut T),
    site: meta.Location = meta.caller(),
) -> b8 {
    if not mutex.state.lock.acquire_now(site) {
        return false;
    }
    defer mutex.state.lock.release();
    body(&mut mutex.state.value);
    return true;
};

#resource.Release
pub const Mutex.destroy := fn(mutex: Mutex($T)) {
    mutex.state.lock.destroy();
};

pub const Mutex.statistics := fn(mutex: Mutex($T)) -> LockStatistics {
    return mutex.state.lock.statistics();
};

/// Writes who waits for the mutex into `out`, the last to come first, and returns the part it filled.
pub const Mutex.waiters := fn(mutex: Mutex($T), out: Slice(*mut Waiter)) -> Slice(*mut Waiter) {
    return mutex.state.lock.waiters(out);
};

// The spin lock.

/// For a few instructions that never sleep; anything longer belongs in a `Mutex`. It keeps no holder and is not listed,
/// since what it guards is what the lists are made of.
@synchronizes
pub const SpinLock := struct {
    word: atomic.Atomic(u32) = .{};
};

/// How often a thread that crashed yields before it goes on without the lock.
const CRASHED_YIELDS_MAX: u32 = 1024;

pub const SpinLock.acquire := fn(lock: *SpinLock) {
    let mut pauses: u32 = 1;
    let mut yields: u32 = 0;
    // The exchange comes only on a lock seen free, so waiters share its cache line instead of passing it round.
    while lock.word.exchange(HELD, .acquire) != FREE limit none {
        while lock.word.load(.relaxed) != FREE limit none {
            if pauses > SPIN_PAUSES_MAX {
                yields += 1;
                // The holder stands still for good, and what it guards is better read half changed than not at all.
                if yields > CRASHED_YIELDS_MAX and crash.is_crashing() {
                    return;
                }
                // Held this long, the holder has lost its processor, and only a yield can give it back.
                yield();
                continue;
            }
            for _ in 0 .. pauses {
                pause();
            }
            pauses *= 2;
        }
    }
};

/// Whether the lock was free, and is now held.
pub const SpinLock.acquire_now := fn(lock: *SpinLock) -> b8 {
    return lock.word.exchange(HELD, .acquire) == FREE;
};

pub const SpinLock.release := fn(lock: *SpinLock) {
    lock.word.store(FREE, .release);
};

/// Tells the processor that this is a spin, so the other thread of its core runs on.
const pause := fn() {
    switch build.target.arch {
        case .x86_64: { asm(.x86_64)[] { "pause" } };
        case .aarch64: { asm(.aarch64)[] { "yield" } };
        case _: { atomic.fence(.relaxed); };
    }
};

// The semaphore.

/// A count threads wait on until it is above zero.
@synchronizes
pub const Semaphore := struct {
    state: *mut SemaphoreState;
};

@synchronizes
const SemaphoreState := struct {
    /// The count in the lower half and how many threads wait in the upper, so that a post reads both in the one step
    /// that lets another thread go on, which may destroy the semaphore.
    word: atomic.Atomic(u64);
    listed: live.Listed;
};

const ONE_WAITING: u64 = 1 << 32;

const count_of := fn(word: u64) -> u32 {
    return convert.truncate(u32, word);
};

const waiting_of := fn(word: u64) -> u32 {
    return convert.truncate(u32, word >> 32);
};

/// The half that holds the count, which threads sleep on. It stands first, since every target is little-endian.
const SemaphoreState.count_word := fn(state: *mut SemaphoreState) -> *atomic.Atomic(u32) {
    return raw.typed(atomic.Atomic(u32), &mut state.word);
};

pub const SemaphoreOptions := struct {
    count: u32 = 0;
    name: String = "";
    /// Where the state lives, `.none` for `context.allocator`.
    memory: ?*mut arena.Arena = .none;
};

pub const Semaphore.create := fn(
    options: SemaphoreOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Semaphore, error.Error) {
    let memory := options.memory.or(context.allocator);
    let state := memory.push_uninitialized(SemaphoreState, 1)!.start;
    let listed := live.Listed.open(&SEMAPHORE, options.name, site);
    listed.set(SEMAPHORE_COUNT, options.count);
    *state = .{ word = .{ value = options.count }, listed };
    return Semaphore.{ state };
};

/// Raises the count and wakes one waiting thread, which may destroy the semaphore at once.
pub const Semaphore.post := fn(semaphore: Semaphore) {
    let state := semaphore.state;
    let count_word := state.count_word();
    if live.IS_MEASURING {
        state.listed.add(SEMAPHORE_COUNT);
    }
    let before := state.word.add(1, .sequential);
    // From here on only the address is used.
    meta.check(count_of(before) != u32.maximum, .overflow, "a semaphore was posted past its largest count");
    if waiting_of(before) > 0 {
        context.threads.wake(count_word, 1);
    }
};

/// Lowers the count, waiting while it is zero.
pub const Semaphore.wait := fn(semaphore: Semaphore, site: meta.Location = meta.caller()) {
    let is_taken := semaphore.take(.none, site);
    assert is_taken;
};

/// As `wait`, but false once `timeout` has passed. A zero timeout never waits.
pub const Semaphore.wait_for := fn(
    semaphore: Semaphore,
    timeout: time.Duration,
    site: meta.Location = meta.caller(),
) -> b8 {
    return semaphore.take(.some(convert.exact(u64, math.max(timeout.nanoseconds(), 0))), site);
};

const Semaphore.take := fn(semaphore: Semaphore, timeout: ?u64, site: meta.Location) -> b8 {
    let state := semaphore.state;
    // Whoever takes the last of the count may destroy it, so only the address is used after that.
    let address := meta.address(&state.word);
    let decision := crossed(.attempt, address);
    if decision == .fails {
        return false;
    }
    let patient: ?u64 = if decision == .waits { .none } else { timeout };
    let is_taken := state.take_now(1) or (patient != .some(0) and semaphore.take_waiting(patient, site));
    _ = crossed(if is_taken { .locked } else { .refused }, address);
    return is_taken;
};

const Semaphore.take_waiting := fn(semaphore: Semaphore, timeout: ?u64, site: meta.Location) -> b8 {
    let state := semaphore.state;
    let record := current();
    let listed := state.listed;
    let since := record.wait_begin(.semaphore, listed, site, timeout is .none);
    let mut patience: Patience = .{ record, since };
    state.word.add(ONE_WAITING, .sequential);
    listed.add(SEMAPHORE_WAITING);
    let mut is_taken := false;
    @trace("thread.semaphore.wait") {
        loop:taking limit none {
            is_taken = state.take_now(1 + ONE_WAITING);
            if is_taken {
                break taking;
            }
            let mut left: ?u64 = .none;
            if let .some(nanoseconds) := timeout {
                let waited := math.subtract_saturate(now(), since);
                if waited >= nanoseconds {
                    state.word.subtract(ONE_WAITING, .sequential);
                    break taking;
                }
                left = .some(nanoseconds - waited);
            } else {
                left = patience.look();
            }
            context.threads.wait(state.count_word(), 0, left);
        }
    }
    listed.subtract(SEMAPHORE_WAITING);
    listed.add(SEMAPHORE_WAITED, record.wait_end(since));
    return is_taken;
};

/// Takes `share` from the word if the count is above zero: one of the count, and with it the caller's place among those
/// that wait.
const SemaphoreState.take_now := fn(state: *SemaphoreState, share: u64) -> b8 {
    let mut found := state.word.load(.relaxed);
    while count_of(found) > 0 limit none {
        switch state.word.compare_exchange_weak(found, found - share, .acquire) {
            case .value(_): {
                if live.IS_MEASURING {
                    state.listed.subtract(SEMAPHORE_COUNT);
                }
                return true;
            };
            case .error(newer): { found = newer; };
        }
    }
    return false;
};

/// How often `wait` would return at once.
pub const Semaphore.count := fn(semaphore: Semaphore) -> u32 {
    return count_of(semaphore.state.word.load(.relaxed));
};

/// No thread may wait on it any more. One that is inside `post` may still be there.
#resource.Release
pub const Semaphore.destroy := fn(semaphore: Semaphore) {
    let state := semaphore.state;
    let waiting := waiting_of(state.word.load(.acquire));
    meta.check(waiting == 0, .memory, "a semaphore was destroyed while a thread waited on it");
    state.listed.close();
};

/// When a wait on a semaphore or a channel looks at itself. No circle shows that it never ends, since any thread may
/// post or send, so it is logged after a while, and louder once no thread of the program is left to do that.
const Patience := struct {
    record: *Record;
    since: u64;
    look_after: u64 = WAIT_REPORT_NANOSECONDS;
    /// What `Records.standstill` said at the last look.
    waits_before: ?u64 = .none;
    is_told: b8 = false;
};

/// Reports the wait if it is time, and says how long to sleep until the next look.
const Patience.look := fn(patience: *mut Patience) -> ?u64 {
    let records := book();
    if records.is_simulated {
        return .none;
    }
    let waited := math.subtract_saturate(now(), patience.since);
    if waited >= patience.look_after {
        // From now and not from the last look, or after a stop of the whole program, as by a debugger, the next looks
        // would all come at once, before a woken thread had the time to run.
        patience.look_after = math.multiply_saturate(waited, 2);
        let waits := records.standstill();
        // One that was just woken looks like one that waits, so it has to be the same twice.
        let is_standstill := waits is .some(_) and waits == patience.waits_before and not patience.is_told;
        patience.waits_before = waits;
        patience.is_told = patience.is_told or is_standstill;
        _ = patience.record.wait_report(waited, is_standstill);
    }
    return .some(math.subtract_saturate(patience.look_after, waited));
};

/// How a replay waits for its turn: sleeps while `word` holds `seen`, and runs `report` once that has taken
/// `report_after` nanoseconds. False once every thread of the program waits, so that `word` never changes.
pub const turn_wait := fn(word: *atomic.Atomic(u32), seen: u32, report_after: u64, $report: fn()) -> b8 {
    let record := current();
    // It may come within another wait, as the join of a thread does.
    let outer := record.pause;
    let since := record.wait_begin(.turn, .{}, error.NOWHERE);
    defer {
        _ = record.wait_end(since);
        record.show(outer);
    }
    let mut patience: Patience = .{ record, since };
    let mut is_reported := false;
    while word.load(.acquire) == seen limit none {
        let mut left := patience.look();
        if patience.is_told {
            return word.load(.acquire) != seen;
        }
        if not is_reported and let .some(nanoseconds) := left {
            let waited := math.subtract_saturate(now(), since);
            if waited >= report_after {
                is_reported = true;
                report();
            } else {
                left = .some(math.min(nanoseconds, report_after - waited));
            }
        }
        context.threads.wait(word, seen, left);
    }
    return true;
};

// The channel.

/// The channel was closed, and takes no more values.
pub const Closed := union {
    closed;
};

@synchronizes
const ChannelState := struct(T: type) {
    lock: Lock;
    slots: Slice(*mut T);
    /// The slot of the oldest value.
    head: u64 = 0;
    /// The slot the next value goes to. Both wrap by comparison, since the capacity is no power of two.
    next_slot: u64 = 0;
    count: u64 = 0;
    is_closed: b8 = false;
    /// Each counts up under the lock when a value came in or went out, so a thread sleeps on what it saw there.
    filled: atomic.Atomic(u32) = .{};
    emptied: atomic.Atomic(u32) = .{};
    receivers_waiting: u32 = 0;
    senders_waiting: u32 = 0;
    listed: live.Listed;
};

/// A queue of up to `capacity` values between threads, the oldest received first. A copy is another handle on the same
/// queue, which lives in the `context.allocator` of `create`.
@synchronizes
pub const Channel := struct(T: type) {
    state: *mut ChannelState(T);
};

pub const ChannelOptions := struct {
    name: String = "";
};

pub const Channel.create := fn(
    T: type,
    capacity: u64,
    options: ChannelOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Channel(T), error.Error)
requires capacity > 0
{
    let memory := context.allocator;
    let slots := memory.push_uninitialized(T, capacity)!;
    let state := memory.push_uninitialized(ChannelState(T), 1)!.start;
    let listed := live.Listed.open(&CHANNEL, options.name, site);
    listed.capacity_set(CHANNEL_QUEUED, capacity);
    *state = .{ lock = .{ created = site }, slots, listed };
    return Channel(T).{ state };
};

// Whoever a value or a close reaches may destroy the channel at once. So each function here changes and reads the state
// under the lock, and afterwards only wakes by an address.

/// Waits while the channel is full.
pub const Channel.send := fn(
    channel: Channel($T),
    value: T,
    site: meta.Location = meta.caller(),
) -> Result(void, Closed) {
    let state := channel.state;
    let listed := state.listed;
    let filled := &state.filled;
    let mut has_waited := false;
    loop limit none {
        state.lock.acquire(site);
        if has_waited {
            state.senders_waiting -= 1;
            listed.subtract(CHANNEL_SENDERS_WAITING);
        }
        if state.is_closed {
            state.lock.release();
            return .error(.closed);
        }
        if state.count < state.slots.count {
            state.slots[state.next_slot] = value;
            state.next_slot += 1;
            if state.next_slot == state.slots.count {
                state.next_slot = 0;
            }
            state.count += 1;
            if live.IS_MEASURING {
                listed.set(CHANNEL_QUEUED, state.count);
                listed.add(CHANNEL_SENT);
            }
            // The lock orders the counts against what waiters read under it; the release is for the read without it.
            filled.add(1, .release);
            let is_awaited := state.receivers_waiting > 0;
            state.lock.release();
            if is_awaited {
                context.threads.wake(filled, 1);
            }
            return .value(.{});
        }
        state.senders_waiting += 1;
        listed.add(CHANNEL_SENDERS_WAITING);
        has_waited = true;
        let seen := state.emptied.load(.relaxed);
        state.lock.release();
        listed.add(CHANNEL_SEND_WAITED, change_wait(&state.emptied, seen, .send, listed, site));
    }
};

/// The oldest value, waiting while there is none; `.none` once the channel is closed and drained.
pub const Channel.receive := fn(channel: Channel($T), site: meta.Location = meta.caller()) -> ?T {
    let state := channel.state;
    let listed := state.listed;
    let emptied := &state.emptied;
    let mut has_waited := false;
    loop limit none {
        state.lock.acquire(site);
        if has_waited {
            state.receivers_waiting -= 1;
            listed.subtract(CHANNEL_RECEIVERS_WAITING);
        }
        if state.count > 0 {
            let value := state.slots[state.head];
            state.head += 1;
            if state.head == state.slots.count {
                state.head = 0;
            }
            state.count -= 1;
            if live.IS_MEASURING {
                listed.set(CHANNEL_QUEUED, state.count);
                listed.add(CHANNEL_RECEIVED);
            }
            emptied.add(1, .release);
            let is_awaited := state.senders_waiting > 0;
            state.lock.release();
            if is_awaited {
                context.threads.wake(emptied, 1);
            }
            return .some(value);
        }
        if state.is_closed {
            state.lock.release();
            return .none;
        }
        state.receivers_waiting += 1;
        listed.add(CHANNEL_RECEIVERS_WAITING);
        has_waited = true;
        let seen := state.filled.load(.relaxed);
        state.lock.release();
        listed.add(CHANNEL_RECEIVE_WAITED, change_wait(&state.filled, seen, .receive, listed, site));
    }
};

/// Refuses every `send` from here on, those that wait included. What is queued can still be received.
pub const Channel.close := fn(channel: Channel($T), site: meta.Location = meta.caller()) {
    let state := channel.state;
    let (filled, emptied) := (&state.filled, &state.emptied);
    state.lock.acquire(site);
    state.is_closed = true;
    state.listed.state_set(CHANNEL_CLOSED);
    filled.add(1, .release);
    emptied.add(1, .release);
    let has_receivers := state.receivers_waiting > 0;
    let has_senders := state.senders_waiting > 0;
    state.lock.release();
    if has_receivers {
        context.threads.wake(filled, u32.maximum);
    }
    if has_senders {
        context.threads.wake(emptied, u32.maximum);
    }
};

pub const ChannelStatistics := struct {
    queued_count: u64;
    capacity: u64;
    is_closed: b8;
    senders_waiting: u32;
    receivers_waiting: u32;
};

pub const Channel.statistics := fn(channel: Channel($T)) -> ChannelStatistics {
    let state := channel.state;
    state.lock.acquire();
    defer state.lock.release();
    return .{
        queued_count = state.count,
        capacity = state.slots.count,
        is_closed = state.is_closed,
        senders_waiting = state.senders_waiting,
        receivers_waiting = state.receivers_waiting,
    };
};

/// No thread may use it any more, but one on its way out of a call that let this one go on may still be there. A
/// `close` is not enough for that, since a thread it wakes still uses the channel, so join those that wait first.
/// Values still queued are dropped, and their number logged.
#resource.Release
pub const Channel.destroy := fn(channel: Channel($T)) {
    let state := channel.state;
    if state.count > 0 {
        log.debug("a channel was destroyed with values in it", .{ count = state.count });
    }
    state.lock.destroy();
    let waiting := state.senders_waiting + state.receivers_waiting;
    meta.check(waiting == 0, .memory, "a channel was destroyed while a thread waited on it");
    state.listed.close();
};

/// Sleeps until `changed` is no longer `seen`, and returns how long that took.
const change_wait := fn(
    changed: *atomic.Atomic(u32),
    seen: u32,
    wait: Wait,
    target: live.Listed,
    site: meta.Location,
) -> u64 {
    let record := current();
    let since := record.wait_begin(wait, target, site);
    let mut patience: Patience = .{ record, since };
    @trace("thread.channel.wait") {
        while changed.load(.acquire) == seen limit none {
            context.threads.wait(changed, seen, patience.look());
        }
    }
    return record.wait_end(since);
};
