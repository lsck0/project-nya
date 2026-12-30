//! What a run was told by the system, kept so that it can be told the same again, R-165, R-224: `sim.record` puts a
//! recorder in front of a table, `sim.replay_crossings` a replayer in its place, and `record_start` and `replay_start`
//! do both for the whole context and a file.
//!
//! A replay hands each crossing out in the recorded order, thread by thread, and stops at the first one that asks for
//! something else. Past the last entry each thread waits, since another may still be about to trap or to end the program,
//! and once all of them wait the replay says that the recording is over. Each thread's number is kept with it, the order in which threads take a `std/thread` lock or semaphore,
//! and who tried and got none, at once or after a time. The order in which they change an atomic or a spin lock is not,
//! so a program that hangs on that may go another way.
//!
//! A recording holds everything the program was told: each file and packet it read, what a person typed, and every random
//! byte, of which keys are made. So nobody but its user may open the file, and its first lines say what is in it. What
//! the keyring gave is left out, so in a replay the keyring refuses to give it.
//!
//! Nothing in a recording is trusted, since the file may be damaged or come from somebody else. Each length is held against
//! the bytes that are left, each value against what its type and the call allow, and what does not hold ends the program
//! with one line that names the place in the file. Every field is written and read by itself, those of an `@opaque`
//! struct too: a replay has to give back what was seen, which no function of the type's own module promises.
//!
//! What only looks at the program, a log line or a span, is no part of it: a recording keeps none of its calls. In a
//! replay its clock stands at the last moment the program asked for.
//!
//! Each call of a replay into a table goes through `replayed`, which answers from the recording or refuses. The handles
//! and paths the program has are those of the recording, so none of them reaches the system. What does are the program's
//! threads, its end, and what it prints, logs and tells of a crash, on the replay's own two streams.
scope record;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const clocks := scope "std/clock";
const code := scope "std/os/code";
const convert := scope "std/convert";
const crash := scope "std/crash";
const digests := scope "std/sim/digest";
const entropies := scope "std/entropy";
const file := scope "std/file";
const hash := scope "std/hash";
const io := scope "std/io";
const iter := scope "std/iter";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const interprocess := scope "std/platform/interprocess";
const map := scope "std/map";
const math := scope "std/math";
const meta := scope "std/meta";
const net := scope "std/net";
const platforms := scope "std/platform";
const processes := scope "std/process";
const random := scope "std/random";
const storage := scope "std/memory";
const terminals := scope "std/terminal";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";
const varint := scope "std/wire";
const worlds := scope "std/sim/world";

/// The first line is the format's version. The rest is for whoever finds the file.
const MAGIC := "nya recording 2\nThis file holds everything the program read while it ran: files, network, input and random bytes, so passwords,\nkeys and tokens may be among them. Give it to nobody who may not have those, and delete it when it is no longer needed.\n\n";

/// The exit code of a replay that went another way than the recording or cannot read it.
const EXIT_DIVERGED: u8 = 101;

/// The entry that ends the recording of a program that crashed. It holds the status that one ended with.
const CRASHED := "the crash";

/// Only its user may read or write a recording.
const PERMISSIONS: u16 = 0o600;
const PERMISSIONS_OTHERS: u16 = 0o077;

/// How often a crash gives the other threads time to finish the entry they write.
const CRASH_YIELDS_MAX: u64 = 1000;

/// Address space for one recording.
const CAPACITY_BYTES: u64 = 1 << 36;

/// What is recorded goes to the file once this much is kept.
const BUFFER_BYTES: u64 = 65536;

/// How many words the threads of a replay wait on for their turn. Threads whose numbers differ by this share one, and
/// wake one another for nothing at worst.
const TURN_WORDS: u64 = 1024;

const SEVEN_BITS: u64 = 0x7F;
/// Set in each byte of a number but the last.
const MORE: u8 = 0x80;

/// The entry of a start that the system refused.
const START_REFUSED := "Table.start refused";

const UNKNOWN: u64 = u64.maximum;

/// Before each part of the file: how many bytes it has, that number with every bit turned, and their checksum.
const PART_HEAD_BYTES: u64 = 24;

/// How long a thread waits for its turn in a replay before a line tells for whom. The other one may only compute for long,
/// so the two runs count as different once every thread waits.
const TURN_REPORT_NANOSECONDS: u64 = 10000000000;

/// One call into a table.
pub const Entry := struct {
    /// An index into `Log.operations`.
    operation: u32;
    /// `context.thread.index` of the caller.
    thread: u32;
    /// Of the arguments, without addresses and without the bytes a call fills.
    arguments: u64;
    /// The result, and what the call wrote through its arguments, as `Writer` puts them.
    written: Slice(*u8);
    /// Where `written` begins in the file, 0 for a log in memory.
    offset: u64 = 0;
};

pub const Mode := enum u8 {
    records;
    replays;
};

const Started := struct {
    handle: u64;
    /// `context.thread.index` there.
    index: u32;
};

@synchronizes
pub const Log := struct {
    mode: Mode = .records;
    memory: *mut arena.Arena;
    entries: Entry[];
    /// Every operation met, `std/file.Table.read`, in that order.
    operations: String[];
    /// The place of each of those in `operations`, which a recording looks it up by.
    operation_ids: map.Map(String, u32);
    /// The next entry a replay hands out.
    position: u64 = 0;
    /// Handles the tables gave out as `meta.Any`, by the order they were met in.
    opaques: u64[];
    /// Where each of those stands in `opaques`, by address.
    opaque_ids: map.Map(u64, u64);
    /// The threads that were started and not joined. The system names them differently in each run.
    started: Started[];
    /// The clock before anything was put in front of it, which a replay's own waits are measured by.
    clock: *mut clocks.Table;
    lock: thread.SpinLock = .{};
    /// Who has `lock`, `context.thread.index` and 1, so that a crash within an entry does not wait for itself.
    holder: atomic.Atomic(u32) = .{};
    /// What a replay's threads wait on for their turn, one word for each `context.thread.index % TURN_WORDS`. The word
    /// of the thread whose entry comes next changes when it does, and `turns_waiting` counts who sleeps on it.
    turns: Slice(*mut atomic.Atomic(u32));
    turns_waiting: Slice(*mut atomic.Atomic(u32));
    /// Where the entries go, `.none` for a log in memory.
    path: ?String = .none;
    out: ?file.File = .none;
    buffer: u8[];
    /// How much of `buffer` is whole entries.
    buffer_whole: u64 = 0;
    /// Where the part that is being written has its bytes: the thread that fills `buffer` swaps it for this one, and
    /// writes outside the lock. Set while `is_writing`.
    writing: u8[];
    /// A thread writes a part to the file, outside `lock`. Others keep filling the buffer until it is done.
    is_writing: b8 = false;
    /// Where an entry is put together before it goes into the buffer.
    scratch: u8[];
    /// The clocks as the program last saw them.
    now: time.Instant = .{};
    monotonic: time.Duration = .{};
    /// The log has said that no request over HTTP is in here.
    is_http_told: atomic.Atomic(b8) = .{};
};

pub const Log.create := fn(memory: *mut arena.Arena) -> Log {
    let turns := worlds.kept(memory.push_uninitialized(atomic.Atomic(u32), TURN_WORDS));
    let turns_waiting := worlds.kept(memory.push_uninitialized(atomic.Atomic(u32), TURN_WORDS));
    storage.fill(turns, .{});
    storage.fill(turns_waiting, .{});
    return .{
        memory,
        entries = .create(memory),
        operations = .create(memory),
        operation_ids = .create(memory),
        opaques = .create(memory),
        opaque_ids = .create(memory),
        started = .create(memory),
        clock = context.clock,
        turns,
        turns_waiting,
        buffer = .create(memory),
        writing = .create(memory),
        scratch = .create(memory),
    };
};

const Log.acquire := fn(history: *mut Log) {
    history.lock.acquire();
    history.holder.store(context.thread.index + 1, .relaxed);
};

const Log.release := fn(history: *mut Log) {
    history.holder.store(0, .relaxed);
    history.lock.release();
};

/// Hands the log out again from its start, `record` having filled it in this same run.
pub const Log.rewind := fn(history: *mut Log) {
    history.mode = .replays;
    history.position = 0;
    history.is_http_told.store(false, .release);
};

/// `std/file.Table.read by thread 2`, for a person.
pub const Log.describe := fn(history: *Log, index: u64, memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    if index >= history.entries.items.count {
        return arena.print(memory, "the end of the recording");
    }
    let entry := history.entries[index];
    return arena.print(memory, f"{history.operations[entry.operation]} by thread {entry.thread}");
};

#context.Field.{ name = "recording" }
pub const Current := struct {
    /// The program's own log, `.none` where nothing is recorded or replayed.
    log: ?*mut Log = .none;
    /// The thread is within a recorded call, so what that calls is part of it.
    is_inside: b8 = false;
};

const Link := struct(T: type) {
    inner: *mut T;
    log: *mut Log;
    /// What `operation_name` made for each field of `T`, by the field's number, once `is_named` says so.
    names: Slice(*mut String);
    is_named: Slice(*mut atomic.Atomic(u32));
};

/// The name of the operation of a field of `T` as the log keeps it, formatted the first time any thread asks.
const Link.name_of := fn(link: *mut Link($T), number: u64, field_name: String) -> String {
    if link.is_named[number].load(.acquire) == 1 {
        return link.names[number];
    }
    link.log.acquire();
    defer link.log.release();
    if link.is_named[number].load(.relaxed) == 0 {
        link.names[number] = worlds.kept(operation_name(T, field_name).copy(link.log.memory));
        link.is_named[number].store(1, .release);
    }
    return link.names[number];
};

pub const Recorder := struct(T: type) {
    table: T;
};

pub const Replayer := struct(T: type) {
    table: T;
};

/// A table that does what `inner` does and keeps it: `with context.files = &mut recorder.table { ... }`.
pub const record := fn(inner: *mut $T, history: *mut Log) -> Recorder(T) {
    let mut table := *inner;
    unroll for field in meta.fields(T) {
        if meta.kind(field.type) is .function {
            meta.field_set(
                &mut table,
                field,
                if is_kept(T, field.name) { recorded(T, field) } else { passed(T, field) },
            );
        }
    }
    if T == thread.Table {
        table.follows_locks = true;
    }
    table.inner = .some(inner);
    table.state = .some(link_make(inner, history));
    return .{ table };
};

/// A table that gives what the log holds. `inner` gets only what a replay really does: running its threads, ending the
/// program and, where the log is a file's, showing what it prints.
pub const replay_crossings := fn(history: *mut Log, inner: *mut $T) -> Replayer(T) {
    let mut table := *inner;
    unroll for field in meta.fields(T) {
        if meta.kind(field.type) is .function {
            meta.field_set(
                &mut table,
                field,
                if is_kept(T, field.name) { replayed(T, field) } else { passed(T, field) },
            );
        }
    }
    if T == thread.Table {
        table.follows_locks = true;
    }
    table.inner = .some(inner);
    table.state = .some(link_make(inner, history));
    return .{ table };
};

/// Threads really start in a replay too, so of theirs only the numbers are kept and the order of starts, joins, locks and semaphores.
const is_kept := fn(T: type, name: String) -> b8 {
    return T != thread.Table or name == "start" or name == "join" or name == "number" or name == "cross";
};

const link_make := fn(inner: *mut $T, history: *mut Log) -> meta.Any {
    let link := worlds.kept(history.memory.push_uninitialized(Link(T), 1)).start;
    let fields_count := meta.fields(T).count;
    let names := worlds.kept(history.memory.push_uninitialized(String, fields_count));
    let is_named := worlds.kept(history.memory.push_uninitialized(atomic.Atomic(u32), fields_count));
    storage.fill(names, "");
    storage.fill(is_named, .{});
    *link = .{ inner, log = history, names, is_named };
    return meta.any(link);
};

/// The name of an operation as the log keeps it.
const operation_name := fn(T: type, field_name: String) -> String {
    return worlds.kept(arena.print(context.temporary, f"{meta.type_info(T).name}.{field_name}"));
};

/// Goes on to the table behind as it is.
const passed := fn(T: type, $field: meta.Field(T)) -> field.type {
    return fn(table, ..arguments) {
        let inner := worlds.state_of(Link(T), table.state).inner;
        return meta.field_get(*inner, field)(inner, ..arguments);
    };
};

const recorded := fn(T: type, $field: meta.Field(T)) -> field.type {
    return fn(table, ..arguments) {
        let link := worlds.state_of(Link(T), table.state);
        let inner := link.inner;
        let call := meta.field_get(*inner, field);
        if context.recording.is_inside or context.thread.is_looking {
            return call(inner, ..arguments);
        }
        with context.recording.is_inside = true {
            if T == thread.Table and field.name == "cross" {
                if arguments.0.kind == .locked or arguments.0.kind == .refused {
                    link.log.add(link.name_of(meta.enum_value(field), field.name), meta.enum_value(arguments.0.kind));
                }
                return call(inner, ..arguments);
            }
            let name := link.name_of(meta.enum_value(field), field.name);
            let asked := link.log.asked(T, field.name, &arguments);
            if meta.result(field.type) == noreturn {
                // Nothing comes after it, so what is kept goes out now.
                if crash.is_crashing() {
                    status_keep(arguments.0);
                } else {
                    link.log.add(name, asked);
                    link.log.save();
                }
                return call(inner, ..arguments);
            }
            if T == thread.Table and field.name == "start" {
                // The new thread's own crossings come after its start, so that stands first.
                link.log.add(name, asked);
                let result := call(inner, ..arguments);
                switch result {
                    case .value(handle): { link.log.started_put(handle, arguments.0.index); };
                    case .error(.refused(number)): { link.log.add(START_REFUSED, convert.truncate(u64, number)); };
                }
                return result;
            }
            let result := call(inner, ..arguments);
            if digests.is_secret(T, field.name) {
                link.log.add(name, asked);
            } else {
                link.log.keep(name, asked, &result, &arguments);
            }
            return result;
        }
    };
};

const replayed := fn(T: type, $field: meta.Field(T)) -> field.type {
    return fn(table, ..arguments) {
        let link := worlds.state_of(Link(T), table.state);
        let inner := link.inner;
        let call := meta.field_get(*inner, field);
        if context.recording.is_inside or context.thread.is_looking {
            if T == thread.Table or T == terminals.Output or meta.result(field.type) == noreturn {
                return call(inner, ..arguments);
            } else if digests.is_clock_read(T, field.name) {
                return link.log.clock_seen(meta.result(field.type));
            } else {
                if T == entropies.Table {
                    storage.fill(arguments.0, 0);
                }
                return digests.unrecorded(meta.result(field.type));
            }
        }
        with context.recording.is_inside = true {
            let name := link.name_of(meta.enum_value(field), field.name);
            if T == thread.Table and field.name == "cross" {
                // The lock is asked for only once it is this thread's turn. Another thread that took it earlier than
                // recorded would hold it while it waits for its own turn.
                let kind := arguments.0.kind;
                let mut decision: thread.Decision = .proceeds;
                switch kind {
                    case .lock: { _ = link.log.turn_await(name); };
                    case .attempt: { decision = link.log.attempted(name); };
                    case .locked, .refused: { _ = link.log.take(name, meta.enum_value(kind)); };
                    case _: {};
                }
                let answered := call(inner, ..arguments);
                return if decision == .proceeds { answered } else { decision };
            }
            let asked := link.log.asked(T, field.name, &arguments);
            let entry := link.log.take(name, asked);
            if T == thread.Table and field.name == "start" {
                if let .some(number) := link.log.start_refused() {
                    return .error(.refused(number));
                }
                let result := call(inner, ..arguments);
                switch result {
                    case .value(handle): { link.log.started_put(handle, arguments.0.index); };
                    case .error(.refused(number)): {
                        link.log.stop(
                            f"the replay cannot go on: thread {arguments.0.name} started in the recording, and the system refuses it now, code {number}",
                        );
                    };
                }
                return result;
            }
            let is_real := T == thread.Table and field.name != "number";
            if is_real or meta.result(field.type) == noreturn {
                return call(inner, ..arguments);
            }
            if field.name == "secret_read" {
                return digests.unrecorded(meta.result(field.type));
            }
            if field.name == "secret_add" {
                // Whether it was kept is not known, and the keyring of a replay is not changed.
                return .value(.{});
            }
            let mut reader: Reader = .{
                bytes = entry.written,
                start = entry.offset,
                log = link.log,
                memory = digests.memory_of(&arguments),
            };
            // The names of a platform may be more than there was room for, and it says how many.
            let result := switch reader.answer(meta.result(field.type), &arguments, T == platforms.Table) {
                case .value(answered): { answered };
                case .error(broken): { link.log.broken_end(broken, name); };
            };
            if digests.is_clock_read(T, field.name) {
                link.log.clock_saw(result);
            }
            if T == terminals.Output and field.name == "write" {
                if link.log.path is .some(_) and let .value(count) := result {
                    let (stream, bytes) := arguments;
                    // Where the replay's own reader is gone, the program still goes on as recorded.
                    _ = terminals.write_all(inner, stream, bytes[..math.min(count, bytes.count)]);
                }
            }
            return result;
        }
    };
};

/// What the call asks, in one number.
const Log.asked := fn(history: *mut Log, T: type, name: String, arguments: *$A) -> u64 {
    if digests.is_secret(T, name) {
        return 0;
    } else if T == thread.Table and name == "join" {
        return history.started_take(arguments.0);
    } else if T == thread.Table and name == "start" {
        return arguments.0.index;
    } else {
        return digests.arguments_of(arguments);
    }
};

/// The system may give a new thread the handle of one that nobody joined and that is gone.
const Log.started_put := fn(history: *mut Log, handle: u64, index: u32) {
    history.acquire();
    defer history.release();
    for known in history.started.items {
        if known.handle == handle {
            known.index = index;
            return;
        }
    }
    worlds.kept(history.started.push(.{ handle, index }));
};

/// The index of the thread, `UNKNOWN` for one that was started before the recording.
const Log.started_take := fn(history: *mut Log, handle: u64) -> u64 {
    history.acquire();
    defer history.release();
    for (known, place) in history.started.items |> iter.enumerate() {
        if known.handle == handle {
            return history.started.remove_swap(place).index;
        }
    }
    return UNKNOWN;
};

/// The system's number, where it refused the start that the calling thread has just been handed. The recording says so in
/// that thread's next entry, since those of the new thread may come before it.
const Log.start_refused := fn(history: *mut Log) -> ?s32 {
    history.acquire();
    let own := context.thread.index;
    let mut refused: ?u64 = .none;
    for entry in history.entries.items[history.position..] {
        if entry.thread == own {
            let is_refused := history.operations[entry.operation] == START_REFUSED;
            refused = if is_refused { .some(entry.arguments) } else { .none };
            break;
        }
    }
    history.release();
    let .some(asked) := refused else {
        return .none;
    };
    _ = history.take(START_REFUSED, asked);
    return .some(convert.truncate(s32, asked));
};

/// How an attempt to take something without waiting for good went in the recording, once it is the thread's turn.
const Log.attempted := fn(history: *mut Log, name: String) -> thread.Decision {
    let next := history.turn_await(name);
    if history.operations[next.operation] == name {
        if next.arguments == meta.enum_value(thread.CrossingKind.refused) {
            // `refused` is not crossed again after this.
            _ = history.take(name, next.arguments);
            return .fails;
        }
        if next.arguments == meta.enum_value(thread.CrossingKind.locked) {
            return .waits;
        }
    }
    history.differ(history.position, name);
};

const Log.clock_seen := fn(history: *mut Log, T: type) -> T {
    history.acquire();
    defer history.release();
    return if T == time.Instant { history.now } else { history.monotonic };
};

const Log.clock_saw := fn(history: *mut Log, moment: time.Instant) {
    history.acquire();
    defer history.release();
    history.now = moment;
};

const Log.clock_saw := fn(history: *mut Log, moment: time.Duration) {
    history.acquire();
    defer history.release();
    history.monotonic = moment;
};

/// The program cannot go on with what the file says, and that is no fault of the program.
const Log.broken_end := fn(history: *mut Log, broken: Broken, name: String) -> noreturn {
    let path := history.path.or("in memory");
    history.stop(
        switch broken {
            case .damaged(offset), .cut(offset): {
                f"the recording {path} is damaged at byte {offset}, read for {name}"
            };
            case .out_of_memory: { f"no memory is left for the recording {path}, read for {name}" };
        },
    );
};

/// Ends a replay that cannot go on, with one line and without a report: it is not the program that failed. Its shutdown
/// functions do not run either, whose calls are in no recording.
const Log.stop := fn(history: *Log, reason: String) -> noreturn {
    if history.path is .none {
        // A log in memory is a test's.
        meta.trap(.assert, reason);
    }
    with context.recording.is_inside = true {
        terminals.restore();
        io.flush_crashed();
        // Nobody is left to tell of a line that is lost.
        _ = terminals.write_all(context.output, .error_output, f"error: {reason}\n".bytes());
        context.processes.exit(EXIT_DIVERGED);
    }
};

// The log.

const Log.operation_index := fn(history: *mut Log, name: String) -> (u32, b8) {
    if let .some(known) := history.operation_ids.get(name) {
        return (known, false);
    }
    let kept_name := worlds.kept(name.copy(history.memory));
    let index := convert.exact(u32, history.operations.items.count);
    worlds.kept(history.operations.push(kept_name));
    worlds.kept(history.operation_ids.put(kept_name, index));
    return (index, true);
};

const Log.keep := fn(history: *mut Log, name: String, asked: u64, result: *$R, arguments: *$A) {
    history.acquire();
    history.scratch.clear();
    let mut writer: Writer = .{ out = history.scratch, log = history };
    writer.value(result);
    unroll for field in meta.fields(A) {
        writer.written(meta.field_get(*arguments, field), result);
    }
    history.scratch = writer.out;
    history.push(name, asked, writer.out.items);
    let has_part := history.part_begin();
    history.release();
    if has_part {
        history.part_flush();
    }
};

const Log.add := fn(history: *mut Log, name: String, asked: u64) {
    history.acquire();
    history.push(name, asked, .{});
    let has_part := history.part_begin();
    history.release();
    if has_part {
        history.part_flush();
    }
};

/// The log is locked, and `written` stands in its scratch.
const Log.push := fn(history: *mut Log, name: String, asked: u64, written: Slice(*u8)) {
    let (operation, is_new) := history.operation_index(name);
    let mut entry: Entry = .{ operation, thread = context.thread.index, arguments = asked, written };
    if history.out is .none {
        // A file that failed leaves nothing to keep more for.
        if history.path is .none {
            entry.written = worlds.kept(history.memory.copy(written));
            worlds.kept(history.entries.push(entry));
        }
        return;
    }
    let mut writer: Writer = .{ out = history.buffer, log = history };
    writer.integer(entry.operation);
    writer.integer(entry.thread);
    writer.integer(entry.arguments);
    writer.bytes(written);
    // An operation is named where it is first met.
    let named := if is_new { name } else { "" };
    writer.value(&named);
    history.buffer = writer.out;
    history.buffer_whole = history.buffer.items.count;
};

/// Writes one part, so that a damaged one is known before anything in it is read. The first holds the header alone.
const part_write := fn(out: *mut file.File, bytes: Slice(*u8)) -> Result(void, file.Error) {
    let mut head: u8[PART_HEAD_BYTES] = .{};
    let mut writer: varint.Writer = .{ bytes = head[..] };
    writer.fixed(bytes.count);
    writer.fixed(~bytes.count);
    writer.fixed(hash.xxh3(bytes));
    out.write(head[..])!;
    out.write(bytes)!;
};

/// The part at `from`. It is cut where the program, or the machine under it, ended before all of it was written. A
/// machine that lost its power may have kept the length of the file and not what stood there, so a last part that does
/// not hold is one that was cut, and so is one with nothing but zeros after it, where several were not flushed yet. Any
/// other one is damaged, also where the machine kept a later part and lost an earlier one.
const part_read := fn(bytes: Slice(*u8), from: u64) -> Result(Slice(*u8), Broken) {
    if bytes.count - from < PART_HEAD_BYTES {
        return .error(.cut(from));
    }
    let start := from + PART_HEAD_BYTES;
    let mut head: varint.Reader = .{ bytes = bytes[from .. start] };
    let count := head.fixed(u64);
    if head.fixed(u64) != ~count {
        // Of the head some may have been written, but nothing after it.
        return .error(broken_part(from, bytes[start..]));
    }
    if count > bytes.count - start {
        return .error(.cut(from));
    }
    let part := bytes[start .. start + count];
    if head.fixed(u64) == hash.xxh3(part) {
        return part;
    }
    return .error(broken_part(from, bytes[start + count..]));
};

const broken_part := fn(from: u64, after: Slice(*u8)) -> Broken {
    return if after |> iter.all(fn(byte) *byte == 0) { .cut(from) } else { .damaged(from) };
};

/// The log is locked, and no other thread writes a part. Writes what is whole in the buffer, here and now: the crash
/// and `save` come this way, where nothing may be left for another thread.
const Log.write_out := fn(recording: *mut Log) {
    let .some(out) := &mut recording.out else {
        return;
    };
    if recording.buffer_whole == 0 {
        return;
    }
    if part_write(out, recording.buffer.items[..recording.buffer_whole]) is .error(_) {
        // A program is not stopped because its recording cannot go on.
        recording.out = .none;
        log.error("the recording ends early", .{ path = recording.path.or("") });
    }
    recording.buffer.clear();
    recording.buffer_whole = 0;
};

/// The log is locked. Whether this thread has to write a part now: the buffer is full and none is being written. The
/// buffer goes to `writing` and an empty one takes its place, so that the other threads keep recording meanwhile.
const Log.part_begin := fn(history: *mut Log) -> b8 {
    if history.out is .none or history.is_writing or history.buffer_whole < BUFFER_BYTES {
        return false;
    }
    history.part_swap();
    return true;
};

const Log.part_swap := fn(history: *mut Log) {
    let full := history.buffer;
    history.buffer = history.writing;
    history.buffer.clear();
    history.buffer_whole = 0;
    history.writing = full;
    history.is_writing = true;
};

/// Called by the thread that `part_begin` told, with the log not locked, so that the others never wait for the disk.
/// Writes the part, and then the next if the buffer filled up meanwhile.
const Log.part_flush := fn(history: *mut Log) {
    loop limit none {
        let .some(out) := &mut history.out else {
            unreachable("a part is only taken where the file is open");
        };
        let is_failed := part_write(out, history.writing.items) is .error(_);
        history.acquire();
        history.writing.clear();
        if is_failed {
            // A program is not stopped because its recording cannot go on.
            history.out = .none;
            history.buffer.clear();
            history.buffer_whole = 0;
        }
        let is_more := history.out is .some(_) and history.buffer_whole >= BUFFER_BYTES;
        if is_more {
            history.part_swap();
        } else {
            history.is_writing = false;
        }
        history.release();
        if is_failed {
            log.error("the recording ends early", .{ path = history.path.or("") });
        }
        if not is_more {
            return;
        }
    }
};

pub const Log.save := fn(history: *mut Log) {
    with context.recording.is_inside = true {
        loop limit none {
            history.acquire();
            if history.is_writing {
                // Another thread writes a part, which has to be in the file before this one.
                history.release();
                thread.yield();
                continue;
            }
            history.write_out();
            history.release();
            return;
        }
    }
};

/// Waits until the next entry is this thread's and hands it out, or ends the program where it is another call.
const Log.take := fn(history: *mut Log, name: String, asked: u64) -> Entry {
    let next := history.turn_await(name);
    if history.operations[next.operation] != name or next.arguments != asked {
        history.differ(history.position, name);
    }
    history.acquire();
    history.position += 1;
    let owner: ?u32 = if history.position < history.entries.items.count {
        .some(history.entries[history.position].thread)
    } else {
        .none
    };
    history.release();
    // Only the thread whose entry is next can go on, so it alone is woken, and only where it sleeps.
    if let .some(thread_next) := owner and thread_next != context.thread.index {
        let word := history.turn_word(thread_next);
        _ = word.add(1, .sequential);
        if history.turn_waiting(thread_next).load(.sequential) > 0 {
            context.threads.wake(word, u32.maximum);
        }
    }
    return next;
};

/// The word the thread with that number waits on for its turn, and the count of those that do.
const Log.turn_word := fn(history: *mut Log, thread_index: u32) -> *mut atomic.Atomic(u32) {
    return &mut history.turns[u64.(thread_index) % TURN_WORDS];
};

const Log.turn_waiting := fn(history: *mut Log, thread_index: u32) -> *mut atomic.Atomic(u32) {
    return &mut history.turns_waiting[u64.(thread_index) % TURN_WORDS];
};

/// Waits until another thread took the entry at `position`. False once every thread waits, so that none ever does.
const Log.turn_wait := fn(history: *mut Log, position: u64, seen: u32) -> b8 {
    let own := context.thread.index;
    let waiting := history.turn_waiting(own);
    // Counted before the word is looked at again, so that a thread that changes it after that sees the sleeper.
    _ = waiting.add(1, .sequential);
    defer {
        _ = waiting.subtract(1, .sequential);
    }
    with context.clock = history.clock {
        return thread.turn_wait(
            history.turn_word(own),
            seen,
            TURN_REPORT_NANOSECONDS,
            fn[history, position]() {
                let awaited := history.describe(position, context.temporary).or("");
                log.warn(
                    "the replay waits long for one thread",
                    .{ crossing = position, awaited, waits = context.thread.name },
                );
            },
        );
    }
};

/// Waits until the next entry is one of the calling thread's, whatever it is, and shows it. Nobody else takes that one.
const Log.turn_await := fn(history: *mut Log, name: String) -> Entry {
    loop limit none {
        history.acquire();
        let position := history.position;
        let seen := history.turn_word(context.thread.index).load(.acquire);
        let entry: ?Entry = if position < history.entries.items.count { .some(
            history.entries[position],
        ) } else { .none };
        history.release();
        if let .some(next) := entry and next.thread == context.thread.index {
            return next;
        }
        if not history.turn_wait(position, seen) {
            history.differ(position, name);
        }
    }
};

const Log.differ := fn(history: *Log, position: u64, name: String) -> noreturn {
    let own := context.thread.index;
    let told := history.describe(position, context.temporary).or("something else");
    let reason := if position >= history.entries.items.count {
        f"the recording is over at crossing {position}, and thread {own} asks for {name}"
    } else {
        f"diverged at crossing {position}: recorded was {told}, and thread {own} asks for {name}"
    };
    history.stop(reason);
};

// Values.

/// A type whose value means nothing in another run.
const is_dropped := fn(T: type) -> b8 {
    return T == live.Object or T == arena.Arena or meta.kind(T) is .function;
};

/// Puts values into bytes: a number in seven bits a byte, the lowest first, and bytes as they are.
const Writer := struct {
    out: u8[];
    log: *mut Log;
};

const Writer.word := fn(writer: *mut Writer, word: u64) {
    // The bytes of the number are made on the stack and go out with one append, which checks the size once.
    let mut encoded: u8[varint.VARINT_BYTES_MAX] = .{};
    let mut count: u64 = 0;
    let mut rest := word;
    while rest > SEVEN_BITS limit iterations varint.VARINT_BYTES_MAX {
        encoded[count] = convert.truncate(u8, rest & SEVEN_BITS) | MORE;
        count += 1;
        rest = rest >> 7;
    }
    encoded[count] = convert.truncate(u8, rest);
    count += 1;
    worlds.kept(writer.out.append(encoded[..count]));
};

const Writer.bytes := fn(writer: *mut Writer, bytes: Slice(*u8)) {
    writer.word(bytes.count);
    worlds.kept(writer.out.append(bytes));
};

/// Its first byte is the lowest, and a negative one is as short as the positive one beside it.
const Writer.integer := fn(writer: *mut Writer, value: $T) {
    if meta.size_of(T) > 8 {
        writer.word(convert.truncate(u64, value));
        writer.word(convert.truncate(u64, value >> 64));
    } else if T.minimum < 0 {
        writer.word(varint.signed_fold(s64.(value)));
    } else {
        writer.word(convert.truncate(u64, value));
    }
};

const Writer.value := fn(writer: *mut Writer, value: *$T) {
    if is_dropped(T) or T == void {
        return;
    }
    if T == meta.Any {
        writer.word(writer.log.opaque_index(value));
        return;
    }
    if T == String {
        writer.bytes(value.bytes());
        return;
    }
    if T == Slice(*u8) or T == Slice(*mut u8) {
        writer.bytes(*value);
        return;
    }
    if T == interprocess.Name or T == interprocess.Endpoint {
        writer.bytes(value.text().bytes());
        return;
    }
    if meta.generic(T) == list.DynamicArray {
        writer.value(&value.items);
        return;
    }
    if meta.generic(T) == Slice {
        writer.word(value.count);
        for index in 0 .. value.count {
            writer.value(&value[index]);
        }
        return;
    }
    switch meta.kind(T) {
        case .struct, .tuple: {
            unroll for field in meta.fields(T) {
                let part := meta.field_get(*value, field);
                writer.value(&part);
            }
        };
        case .union: {
            writer.word(convert.truncate(u64, meta.enum_value(meta.variant(*value))));
            unroll for variant in meta.variants(T) {
                if let .some(payload) := meta.variant_get(value, variant) {
                    writer.value(payload);
                }
            }
        };
        case .array: {
            let elements := (*value)[..];
            writer.value(&elements);
        };
        case .distinct: {
            let base := meta.part_types(T)[0].(*value);
            writer.value(&base);
        };
        case .pointer: { writer.value(*value); };
        case .enum: { writer.word(convert.truncate(u64, meta.enum_value(*value))); };
        case .boolean: { writer.word(if *value { 1 } else { 0 }); };
        case .float: { writer.word(convert.bits(convert.round_nearest(f64, *value))); };
        case .integer: { writer.integer(*value); };
        case _: { unimplemented("a value of this type in a table"); };
    }
};

/// What the call wrote through an argument: nothing through most.
const Writer.written := fn(_: *mut Writer, _: $T, _: *$R) {};

const Writer.written := fn(writer: *mut Writer, filled: Slice(*mut $T), result: *$R) {
    let shown := filled[..math.min(digests.said_count(result).or(filled.count), filled.count)];
    writer.value(&shown);
};

/// How many are ready says nothing of which.
const Writer.written := fn(writer: *mut Writer, watches: Slice(*mut net.Watch), _: *$R) {
    writer.value(&watches);
};

const Writer.written := fn(writer: *mut Writer, target: *mut $T, _: *$R) {
    writer.value(target);
};

const Writer.written := fn(_: *mut Writer, _: *mut arena.Arena, _: *$R) {};
const Writer.written := fn(_: *mut Writer, _: *mut processes.GpuMonitor, _: *$R) {};
const Writer.written := fn(_: *mut Writer, _: *mut thread.Start, _: *$R) {};

/// The log is locked. Two copies of a handle have one address in them.
const Log.opaque_index := fn(history: *mut Log, handle: *meta.Any) -> u64 {
    let address := if let .some(pointer) := handle.pointer { meta.address(pointer) } else { 0 };
    let ensured := worlds.kept(history.opaque_ids.ensure(address, history.opaques.items.count));
    if ensured.is_new {
        worlds.kept(history.opaques.push(address));
    }
    return *ensured.value;
};

/// Why a value cannot be read back.
const Broken := union {
    /// The offset in the file of what no recorder writes.
    damaged: u64;
    /// The bytes end within a value, which began before this offset.
    cut: u64;
    out_of_memory;
};

const Reader := struct {
    bytes: Slice(*u8);
    /// Where `bytes` begin in the file.
    start: u64 = 0;
    log: *mut Log;
    /// Where texts and slices of a result go.
    memory: *mut arena.Arena;
    position: u64 = 0;
};

const Reader.damaged := fn(reader: *Reader) -> Broken {
    return .damaged(reader.start + reader.position);
};

/// The value, where the file holds one.
const Reader.sound := fn(reader: *Reader, value: ?$T) -> Result(T, Broken) {
    return value.or_error(reader.damaged());
};

const Reader.word := fn(reader: *mut Reader) -> Result(u64, Broken) {
    let mut word: u64 = 0;
    for index in 0 .. varint.VARINT_BYTES_MAX {
        if reader.position >= reader.bytes.count {
            return .error(.cut(reader.start + reader.position));
        }
        let byte := reader.bytes[reader.position];
        let bits := u64.(byte) & SEVEN_BITS;
        if index == varint.VARINT_BYTES_MAX - 1 and bits > 1 {
            // More than 64 bits.
            return .error(reader.damaged());
        }
        reader.position += 1;
        word |= bits << (index * 7);
        if (byte & MORE) == 0 {
            return .value(word);
        }
    }
    return .error(reader.damaged());
};

/// A count that the bytes left can hold, so that a damaged file asks for no endless memory.
const Reader.count := fn(reader: *mut Reader) -> Result(u64, Broken) {
    let began := reader.position;
    let count := reader.word()!;
    if count > reader.bytes.count - reader.position {
        return .error(.cut(reader.start + began));
    }
    return .value(count);
};

/// Bytes where they stand.
const Reader.bytes_take := fn(reader: *mut Reader) -> Result(Slice(*u8), Broken) {
    let count := reader.count()!;
    let taken := reader.bytes[reader.position .. reader.position + count];
    reader.position += count;
    return .value(taken);
};

const Reader.text_take := fn(reader: *mut Reader) -> Result(String, Broken) {
    return text.from_utf8(reader.bytes_take()!).or_error(reader.damaged());
};

const Reader.integer := fn(reader: *mut Reader, T: type) -> Result(T, Broken) {
    if meta.size_of(T) > 8 {
        let low := u128.(reader.word()!);
        return .value(convert.truncate(T, (u128.(reader.word()!) << 64) | low));
    } else if T.minimum < 0 {
        return reader.sound(convert.checked(T, varint.signed_unfold(reader.word()!)));
    } else {
        return reader.sound(convert.checked(T, reader.word()!));
    }
};

const target_of := fn(P: type) -> type {
    return switch meta.kind(P) {
        case .pointer(pointer): { pointer.target };
        case _: { void };
    };
};

const Reader.value := fn(reader: *mut Reader, T: type) -> Result(T, Broken) {
    if is_dropped(T) {
        return .value(meta.default(T));
    }
    if T == void {
        return .value(.{});
    }
    if T == meta.Any {
        // Whoever holds it only hands it back.
        let place := reader.log.memory.push_uninitialized(u64, 1)!.start;
        *place = reader.word()!;
        return .value(meta.any(place));
    }
    if T == String {
        return .value(reader.text_take()!.copy(reader.memory)!);
    }
    if T == Slice(*u8) or T == Slice(*mut u8) {
        return .value(reader.memory.copy(reader.bytes_take()!)!);
    }
    // These hold a count that no clause of theirs keeps within their room.
    if T == interprocess.Name {
        return interprocess.Name.parse(reader.text_take()!).or_error(reader.damaged());
    }
    if T == interprocess.Endpoint {
        return reader.sound(interprocess.Endpoint.from(reader.text_take()!));
    }
    if T == char {
        return reader.sound(char.from(reader.integer(u32)!));
    }
    if meta.generic(T) == Slice {
        const Element := target_of(meta.argument_types(T)[0]);
        let count := reader.count()!;
        let elements := reader.memory.push_uninitialized(Element, count)!;
        for index in 0 .. count {
            elements[index] = reader.value(Element)!;
        }
        return .value(elements);
    }
    if meta.generic(T) == list.DynamicArray {
        let mut kept: T = .create(reader.memory);
        reader.into(&mut kept)!;
        return .value(kept);
    }
    switch meta.kind(T) {
        case .struct, .tuple: {
            const Made := made_of(T);
            let mut parts := meta.unwritten(Made);
            unroll for field in meta.fields(Made) {
                meta.field_set(&mut parts, field, reader.value(field.type)!);
            }
            return reader.sound(convert.checked(T, parts));
        };
        case .union: {
            const Made := made_of(T);
            let began := reader.damaged();
            let number := reader.word()!;
            unroll for variant in meta.variants(Made) {
                if variant_number(T, variant.name) == number {
                    let made := meta.variant_make(Made, variant, reader.value(variant.type)!);
                    return reader.sound(convert.checked(T, made));
                }
            }
            return .error(began);
        };
        case .array(array): {
            let began := reader.damaged();
            let count := reader.count()!;
            if count != array.count {
                return .error(began);
            }
            let mut value := meta.unwritten(T);
            for index in 0 .. count {
                value[index] = reader.value(array.element)!;
            }
            return .value(value);
        };
        case .distinct: { return reader.sound(convert.checked(T, reader.value(meta.part_types(T)[0])!)); };
        case .pointer(pointer): {
            let target := reader.memory.push_uninitialized(pointer.target, 1)!.start;
            *target = reader.value(pointer.target)!;
            return .value(target);
        };
        case .enum: {
            let began := reader.damaged();
            let written := reader.word()!;
            for named in meta.values(T) {
                if convert.truncate(u64, meta.enum_value(*named)) == written {
                    return .value(*named);
                }
            }
            return .error(began);
        };
        case .boolean: {
            let began := reader.damaged();
            return switch reader.word()! {
                case 0: { .value(false) };
                case 1: { .value(true) };
                case _: { .error(began) };
            };
        };
        case .float: { return .value(convert.round_nearest(T, convert.from_bits(f64, reader.word()!))); };
        case .integer: { return reader.integer(T); };
        case _: { unimplemented("a value of this type in a table"); };
    }
};

/// What a call answered, and what it wrote through its arguments. `may_exceed` says that the count it gives may be
/// larger than the room it had.
const Reader.answer := fn(reader: *mut Reader, R: type, arguments: *$A, may_exceed: b8) -> Result(R, Broken) {
    let result := reader.value(R)!;
    let said := digests.said_count(&result);
    unroll for field in meta.fields(A) {
        let argument := meta.field_get(*arguments, field);
        if let .some(room) := room_of(argument) and said.or(0) > room and not may_exceed {
            // The program would reach past its own bytes with it.
            return .error(reader.damaged());
        }
        reader.written_into(argument, said)!;
    }
    if reader.position != reader.bytes.count {
        return .error(reader.damaged());
    }
    return .value(result);
};

/// How many there can be, of what an argument gives or takes room for.
const room_of := fn(_: $T) -> ?u64 {
    return .none;
};

const room_of := fn(filled: Slice(*mut $T)) -> ?u64 {
    return .some(filled.count);
};

const room_of := fn(bytes: Slice(*u8)) -> ?u64 {
    return .some(bytes.count);
};

/// What the parts of a `T` are read into: a type without its clause where it has one, so that no `T` stands anywhere that
/// is none.
const made_of := fn(T: type) -> type {
    return if meta.clause(T).count > 0 and convert.has_parts(T) { convert.Parts(T) } else { T };
};

/// The number `meta.variant` gives a variant.
const variant_number := fn(T: type, name: String) -> u64 {
    for index in 0 .. meta.variants(T).count {
        if meta.variants(T)[index].name == name {
            return index;
        }
    }
    unreachable("the name is a variant's");
};

/// Reads over a value that stands already, so that its memory and its place in `context.live` stay its own.
const Reader.into := fn(reader: *mut Reader, target: *mut $T) -> Result(void, Broken) {
    if is_dropped(T) {
        return;
    }
    if meta.generic(T) == list.DynamicArray {
        const Element := meta.argument_types(T)[0];
        target.clear();
        for _ in 0 .. reader.count()! {
            target.push(reader.value(Element)!)!;
        }
        return;
    }
    switch meta.kind(T) {
        case .struct: {
            if meta.generic(T) == Slice {
                *target = reader.value(T)!;
                return;
            }
            const Made := made_of(T);
            let mut parts := meta.unwritten(Made);
            unroll for (index, field) in meta.fields(Made) |> iter.enumerate() {
                let mut part := meta.field_get(*target, meta.fields(T)[index]);
                reader.into(&mut part)!;
                meta.field_set(&mut parts, field, part);
            }
            *target = reader.sound(convert.checked(T, parts))!;
        };
        case _: { *target = reader.value(T)!; };
    }
};

/// `Writer.written` back again, `said` being how much the result says there is.
const Reader.written_into := fn(_: *mut Reader, _: $T, _: ?u64) -> Result(void, Broken) {};

const Reader.written_into := fn(reader: *mut Reader, filled: Slice(*mut $T), said: ?u64) -> Result(void, Broken) {
    let began := reader.damaged();
    let given := reader.value(Slice(*T))!;
    if given.count != math.min(said.or(filled.count), filled.count) {
        return .error(began);
    }
    storage.copy(filled[..given.count], given);
};

const Reader.written_into := fn(reader: *mut Reader, watches: Slice(*mut net.Watch), _: ?u64) -> Result(void, Broken) {
    let began := reader.damaged();
    let given := reader.value(Slice(*net.Watch))!;
    if given.count != watches.count {
        return .error(began);
    }
    storage.copy(watches, given);
};

const Reader.written_into := fn(reader: *mut Reader, target: *mut $T, _: ?u64) -> Result(void, Broken) {
    return reader.into(target);
};

const Reader.written_into := fn(_: *mut Reader, _: *mut arena.Arena, _: ?u64) -> Result(void, Broken) {};
const Reader.written_into := fn(_: *mut Reader, _: *mut processes.GpuMonitor, _: ?u64) -> Result(void, Broken) {};
const Reader.written_into := fn(_: *mut Reader, _: *mut thread.Start, _: ?u64) -> Result(void, Broken) {};

/// One entry of the file, and the name of its operation where that is new.
const Reader.entry := fn(reader: *mut Reader) -> Result((Entry, String), Broken) {
    let operation := reader.integer(u32)!;
    let by := reader.integer(u32)!;
    let asked := reader.integer(u64)!;
    let written := reader.bytes_take()!;
    let offset := reader.start + reader.position - written.count;
    let name := reader.text_take()!;
    return .value((.{ operation, thread = by, arguments = asked, written, offset }, name));
};

// A recording of the whole program.

/// What a recording begins with.
const Header := struct {
    build_id: String;
    arguments: Slice(*String);
    /// The seeded generator as it stood when the recording began.
    random: random.State;
    /// The clocks then, and `clock.Table.started`: a replay runs in another boot.
    started: time.Duration;
    monotonic: time.Duration;
    now: time.Instant;
};

pub const RecordError := union {
    unwritable: file.Error;
    /// This context is recorded or replayed already.
    is_running;
    out_of_memory;
};

pub const ReplayError := union {
    unreadable: file.Error;
    not_a_recording;
    /// The offset of the first bytes that are no entry.
    damaged: u64;
    /// Another build made it, whose crossings are others.
    other_build: OtherBuild;
    is_running;
    out_of_memory;
};

pub const OtherBuild := struct {
    recorded: String;
    running: String;
};

/// The system's table of every effect, which a recording or a replay stands in front of.
const Tables := struct {
    files: file.Table;
    network: net.Network;
    clock: clocks.Table;
    entropy: entropies.Table;
    processes: processes.Table;
    platform: platforms.Table;
    input: terminals.Input;
    output: terminals.Output;
    threads: thread.Table;
};

/// Records every effect of the program from here to its end into the file at `path`. Called while the program has one
/// thread, since nothing tells a replay when another one came in. The variables of the environment are not kept, since
/// they may hold secrets, but what it reads may be one too: only the user may open the file, and a file system that
/// cannot see to that is refused. A file that stood there is replaced.
pub const record_start := fn(path: String) -> Result(void, RecordError) {
    if log_current() is .some(_) {
        return .error(.is_running);
    }
    let history := log_create().or_error(.out_of_memory)!;
    let mut out := file_create(path).map_error(fn(failure) RecordError.unwritable(failure))!;
    defer(.error) out.close();
    out.write(MAGIC.bytes()).map_error(fn(failure) RecordError.unwritable(failure))!;
    let header: Header = .{
        build_id = crash.build_id(history.memory).or_error(.out_of_memory)!,
        arguments = context.environment.arguments,
        random = context.random.state(),
        started = context.clock.started,
        monotonic = context.clock.monotonic(),
        now = context.clock.now(),
    };
    log.warn("everything the program reads is written into a recording, passwords and keys too", .{ path });
    let mut writer: Writer = .{ out = history.buffer, log = history };
    writer.value(&header);
    part_write(&mut out, writer.out.items).map_error(fn(failure) RecordError.unwritable(failure))!;
    writer.out.clear();
    history.buffer = writer.out;
    history.path = .some(path.copy(history.memory).or_error(.out_of_memory)!);
    // The recorded exit is its last entry, so it stays open until the program is gone, which is no leak.
    _ = context.live.close(out.object);
    out.object = .{};
    history.out = .some(out);
    if innermost(context.processes).state is .none {
        context.crashing.status_keep = .some(status_keep);
    }
    tables_put(history, fn(inner, history) record(inner, history).table);
};

/// A new file that is private from its first byte on: one that stood there may be open to others or in somebody's hands.
const file_create := fn(path: String) -> Result(file.File, file.Error) {
    if let .value(there) := file.information(path) and there.kind == .file {
        file.remove(path)!;
    }
    let mut out := file.File.open(path, .{ access = .write, is_new = true, permissions = PERMISSIONS })!;
    defer(.error) {
        out.close();
        _ = file.remove(path);
    }
    let made := out.information()!;
    if not made.is_owned or (made.permissions & PERMISSIONS_OTHERS) != 0 {
        let cause := "a recording may hold passwords and keys, and this file system lets others read it";
        return .error(.failed(.{ path, operation = .open, code = code.DENIED, cause }));
    }
    return out;
};

/// Puts a recording of this very build under every effect of the program, from here to its end. What it prints and logs
/// is shown, and nothing else of what it does reaches the system: what it logs or traces into a file is lost. One that
/// crashed crashes again, tells the same on standard error and ends with the same status, but writes no report file, runs
/// no crash handler of its own and does not start again. A replay that differs from its recording, or cannot read it,
/// ends with status 101 and one line that says which. Called before the program opens a terminal.
pub const replay_start := fn(path: String) -> Result(void, ReplayError) {
    if log_current() is .some(_) {
        return .error(.is_running);
    }
    let recording := log_create().or_error(.out_of_memory)!;
    let bytes := file.read_all(path, recording.memory).map_error(fn(failure) ReplayError.unreadable(failure))!;
    if not text.starts_with(bytes, MAGIC.bytes()) {
        return .error(.not_a_recording);
    }
    let header := part_read(bytes, MAGIC.count).map_error(replay_error)!;
    let mut from := MAGIC.count + PART_HEAD_BYTES;
    let mut reader: Reader = .{ bytes = header, start = from, log = recording, memory = recording.memory };
    let recorded_by := reader.value(String).map_error(replay_error)!;
    let running := crash.build_id(recording.memory).or_error(.out_of_memory)!;
    // Before anything else is read, since only this build is known to have written it in this form.
    if recorded_by != running {
        return .error(.other_build(.{ recorded = recorded_by, running }));
    }
    let arguments := reader.value(Slice(*String)).map_error(replay_error)!;
    let state := reader.value(random.State).map_error(replay_error)!;
    let started := reader.value(time.Duration).map_error(replay_error)!;
    recording.monotonic = reader.value(time.Duration).map_error(replay_error)!;
    recording.now = reader.value(time.Instant).map_error(replay_error)!;
    if started.nanoseconds() < 0 or recording.monotonic < started or reader.position != header.count {
        return .error(replay_error(reader.damaged()));
    }
    recording.path = .some(path.copy(recording.memory).or_error(.out_of_memory)!);

    from += header.count;
    while from < bytes.count limit none {
        let part := switch part_read(bytes, from) {
            case .value(read): { read };
            case .error(.cut(offset)): {
                log.warn(
                    "the end of the recording is missing or was not written whole",
                    .{ path, offset, crossings = recording.entries.items.count },
                );
                break;
            };
            case .error(broken): { return .error(replay_error(broken)); };
        };
        reader.bytes = part;
        reader.start = from + PART_HEAD_BYTES;
        reader.position = 0;
        while reader.position < part.count limit none {
            let began := reader.damaged();
            let (entry, name) := reader.entry().map_error(replay_error)!;
            if name.count > 0 {
                recording.operations.push(name).or_error(.out_of_memory)!;
            }
            if entry.operation >= recording.operations.items.count {
                return .error(replay_error(began));
            }
            recording.entries.push(entry).or_error(.out_of_memory)!;
        }
        from = reader.start + part.count;
    }
    // Last of what may fail, so that a program which goes on without the replay has its own numbers.
    if context.random.restore(state) is .error(_) {
        return .error(.damaged(MAGIC.count));
    }
    log.info("replaying", .{ path, arguments, crossings = recording.entries.items.count });
    recording.mode = .replays;
    if innermost(context.processes).state is .none {
        let crashing := context.crashing;
        let last := math.subtract_saturate(recording.entries.items.count, 1);
        if recording.entries.items.count > 0 and recording.operations[recording.entries[last].operation] == CRASHED {
            crashing.status = convert.truncate(u8, recording.entries[last].arguments);
        }
        crashing.is_replayed.store(true, .release);
    }
    tables_put(recording, fn(inner, history) replay_crossings(history, inner).table);
    context.clock.started = started;
};

const replay_error := fn(broken: Broken) -> ReplayError {
    return switch broken {
        case .damaged(offset), .cut(offset): { .damaged(offset) };
        case .out_of_memory: { .out_of_memory };
    };
};

const log_create := fn() -> Result(*mut Log, arena.OutOfMemory) {
    let memory := context.allocator.push_uninitialized(arena.Arena, 1)!.start;
    *memory = arena.Arena.create_unlisted(.{ name = "recording", capacity_bytes = CAPACITY_BYTES })!;
    let history := memory.push_uninitialized(Log, 1)!.start;
    *history = Log.create(memory);
    return history;
};

/// Puts a table made of each of the context's in front of it, for the rest of the program.
const tables_put := fn(history: *mut Log, $make: fn(inner: *mut $T, history: *mut Log) -> T) {
    let tables := worlds.kept(history.memory.push_uninitialized(Tables, 1)).start;
    // First, since a thread that waits for its turn asks the real clock how long.
    let clock := context.clock;
    context.clock = table_put(clock, &mut tables.clock, history, make);
    history.clock = if meta.same(context.clock, clock) { &mut tables.clock } else { clock };
    context.output = table_put(context.output, &mut tables.output, history, make);
    context.files = table_put(context.files, &mut tables.files, history, make);
    context.network = table_put(context.network, &mut tables.network, history, make);
    context.entropy = table_put(context.entropy, &mut tables.entropy, history, make);
    context.processes = table_put(context.processes, &mut tables.processes, history, make);
    context.platform = table_put(context.platform, &mut tables.platform, history, make);
    context.input = table_put(context.input, &mut tables.input, history, make);
    context.threads = table_put(context.threads, &mut tables.threads, history, make);
    context.recording.log = .some(history);
};

const innermost := fn(outermost: *mut $T) -> *mut T {
    let mut table := outermost;
    while let .some(inner) := table.inner limit none {
        table = inner;
    }
    return table;
};

/// The table for the context. The system's own one moves to `moved`, and the new one stands in its place, where a thread
/// that runs already, an open terminal, a wrapping table and what follows the `with` around this call find it. A
/// simulated one stays, since other programs have it too.
const table_put := fn(
    outermost: *mut $T,
    moved: *mut T,
    history: *mut Log,
    $make: fn(inner: *mut T, history: *mut Log) -> T,
) -> *mut T {
    let place := innermost(outermost);
    let is_shared := place.state is .some(_);
    *moved = if is_shared { make(outermost, history) } else { *place };
    if T == terminals.Output {
        // The screen that is open stays with the table it was opened on, which clears it at its close.
        moved.screen = .none;
        moved.is_held.store(false, .release);
    }
    if is_shared {
        return moved;
    }
    if T == thread.Table {
        let mut next: ?*mut T = .some(outermost);
        while let .some(table) := next limit none {
            table.follows_locks = true;
            next = table.inner;
        }
    }
    let made := make(moved, history);
    // Before the functions, which read them.
    place.state = made.state;
    place.inner = made.inner;
    unroll for field in meta.fields(T) {
        if meta.kind(field.type) is .function {
            meta.field_set(place, field, meta.field_get(made, field));
        }
    }
    return outermost;
};

/// The log of the program, on any of its threads: a new one gets the tables of its parent and no other field of its own.
pub const log_current := fn() -> ?*mut Log {
    let mut next: ?*mut platforms.Table = .some(context.platform);
    while let .some(table) := next limit none {
        if let .some(state) := table.state and let .some(link) := meta.cast_mut(Link(platforms.Table), state) {
            return .some(link.log);
        }
        next = table.inner;
    }
    return .none;
};

/// For a transport that opens its own sockets, before each request: whether it may send it. A recording does not hold
/// the answer, so a replay may not.
pub const http_allowed := fn() -> b8 {
    let .some(history) := log_current() else {
        return true;
    };
    if not history.is_http_told.exchange(true, .acquire_release) {
        log.warn("http is not recorded, so a replay refuses every request and goes another way from here");
    }
    return history.mode == .records;
};

/// A program that trapped is the one whose recording is wanted.
#crash.Observer
pub const recording_save := fn(_: *meta.Trap) {
    crashed_save(.none);
};

/// Keeps the status that a program which crashed ends with, right before it does.
const status_keep := fn(status: u8) {
    crashed_save(.some(status));
};

const crashed_save := fn(status: ?u8) {
    let .some(history) := log_current() else {
        return;
    };
    if history.mode == .replays or history.out is .none {
        return;
    }
    with context.recording.is_inside = true {
        // It trapped within an entry, which then is no whole one and stays out. The lock is given back, so that a
        // thread that is writing a part can finish, and the loop below takes it again.
        let is_inside_entry := history.holder.load(.relaxed) == context.thread.index + 1;
        if is_inside_entry {
            history.release();
        }
        for _ in 0 .. CRASH_YIELDS_MAX {
            if history.lock.acquire_now() {
                if history.is_writing {
                    // The part that another thread writes comes before what is left.
                    history.lock.release();
                    thread.yield();
                    continue;
                }
                if let .some(number) := status and not is_inside_entry {
                    history.push(CRASHED, number, .{});
                }
                history.write_out();
                history.lock.release();
                return;
            }
            thread.yield();
        }
        log.error("the end of the recording is missing", .{ path = history.path.or("") });
    }
};
