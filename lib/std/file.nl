//! Files and directories, R-224. Every call crosses `context.files`, so a simulation can stand in for the disk. A path in
//! an error is the caller's own text, not a copy.
//!
//! Each open file and each walk stands in `context.live` with the place that opened it and its numbers. Every operation
//! is a span of its name, `file.read`, counts into the metrics `file.calls`, `file.errors`, `file.interrupted`,
//! `file.bytes_read`, `file.bytes_written` and `file.wait_nanoseconds`, and logs its failure with path and cause.
//!
//! An open file adds up its calls and bytes itself and gives them to `context.live` and the metrics every
//! `FILE_PUBLISH_CALLS` calls, at a failure and at `close`: what `context.live` shows of an open file lags by fewer
//! than that many calls and is exact once it is closed. `file.wait_nanoseconds` records every wait.
//!
//! ```nya
//! let source := file.read_all("notes.txt", memory)!;
//! file.write("copy.txt", source)!;
//! ```
scope file;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const build := scope "std/build";
const code := scope "std/os/code";
const convert := scope "std/convert";
const hash := scope "std/hash";
const linux := scope "std/os/linux/file";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const paths := scope "std/path";
const slice := scope "std/slice";
const storage := scope "std/memory";
const text := scope "std/text";
const time := scope "std/time";
const windows := scope "std/os/windows/file";
const windows_code := scope "std/os/windows/code";

/// How deep `walk`, `copy_tree` and `remove_tree` go before they fail, since a mount can hold itself.
pub const TREE_DEPTH_MAX: u32 = 256;

/// Names a replacement or a temporary directory tries before it gives up. None is taken but by the rarest chance.
const NAME_ATTEMPTS_MAX: u32 = 1024;

/// What the name of a replacement has behind the target's: `.`, the digits of `name_draw` and this.
/// Short, since a file system bounds the whole name.
const REPLACEMENT_ENDING := ".nya~";
const NAME_DIGITS: u64 = 10;
const REPLACEMENT_SUFFIX_BYTES: u64 = 1 + NAME_DIGITS + REPLACEMENT_ENDING.count;

/// The byte of a replacement that its writer holds locked, so that others know it from one a crash left. It lies past
/// the end of any file and apart from what `lock` takes, since the target has it for a moment after the rename.
const REPLACEMENT_LOCK: ByteRange = .{ start = 0x7FFFFFFFFFFFFFFD, count = 1 };

/// How many directories and targets are remembered as free of leftovers, in pairs of places: a key has the two places
/// `place` and `place ^ 1`, so two keys that share one do not push each other out. Even, so that a pair is whole.
const SETTLED_MAX: u64 = 256;

/// The first buffer for a file that does not say how long it is, as a pipe or one of `/proc`.
const UNKNOWN_BYTES_FIRST: u64 = 4096;

/// The buffer of a copy that the system does not make itself, taken from `context.temporary` and not filled first.
const COPY_BYTES: u64 = 262144;

/// What one `copy_range` asks for. A file system may take less, and the call ends at the end of the source.
const COPY_RANGE_BYTES: u64 = 1073741824;

/// How many calls of an open file are added up before they go to `context.live` and the metrics.
const FILE_PUBLISH_CALLS: u64 = 64;

/// How many directories without permissions are told of once each; one past them is told of each time.
const UNGUARDED_MAX: u64 = 32;

const NANOSECONDS_PER_SECOND: s64 = 1000000000;

/// Where Windows keeps the lock on a whole file: one byte past any end, since the system keeps everyone from reading and
/// writing the bytes it locks.
const WINDOWS_LOCK: ByteRange = .{ start = 0x7FFFFFFFFFFFFFFE, count = 1 };

const PERMISSIONS_FILE: u16 = 0o644;
const PERMISSIONS_FILE_PRIVATE: u16 = 0o600;
const PERMISSIONS_DIRECTORY: u16 = 0o755;
const PERMISSIONS_DIRECTORY_PRIVATE: u16 = 0o700;
const PERMISSIONS_WRITE_OTHERS: u16 = 0o022;
const PERMISSIONS_READ_OTHERS: u16 = 0o044;
const PERMISSIONS_ENTER_OTHERS: u16 = 0o011;
const PERMISSIONS_OTHERS: u16 = 0o077;
const PERMISSIONS_WRITE_OWNER: u16 = 0o200;
const PERMISSIONS_WRITE: u16 = 0o222;

// Errors.

pub const Operation := enum u8 {
    open;
    close;
    read;
    write;
    seek;
    truncate;
    lock;
    flush;
    information;
    permissions_set;
    owner_set;
    modified_set;
    absolute;
    rename;
    remove;
    link_read;
    link_create;
    directory_create;
    list;
};

/// The path names nothing, or runs through something that is no directory.
pub const NotFound := struct {
    path: String;
    operation: Operation;
    code: s32;
};

pub const NotFound.exit_code: u8 = 66;

pub const NotFound.reason := fn(missing: *NotFound) -> String {
    return code.reason(missing.code);
};

pub const Failure := struct {
    path: String;
    operation: Operation;
    /// The system's own number for the reason, or the nearest one where this module refused by itself.
    code: s32;
    /// Why this module refused by itself, empty where the system did.
    cause: String = "";
};

pub const Failure.exit_code: u8 = 74;

pub const Failure.reason := fn(refusal: *Failure) -> String {
    return if refusal.cause.count > 0 { refusal.cause } else { code.reason(refusal.code) };
};

/// Whether the disk had no room or the user's quota was spent.
pub const Failure.is_full := fn(refusal: *Failure) -> b8 {
    return code.is_full(refusal.code);
};

pub const Error := union {
    not_found: NotFound;
    failed: Failure;
};

pub const Error.reason := fn(refusal: *Error) -> String {
    return switch refusal {
        case .not_found(missing): { missing.reason() };
        case .failed(failed): { failed.reason() };
    };
};

/// A name that is not UTF-8, which no `String` can hold.
pub const NotUtf8 := struct {
    bytes: Slice(*u8);
};

pub const NotUtf8.exit_code: u8 = 65;

pub const TreeError := union {
    not_found: NotFound;
    failed: Failure;
    not_utf8: NotUtf8;
};

const failure := fn(path: String, operation: Operation, number: s32) -> Error {
    if code.is_missing(number) {
        return .not_found(.{ path, operation, code = number });
    }
    return .failed(.{ path, operation, code = number });
};

/// `result` of the system as this module's.
const answer := fn(result: Result($T, code.Refused), path: String, operation: Operation) -> Result(T, Error) {
    return switch result {
        case .value(value): { .value(value) };
        case .error(.refused(number)): { .error(failure(path, operation, number)) };
    };
};

/// `result` of a push as this module's.
const pushed := fn(result: Result($T, arena.OutOfMemory), path: String, operation: Operation) -> Result(T, Error) {
    return switch result {
        case .value(value): { .value(value) };
        case .error(.out_of_memory): { .error(failure(path, operation, code.NO_MEMORY)) };
    };
};

/// `result` naming `path` in place of the path the call was made with.
const named := fn(result: Result($T, Error), path: String) -> Result(T, Error) {
    return switch result {
        case .value(value): { .value(value) };
        case .error(.not_found(reason)): { .error(failure(path, reason.operation, reason.code)) };
        case .error(.failed(reason)): {
            .error(.failed(.{ path, operation = reason.operation, code = reason.code, cause = reason.cause }))
        };
    };
};

/// Whether the name was there already.
const is_taken := fn(result: *Result($T, Error)) -> b8 {
    return switch result {
        case .error(.failed(reason)): { code.is_taken(reason.code) };
        case _: { false };
    };
};

// What the module shows.

const FILE: live.Kind = .{
    name = "file",
    numbers = .{
        .{ name = "read", unit = .bytes },
        .{ name = "written", unit = .bytes },
        .{ name = "calls" },
        .{ name = "waited", unit = .nanoseconds },
    },
    states = .{ "idle", "reading", "writing", "flushing", "waiting for its lock", "in a call" },
};
const FILE_READ: u64 = 0;
const FILE_WRITTEN: u64 = 1;
const FILE_CALLS: u64 = 2;
const FILE_WAITED: u64 = 3;
const FILE_IDLE: u64 = 0;
const FILE_READING: u64 = 1;
const FILE_WRITING: u64 = 2;
const FILE_FLUSHING: u64 = 3;
const FILE_LOCKING: u64 = 4;
const FILE_CALLED: u64 = 5;

const WALK: live.Kind = .{ name = "directory walk", numbers = .{ .{ name = "entries" }, .{ name = "depth" } } };
const WALK_ENTRIES: u64 = 0;
const WALK_DEPTH: u64 = 1;

/// One call of `context.files` under way.
const Call := struct {
    operation: Operation;
    path: String;
    object: live.Object;
    started: time.Duration;
};

const call_begin := fn(operation: Operation, path: String, object: live.Object = .{}) -> Call {
    context.live.state_set(
        object,
        switch operation {
            case .read: { FILE_READING };
            case .write: { FILE_WRITING };
            case .flush: { FILE_FLUSHING };
            case .lock: { FILE_LOCKING };
            case _: { FILE_CALLED };
        },
    );
    return .{ operation, path, object, started = context.clock.elapsed() };
};

/// Records the call and hands its result on.
const Call.end := fn(call: Call, result: Result($T, Error)) -> Result(T, Error) {
    let waited := context.clock.elapsed() - call.started;
    log.count("file.calls", 1);
    log.histogram("file.wait_nanoseconds", waited.nanoseconds());
    context.live.state_set(call.object, FILE_IDLE);
    context.live.add(call.object, FILE_CALLS);
    context.live.add(call.object, FILE_WAITED, convert.saturate(u64, waited.nanoseconds()));
    call.result_tell(&result, waited);
    return result;
};

/// Records a call of `file`, one of the many of a loop that reads or writes, and hands its result on. What it adds to
/// the file's numbers waits in the file until `File.publish`, which runs every `FILE_PUBLISH_CALLS` calls, at a failure
/// and at `close`: the live numbers of an open file lag by fewer calls than that and are exact once it is closed. The
/// wait of every call is recorded.
const File.call_end := fn(file: *mut File, call: Call, result: Result($T, Error)) -> Result(T, Error) {
    let waited := context.clock.elapsed() - call.started;
    context.live.state_set(call.object, FILE_IDLE);
    file.unpublished.calls += 1;
    file.unpublished.waited_nanoseconds += convert.saturate(u64, waited.nanoseconds());
    log.histogram("file.wait_nanoseconds", waited.nanoseconds());
    // Before a failure is logged, which shows the file with its numbers.
    if result is .error(_) or file.unpublished.calls >= FILE_PUBLISH_CALLS {
        file.publish();
    }
    call.result_tell(&result, waited);
    return result;
};

/// Gives `context.live` and the metrics what the file's calls added up to since the last time. `close` does it too, so
/// nothing is lost.
const File.publish := fn(file: *mut File) {
    let pending := file.unpublished;
    file.unpublished = .{};
    if pending.calls == 0 {
        return;
    }
    log.count("file.calls", pending.calls);
    context.live.add(file.object, FILE_CALLS, pending.calls);
    context.live.add(file.object, FILE_WAITED, pending.waited_nanoseconds);
    if pending.bytes_read > 0 {
        log.count("file.bytes_read", pending.bytes_read);
        context.live.add(file.object, FILE_READ, pending.bytes_read);
    }
    if pending.bytes_written > 0 {
        log.count("file.bytes_written", pending.bytes_written);
        context.live.add(file.object, FILE_WRITTEN, pending.bytes_written);
    }
};

/// What came of a call: nothing to tell, an ordinary question, an interruption, or a failure to log.
const Call.result_tell := fn(call: Call, result: *Result($T, Error), waited: time.Duration) {
    switch result {
        case .value(_): {};
        case .error(.not_found(missing)): {
            // Whether a path is there is an ordinary question.
            log.count("file.errors", 1);
            log.debug("file not found", .{ operation = call.operation, path = call.path, code = missing.code });
        };
        case .error(.failed(refusal)): {
            call.refused(refusal, waited);
        };
    }
};

const Call.refused := fn(call: Call, refusal: *Failure, waited: time.Duration) {
    if code.is_interrupted(refusal.code) {
        log.count("file.interrupted", 1);
        return;
    }
    if code.is_taken(refusal.code) {
        log.debug("file already there", .{ operation = call.operation, path = call.path });
        return;
    }
    log.count("file.errors", 1);
    context.live.failed(call.object, refusal.reason());
    log.warn(
        "file call failed",
        .{
            operation = call.operation,
            path = call.path,
            reason = refusal.reason(),
            code = refusal.code,
            waited,
            // The open file with the place that opened it and its numbers.
            file = context.live.read(call.object),
        },
    );
};

/// Bytes that went through `file`, for its numbers and the metrics once they are published.
const File.moved := fn(file: *mut File, number: u64, count: u64) {
    if number == FILE_READ {
        file.unpublished.bytes_read += count;
    } else {
        file.unpublished.bytes_written += count;
    }
};

// The effect table.

pub const Access := enum u8 {
    read;
    write;
    read_write;
};

pub const OpenOptions := struct {
    access: Access = .read;
    /// Makes the file when it is missing.
    creates: b8 = false;
    /// Makes the file and fails when it is there already.
    is_new: b8 = false;
    /// Empties the file.
    truncates: b8 = false;
    /// Each write lands at the end, wherever that is by then.
    appends: b8 = false;
    /// Of a file it makes, less what the process masks.
    permissions: u16 = PERMISSIONS_FILE;
};

pub const Origin := enum u8 {
    start;
    current;
    end;
};

/// Bytes of a file that `range_lock` takes. They may lie past its end.
pub const ByteRange := struct {
    start: u64;
    count: u64;
};

pub const Sharing := enum u8 {
    /// Any number of others may hold a part of the range shared too.
    shared;
    exclusive;
};

/// What `std/file` asks of a system, one function an operation. `read` and `write` may do less than asked, and a call a
/// signal cut short fails with the system's number for it; the functions of this module go on from there.
@synchronizes
pub const Table := struct {
    open: fn(table: *mut Table, path: String, options: OpenOptions) -> Result(File, Error);
    /// The file is closed whatever the answer is.
    close: fn(table: *mut Table, file: *mut File) -> Result(void, Error);
    read: fn(table: *mut Table, file: *mut File, into: Slice(*mut u8)) -> Result(u64, Error);
    write: fn(table: *mut Table, file: *mut File, bytes: Slice(*u8)) -> Result(u64, Error);
    read_at: fn(table: *mut Table, file: *mut File, into: Slice(*mut u8), offset: u64) -> Result(u64, Error);
    write_at: fn(table: *mut Table, file: *mut File, bytes: Slice(*u8), offset: u64) -> Result(u64, Error);
    seek: fn(table: *mut Table, file: *mut File, offset: s64, origin: Origin) -> Result(u64, Error);
    truncate: fn(table: *mut Table, file: *mut File, size_bytes: u64) -> Result(void, Error);
    /// Whether the lock is held now, always so when `waits` is set.
    lock: fn(table: *mut Table, file: *mut File, waits: b8) -> Result(b8, Error);
    unlock: fn(table: *mut Table, file: *mut File) -> Result(void, Error);
    /// As `lock` for a part of the file.
    range_lock: fn(
        table: *mut Table,
        file: *mut File,
        range: ByteRange,
        sharing: Sharing,
        waits: b8,
    ) -> Result(b8, Error);
    range_unlock: fn(table: *mut Table, file: *mut File, range: ByteRange) -> Result(void, Error);
    flush: fn(table: *mut Table, file: *mut File) -> Result(void, Error);
    file_information: fn(table: *mut Table, file: *mut File) -> Result(Information, Error);
    file_permissions_set: fn(table: *mut Table, file: *mut File, permissions: u16) -> Result(void, Error);
    file_owner_set: fn(table: *mut Table, file: *mut File, owner: Owner) -> Result(void, Error);
    information: fn(table: *mut Table, path: String, options: InformationOptions) -> Result(Information, Error);
    permissions_set: fn(table: *mut Table, path: String, permissions: u16) -> Result(void, Error);
    modified_set: fn(table: *mut Table, path: String, modified: time.Instant) -> Result(void, Error);
    absolute: fn(table: *mut Table, path: String, memory: *mut arena.Arena) -> Result(String, Error);
    rename: fn(table: *mut Table, source: String, destination: String) -> Result(void, Error);
    remove: fn(table: *mut Table, path: String) -> Result(void, Error);
    remove_tree: fn(table: *mut Table, path: String) -> Result(void, Error);
    link_read: fn(table: *mut Table, path: String, memory: *mut arena.Arena) -> Result(String, Error);
    link_create: fn(table: *mut Table, path: String, target: String) -> Result(void, Error);
    directory_create: fn(table: *mut Table, path: String, permissions: u16) -> Result(void, Error);
    directory_flush: fn(table: *mut Table, path: String) -> Result(void, Error);
    /// The names in a directory but `.` and `..`, in no order, as the bytes the system keeps.
    list: fn(table: *mut Table, path: String, memory: *mut arena.Arena) -> Result(Slice(*Slice(*u8)), Error);
    /// The hashes of the private directories whose file system keeps no permissions, 0 for a free place, so that each is
    /// told of once. Those of the innermost table count.
    unguarded: atomic.Atomic(u64)[UNGUARDED_MAX] = .{};
    /// The hashes of the directories in which this program found no replacement that a crash had left or may yet leave,
    /// and of the targets it found none of, each at one of the two places its hash gives, so that not every write lists
    /// its directory. Those of the innermost table count.
    settled: atomic.Atomic(u64)[SETTLED_MAX] = .{};
    /// As `list`, with what the system knows of each name's kind without asking for it, as the directory record of Linux
    /// holds one. `.none` where the system does not, and a walk then asks `information` of each name.
    list_kinds: ?fn(table: *mut Table, path: String, memory: *mut arena.Arena) -> Result(Slice(*Listed), Error) = .none;
    /// Copies up to `count` bytes from where `source` stands to where `target` stands without them passing through the
    /// program, and moves both. It gives how many, 0 at the end of `source`, and `.none` where the system cannot copy so,
    /// as between two file systems; the copy then goes through a buffer. `.none` for a table that has no such call.
    copy_range: ?fn(table: *mut Table, target: *mut File, source: *mut File, count: u64) -> Result(?u64, Error) = .none;
    /// The table this one wraps.
    inner: ?*mut Table = .none;
    /// What a table that stands in for the system's keeps, as a simulated one of `std/sim`.
    state: ?meta.Any = .none;
};

/// Forgets what the table keeps of the program's run, for a simulated program that starts again.
pub const Table.restarted := fn(table: *mut Table) {
    for index in 0 .. UNGUARDED_MAX {
        table.unguarded[index].store(0, .relaxed);
    }
    for index in 0 .. SETTLED_MAX {
        table.settled[index].store(0, .relaxed);
    }
};

/// The table of the machine the program runs on, which a program starts with in `context.files`.
pub const system := fn() -> Table {
    return switch build.target.os {
        case .linux, .android: {
            .{
                open = linux_open,
                close = linux_close,
                read = linux_read,
                write = linux_write,
                read_at = linux_read_at,
                write_at = linux_write_at,
                seek = linux_seek,
                truncate = linux_truncate,
                lock = linux_lock,
                unlock = linux_unlock,
                range_lock = linux_range_lock,
                range_unlock = linux_range_unlock,
                flush = linux_flush,
                file_information = linux_file_information,
                file_permissions_set = linux_file_permissions_set,
                file_owner_set = linux_file_owner_set,
                information = linux_information,
                permissions_set = linux_permissions_set,
                modified_set = linux_modified_set,
                absolute = linux_absolute,
                rename = linux_rename,
                remove = linux_remove,
                remove_tree = linux_remove_tree,
                link_read = linux_link_read,
                link_create = linux_link_create,
                directory_create = linux_directory_create,
                directory_flush = linux_directory_flush,
                list = linux_list,
                list_kinds = .some(linux_list_kinds),
                copy_range = .some(linux_copy_range),
            }
        };
        case .windows: {
            .{
                open = windows_open,
                close = windows_close,
                read = windows_read,
                write = windows_write,
                read_at = windows_read_at,
                write_at = windows_write_at,
                seek = windows_seek,
                truncate = windows_truncate,
                lock = windows_lock,
                unlock = windows_unlock,
                range_lock = windows_range_lock,
                range_unlock = windows_range_unlock,
                flush = windows_flush,
                file_information = windows_file_information,
                file_permissions_set = windows_file_permissions_set,
                file_owner_set = windows_file_owner_set,
                information = windows_information,
                permissions_set = windows_permissions_set,
                modified_set = windows_modified_set,
                absolute = windows_absolute,
                rename = windows_rename,
                remove = windows_remove,
                remove_tree = windows_remove_tree,
                link_read = windows_link_read,
                link_create = windows_link_create,
                directory_create = windows_directory_create,
                directory_flush = windows_directory_flush,
                list = windows_list,
            }
        };
        case .none, .web: { unimplemented("this target has no file table") };
    };
};

/// Whether a signal cut the call short, which asks for nothing but the same call again.
const is_interrupted := fn(result: *Result($T, Error)) -> b8 {
    return switch result {
        case .error(.failed(reason)): { code.is_interrupted(reason.code) };
        case _: { false };
    };
};

// An open file.

pub const File := struct {
    path: String;
    handle: s64;
    /// Its place in `context.live`.
    object: live.Object = .{};
    /// Where it stands and whether each write lands at the end, for a system whose own position a read at an offset
    /// moves, which is Windows. Linux keeps both itself.
    position: u64 = 0;
    appends: b8 = false;
    /// Whether `position` is behind the end of the file that the last write at the end made, and has to be read again
    /// before it is used. Windows only.
    is_position_stale: b8 = false;
    /// Whether the handle was found to be a file with a position, which a pipe is not. Windows only.
    is_seekable: b8 = false;
    /// What its calls added since `File.publish`.
    unpublished: Unpublished = .{};
};

/// What the calls of one open file added to its numbers and the metrics, and `File.publish` has not given yet.
const Unpublished := struct {
    calls: u64 = 0;
    waited_nanoseconds: u64 = 0;
    bytes_read: u64 = 0;
    bytes_written: u64 = 0;
};

/// `site` stands in `context.live` as the place the file was opened at; a function that opens one for its caller passes
/// its caller's on.
pub const File.open := fn(
    path: String,
    options: OpenOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(File, Error)
requires (options.access != .read or not (options.truncates or options.appends))
{
    loop limit none {
        let call := call_begin(.open, path);
        let opened := call.end(@trace("file.open") { context.files.open(path, options) });
        if is_interrupted(&opened) {
            continue;
        }
        let mut file := opened!;
        file.object = context.live.open(&FILE, path, site);
        return file;
    }
};

/// An empty file to write, in place of what `path` held. A crash leaves what was written until then; `write` does not.
pub const File.create := fn(path: String, site: meta.Location = meta.caller()) -> Result(File, Error) {
    return File.open(path, .{ access = .write, creates = true, truncates = true }, site);
};

/// A file system on a network may say only here that it could not keep what was written, and then the log tells of it. A
/// caller that has to know calls `flush` first.
#resource.Release
pub const File.close := fn(file: *mut File, site: meta.Location = meta.caller()) {
    // A second close, through a copy as well, would end whatever file got the number since. `file` keeps its place in
    // `context.live`, so the second one is told with both places.
    file.publish();
    if not context.live.close(file.object, site) {
        return;
    }
    let call := call_begin(.close, file.path);
    _ = call.end(@trace("file.close") { context.files.close(file) });
};

/// Up to `into.count` bytes from where the file stands, and 0 at its end.
pub const File.read := fn(file: *mut File, into: Slice(*mut u8)) -> Result(u64, Error) {
    loop limit none {
        let call := call_begin(.read, file.path, file.object);
        let result := @trace("file.read") { context.files.read(file, into) };
        let count := file.call_end(call, result);
        if not is_interrupted(&count) {
            if let .value(taken) := count {
                file.moved(FILE_READ, taken);
            }
            return count;
        }
    }
};

/// Up to `into.count` bytes from `offset`, and 0 at or past the end. Where the file stands does not move, so several
/// threads may read one file.
pub const File.read_at := fn(file: *mut File, into: Slice(*mut u8), offset: u64) -> Result(u64, Error) {
    loop limit none {
        let call := call_begin(.read, file.path, file.object);
        let result := @trace("file.read_at") { context.files.read_at(file, into, offset) };
        let count := file.call_end(call, result);
        if not is_interrupted(&count) {
            if let .value(taken) := count {
                file.moved(FILE_READ, taken);
            }
            return count;
        }
    }
};

/// The rest of the file. A full `memory` is a failure of `.read`.
pub const File.read_all := fn(file: *mut File, memory: *mut arena.Arena) -> Result(Slice(*u8), Error) {
    let status := file.information()!;
    if status.kind == .file and status.size_bytes > 0 {
        let position := file.position()!;
        let rest := if status.size_bytes > position { status.size_bytes - position } else { 0 };
        // One byte more than is left, so the read that finds the end needs no second buffer. A file system may claim any
        // size.
        let room := math.add_saturate(rest, 1);
        let bytes := pushed(memory.push_uninitialized(u8, room), file.path, .read)!;
        let count := file.fill(bytes)!;
        if count < bytes.count {
            return bytes[..count];
        }
        // It grew since it was measured, so it is read on as one whose length nobody knows.
        return file.read_unknown(memory, bytes);
    }
    return file.read_unknown(memory, .{});
};

/// `start` and all that follows it to the end.
const File.read_unknown := fn(
    file: *mut File,
    memory: *mut arena.Arena,
    start: Slice(*u8),
) -> Result(Slice(*u8), Error) {
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);

    let mut capacity := if start.count > 0 { start.count * 2 } else { UNKNOWN_BYTES_FIRST };
    let mut bytes := pushed(scratch.push_uninitialized(u8, capacity), file.path, .read)!;
    storage.copy(bytes[..start.count], start);
    let mut count := start.count;
    loop limit none {
        count += file.fill(bytes[count..])!;
        if count < capacity {
            return pushed(memory.copy(bytes[..count]), file.path, .read);
        }
        capacity *= 2;
        let larger := pushed(scratch.push_uninitialized(u8, capacity), file.path, .read)!;
        storage.copy(larger[..count], bytes);
        bytes = larger;
    }
};

/// Reads until `into` is full or the file ends.
const File.fill := fn(file: *mut File, into: Slice(*mut u8)) -> Result(u64, Error) {
    let mut filled: u64 = 0;
    while filled < into.count limit none {
        let count := file.read(into[filled..])!;
        if count == 0 {
            break;
        }
        filled += count;
    }
    return filled;
};

/// All of `bytes`, at where the file stands.
pub const File.write := fn(file: *mut File, bytes: Slice(*u8)) -> Result(void, Error) {
    return file.write_whole(bytes, .none);
};

/// All of `bytes` at `offset`, and zeros between the end and an `offset` past it. Where the file stands does not move.
/// A file opened with `appends` is written at its end all the same.
pub const File.write_at := fn(file: *mut File, bytes: Slice(*u8), offset: u64) -> Result(void, Error) {
    return file.write_whole(bytes, .some(offset));
};

const File.write_whole := fn(file: *mut File, bytes: Slice(*u8), offset: ?u64) -> Result(void, Error) {
    let mut written: u64 = 0;
    while written < bytes.count limit none {
        let call := call_begin(.write, file.path, file.object);
        let rest := bytes[written..];
        let result := if let .some(start) := offset {
            @trace("file.write_at") { context.files.write_at(file, rest, math.add_saturate(start, written)) }
        } else {
            @trace("file.write") { context.files.write(file, rest) }
        };
        let count := file.call_end(call, result);
        if is_interrupted(&count) {
            continue;
        }
        let taken := switch count {
            case .value(accepted): { accepted };
            case .error(reason): {
                if written > 0 {
                    log.warn("file written in part", .{ path = file.path, written, wanted = bytes.count });
                }
                return .error(reason);
            };
        };
        file.moved(FILE_WRITTEN, taken);
        // A system that takes nothing and gives no reason would keep this loop here for ever.
        if taken == 0 {
            return .error(failure(file.path, .write, code.INPUT_OUTPUT));
        }
        written += taken;
    }
};

pub const File.write := fn(file: *mut File, value: String) -> Result(void, Error) {
    return file.write(value.bytes());
};

/// Puts what was written on the disk, so a power cut keeps it.
pub const File.flush := fn(file: *mut File) -> Result(void, Error) {
    loop limit none {
        let call := call_begin(.flush, file.path, file.object);
        let flushed := call.end(@trace("file.flush") { context.files.flush(file) });
        if not is_interrupted(&flushed) {
            return flushed;
        }
    }
};

pub const File.position := fn(file: *mut File) -> Result(u64, Error) {
    return file.seek(0, .current);
};

/// Moves by `offset` from `origin` and gives the new position.
pub const File.seek := fn(file: *mut File, offset: s64, origin: Origin = .start) -> Result(u64, Error) {
    let call := call_begin(.seek, file.path, file.object);
    let result := @trace("file.seek") { context.files.seek(file, offset, origin) };
    return file.call_end(call, result);
};

/// Cuts the file to `size_bytes`, or fills it up with zeros. Where it stands does not move.
pub const File.truncate := fn(file: *mut File, size_bytes: u64) -> Result(void, Error) {
    loop limit none {
        let call := call_begin(.truncate, file.path, file.object);
        let truncated := call.end(@trace("file.truncate") { context.files.truncate(file, size_bytes) });
        if not is_interrupted(&truncated) {
            return truncated;
        }
    }
};

/// Waits for the whole file to be this process's alone, against others that lock it too; it stops no reader and no
/// writer that does not. Closing the file lets it go. Taken again through the same open file it is still held; on Windows
/// it is given up for that and taken anew, so another may come between.
pub const File.lock := fn(file: *mut File) -> Result(void, Error) {
    _ = file.lock_with(true)!;
};

/// `lock` without the wait, `false` when another holds it.
pub const File.lock_try := fn(file: *mut File) -> Result(b8, Error) {
    return file.lock_with(false);
};

const File.lock_with := fn(file: *mut File, waits: b8) -> Result(b8, Error) {
    let call := call_begin(.lock, file.path, file.object);
    return call.end(@trace("file.lock") { context.files.lock(file, waits) });
};

pub const File.unlock := fn(file: *mut File) -> Result(void, Error) {
    let call := call_begin(.lock, file.path, file.object);
    return call.end(@trace("file.lock") { context.files.unlock(file) });
};

/// `lock` for a part of the file, which is how SQLite and other programs that share a file lock it: they respect this
/// lock and not the one `lock` takes. It belongs to this open file, so a second one of the same program waits as another
/// program does. `.exclusive` needs a file open for writing, `.shared` one open for reading. What it held of the range
/// before changes to `sharing`.
///
/// On Windows a lock also keeps others from writing the bytes, and an exclusive one from reading them. A range changes
/// and is given back only as the whole it was taken as, and nobody holds it for a moment when `.exclusive` is asked for a
/// range that is held already, shared or exclusively: when another took it then, this fails, and nothing is held.
pub const File.range_lock := fn(file: *mut File, range: ByteRange, sharing: Sharing) -> Result(void, Error)
requires range.count > 0
{
    _ = file.range_lock_with(range, sharing, true)!;
};

/// `range_lock` without the wait, `false` when another holds a part of the range.
pub const File.range_lock_try := fn(file: *mut File, range: ByteRange, sharing: Sharing) -> Result(b8, Error)
requires range.count > 0
{
    return file.range_lock_with(range, sharing, false);
};

const File.range_lock_with := fn(file: *mut File, range: ByteRange, sharing: Sharing, waits: b8) -> Result(b8, Error) {
    let call := call_begin(.lock, file.path, file.object);
    return call.end(@trace("file.range_lock") { context.files.range_lock(file, range, sharing, waits) });
};

pub const File.range_unlock := fn(file: *mut File, range: ByteRange) -> Result(void, Error)
requires range.count > 0
{
    let call := call_begin(.lock, file.path, file.object);
    return call.end(@trace("file.range_lock") { context.files.range_unlock(file, range) });
};

pub const File.information := fn(file: *mut File) -> Result(Information, Error) {
    let call := call_begin(.information, file.path, file.object);
    return call.end(@trace("file.information") { context.files.file_information(file) });
};

/// `permissions_set` for the open file, whatever has its name by now.
pub const File.permissions_set := fn(file: *mut File, permissions: u16) -> Result(void, Error) {
    let call := call_begin(.permissions_set, file.path, file.object);
    return call.end(@trace("file.permissions_set") { context.files.file_permissions_set(file, permissions) });
};

const File.owner_set := fn(file: *mut File, owner: Owner) -> Result(void, Error) {
    let call := call_begin(.owner_set, file.path, file.object);
    return call.end(@trace("file.owner_set") { context.files.file_owner_set(file, owner) });
};

// Whole files.

@intrinsic("file.embed")
/// The file's bytes at compile time, `path` seen from the calling file, R-105.
pub const embed := fn(path: String) -> Slice(*u8);

pub const read_all := fn(
    path: String,
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Slice(*u8), Error) {
    let mut file := File.open(path, .{}, site)!;
    defer file.close();
    return file.read_all(memory);
};

pub const WriteOptions := struct {
    /// Only this user may read the file, whatever the one that was there allowed, and its bytes are never in one that
    /// others may read, not for a moment either. Where that cannot be had, as on a file system without permissions or
    /// for a device that others may read, the write is refused before the first byte. Without it a file that was there
    /// keeps its permissions.
    is_private: b8 = false;
    /// The new file is this user's, whoever had the old one, so nothing is refused for an owner or a group that cannot be
    /// kept. The old permissions were given for the old owner, so they go too: without `permissions` it is as with
    /// `is_private`.
    takes_over: b8 = false;
    /// Of the file that is taken over.
    permissions: ?u16 = .none;
    /// The contents are on the disk before the name is, and the name before the call returns, so a power cut finds the
    /// old file or the new one. Without it the write is still one step to every reader and to a crash of the program,
    /// but a power cut may leave the new name with less than the new contents, or the old name: for what a program
    /// can make again, as a cache, a build's output or a save it keeps beside the last.
    is_durable: b8 = true;
} requires (permissions is .none or (takes_over and is_private == false));

/// Replaces the whole of `path` in one step: a reader, a crash and a power cut find the old file or the new one, never a
/// part. The owner, the group and the permissions of the old one stay unless `is_private` is set, but for setuid, setgid
/// and the sticky bit, which are dropped; where the owner or the group cannot stay, as of a file that another user has in
/// a directory of this one's, the write is refused and the old file is untouched, unless `takes_over` is set. On Windows
/// the new file is this user's.
/// A link of this user's is written through, and any other is replaced, so nobody else picks the file.
///
/// The new file stands beside the old one until it is whole, and a crash leaves it there. A later write to `path`
/// removes it, at the latest the first one of a program that starts after the crash, and the log tells of it. A file
/// that a running program still writes stays, which a lock on it shows.
pub const write := fn(
    path: String,
    bytes: Slice(*u8),
    options: WriteOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(void, Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    return named(replace_with(path, bytes, options, site), path);
};

pub const write := fn(
    path: String,
    value: String,
    options: WriteOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(void, Error) {
    return write(path, value.bytes(), options, site);
};

/// `write` of the parts one after the other, in one step all the same: the old file or the new one, never a part. The
/// parts need not stand in one run of memory first.
pub const write_parts := fn(
    path: String,
    parts: Slice(*Slice(*u8)),
    options: WriteOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(void, Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    return named(replace_parts_with(path, parts, options, site), path);
};

const replace_with := fn(
    path: String,
    bytes: Slice(*u8),
    options: WriteOptions,
    site: meta.Location,
) -> Result(void, Error) {
    let mut replacement := Replacement.start(path, options, site)!;
    defer replacement.file.close();
    defer(.error) replacement.abandon();
    replacement.file.write(bytes)!;
    replacement.finish()!;
};

const replace_parts_with := fn(
    path: String,
    parts: Slice(*Slice(*u8)),
    options: WriteOptions,
    site: meta.Location,
) -> Result(void, Error) {
    let mut replacement := Replacement.start(path, options, site)!;
    defer replacement.file.close();
    defer(.error) replacement.abandon();
    for part in parts {
        replacement.file.write(*part)!;
    }
    replacement.finish()!;
};

/// Adds `bytes` at the end of `path`, making it when it is missing; a pipe or a device takes them as they come. After a
/// failure the first part of them may be there, as on a full disk, and the log says how much: another program may have
/// added its own behind them since, so nothing is taken back.
pub const append := fn(path: String, bytes: Slice(*u8), site: meta.Location = meta.caller()) -> Result(void, Error) {
    let mut file := File.open(path, .{ access = .write, creates = true, appends = true }, site)!;
    defer file.close();
    return file.write(bytes);
};

pub const append := fn(path: String, value: String, site: meta.Location = meta.caller()) -> Result(void, Error) {
    return append(path, value.bytes(), site);
};

pub const CopyOptions := struct {
    /// The new file is this user's, whoever had the old one, as with `WriteOptions.takes_over`.
    takes_over: b8 = false;
    /// As `WriteOptions.is_durable`. `copy_tree` puts the contents of each file on the disk and the names of each
    /// directory once all is copied, and with this unset puts nothing on the disk itself.
    is_durable: b8 = true;
};

/// Replaces `destination` with the contents and the permissions of `source`, in one step as `write` does and with the
/// owner and the group of the file that was there. Setuid, setgid and the sticky bit are never copied. Where the system
/// can copy the bytes itself, they do not pass through the program.
pub const copy := fn(
    source: String,
    destination: String,
    options: CopyOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(void, Error) {
    return file_copy(source, destination, options.takes_over, if options.is_durable { .full } else { .none }, site);
};

const file_copy := fn(
    source: String,
    destination: String,
    takes_over: b8,
    durability: Durability,
    site: meta.Location,
) -> Result(void, Error) {
    let mut from := File.open(source, .{}, site)!;
    defer from.close();
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);

    let status := from.information()!;
    let successor: Successor = if takes_over { .taken } else { .kept };
    let opened := Replacement.open(destination, PERMISSIONS_FILE_PRIVATE, successor, site);
    let mut replacement := named(opened, destination)!;
    defer replacement.file.close();
    defer(.error) replacement.abandon();
    replacement.permissions = status.permissions;
    replacement.durability = durability;
    // What a file that says nothing of its length may still hold, as one of `/proc`, goes through the buffer.
    let size_bytes := if status.kind == .file { status.size_bytes } else { 0 };
    from.copy_to(&mut replacement.file, size_bytes, destination)!;
    return named(replacement.finish(), destination);
};

/// The rest of `from` into `target`, by the system where it can and else through a buffer. A failure of reading is the
/// source's, and one of writing is `destination`'s.
const File.copy_to := fn(
    from: *mut File,
    target: *mut File,
    size_bytes: u64,
    destination: String,
) -> Result(void, Error) {
    let range := if size_bytes > 0 { context.files.copy_range } else { .none };
    if let .some(copy_range) := range {
        loop limit none {
            let copied := named(target.range_copy(from, copy_range), destination)!;
            let .some(count) := copied else {
                break;
            };
            if count == 0 {
                return;
            }
        }
    }
    let chunk := pushed(context.temporary.push_uninitialized(u8, COPY_BYTES), from.path, .read)!;
    loop limit none {
        let count := from.read(chunk)!;
        if count == 0 {
            return;
        }
        named(target.write(chunk[..count]), destination)!;
    }
};

/// One `copy_range` of the system, and `.none` where it cannot copy so.
const File.range_copy := fn(
    target: *mut File,
    source: *mut File,
    copy_range: fn(table: *mut Table, target: *mut File, source: *mut File, count: u64) -> Result(?u64, Error),
) -> Result(?u64, Error) {
    loop limit none {
        let call := call_begin(.write, target.path, target.object);
        let result := @trace("file.copy_range") { copy_range(context.files, target, source, COPY_RANGE_BYTES) };
        let copied := target.call_end(call, result);
        if is_interrupted(&copied) {
            continue;
        }
        if let .value(.some(count)) := copied {
            target.moved(FILE_WRITTEN, count);
            source.moved(FILE_READ, count);
        }
        return copied;
    }
};

/// What `Replacement.finish` puts on the disk before it returns.
const Durability := enum u8 {
    /// The contents and then the name.
    full;
    /// The contents; whoever asks flushes the directory once for all that it put there.
    contents;
    /// Nothing.
    none;
};

/// What a new file has of the one it replaces.
const Successor := enum u8 {
    /// Owner, group and permissions.
    kept;
    /// Nothing.
    taken;
    /// Nothing, and nobody else may read it.
    private;
};

/// A file written beside the one it takes the place of. Its texts are in `context.temporary`.
pub const Replacement := struct {
    file: File;
    target: String;
    /// Set once the contents are there, since what the process masks would thin those given at the opening. `.none` leaves
    /// the file as it was made.
    permissions: ?u16;
    /// Written in place, as a device or a pipe is, which a rename would put a plain file over.
    is_direct: b8;
    /// What `finish` puts on the disk, which the caller sets once the replacement is open.
    durability: Durability = .full;
};

/// Opens the file beside `path` that `options` ask for, as `write` does before its first byte.
const Replacement.start := fn(path: String, options: WriteOptions, site: meta.Location) -> Result(Replacement, Error) {
    let successor: Successor = if options.is_private or (options.takes_over and options.permissions is .none) {
        .private
    } else if options.takes_over {
        .taken
    } else {
        .kept
    };
    let permissions := if successor == .kept { PERMISSIONS_FILE } else { PERMISSIONS_FILE_PRIVATE };
    let mut replacement := Replacement.open(path, permissions, successor, site)!;
    replacement.durability = if options.is_durable { .full } else { .none };
    if options.permissions is .some(_) {
        replacement.permissions = options.permissions;
    }
    return .value(replacement);
};

/// `write` in pieces: the file that will take the place of `path`, which `Replacement.write` fills and
/// `Replacement.commit` puts there, with the guarantees of `write`: the old file or the new one, never a part. One
/// that is neither committed nor cancelled leaves the new file beside the old one, as a crash does. Its texts are in
/// `context.temporary`, so no scope of it may end before `commit` or `cancel`.
pub const Replacement.begin := fn(
    path: String,
    options: WriteOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Replacement, Error) {
    return named(Replacement.start(path, options, site), path);
};

/// All of `bytes` after what was written before.
pub const Replacement.write := fn(replacement: *mut Replacement, bytes: Slice(*u8)) -> Result(void, Error) {
    return named(replacement.file.write(bytes), replacement.target);
};

/// Puts the new file in the place of the old, and closes it. After a failure the new file is taken away, the old one is
/// untouched, and the replacement is closed all the same.
pub const Replacement.commit := fn(replacement: *mut Replacement) -> Result(void, Error) {
    defer replacement.file.close();
    defer(.error) replacement.abandon();
    return named(replacement.finish(), replacement.target);
};

/// Takes the new file away and closes it; the old one is untouched.
pub const Replacement.cancel := fn(replacement: *mut Replacement) {
    replacement.abandon();
    replacement.file.close();
};

/// `permissions_new` are those of a file that replaces none.
const Replacement.open := fn(
    path: String,
    permissions_new: u16,
    successor: Successor,
    site: meta.Location,
) -> Result(Replacement, Error) {
    let is_private := successor == .private;
    let target := target_find(path)!;
    let mut permissions: ?u16 = .none;
    let mut owner: ?Owner = .none;
    let mut owner_old: ?Owner = .none;
    switch information(target, .{}) {
        case .value(found): {
            if found.kind == .other {
                // Asked before the opening too, since opening a pipe waits for whoever reads it.
                if is_private {
                    secluded_check(&found, target, .open, PERMISSIONS_READ_OTHERS)!;
                }
                let mut file := File.open(target, .{ access = .write }, site)!;
                defer(.error) file.close();
                if is_private {
                    let opened := file.information()!;
                    secluded_check(&opened, target, .open, PERMISSIONS_READ_OTHERS)!;
                }
                return .{ file, target, permissions, is_direct = true };
            }
            owner_old = found.owner;
            // What the old file allowed says nothing about who may read a secret.
            if successor == .kept {
                permissions = found.permissions;
                owner = found.owner;
            }
        };
        case .error(.not_found(_)): {};
        case .error(.failed(reason)): {
            return .error(.failed(reason));
        };
    }

    leftovers_remove(target, owner_old);
    for _ in 0 .. NAME_ATTEMPTS_MAX {
        // Closed to others until its permissions are the old file's, which may have hidden these very contents.
        let opened := File.open(
            f"{target}.{name_draw():0>10x}{REPLACEMENT_ENDING}",
            .{
                access = .write,
                is_new = true,
                permissions = if permissions is .some(_) { PERMISSIONS_FILE_PRIVATE } else { permissions_new },
            },
            site,
        );
        if not is_taken(&opened) {
            let mut replacement: Replacement = .{ file = opened!, target, permissions, is_direct = false };
            defer(.error) {
                replacement.abandon();
                replacement.file.close();
            }
            if not replacement.claim() {
                replacement.abandon();
                replacement.file.close();
                continue;
            }
            if is_private or owner is .some(_) {
                let made := replacement.file.information()!;
                if is_private {
                    // A file system that knows no permissions makes the file all the same, open to everyone.
                    secluded_check(&made, target, .open, PERMISSIONS_READ_OTHERS)!;
                }
                if let .some(wanted) := owner {
                    replacement.owner_keep(&made, wanted)!;
                }
            }
            return replacement;
        }
    }
    return .error(failure(path, .open, code.EXISTS));
};

/// `NAME_DIGITS` hexadecimal digits for a name that nothing had before, since somebody may be about to remove what had
/// it. They come from the system's entropy: `context.random` would give the same after each start with a fixed seed,
/// and a write would shift what the program draws from it. Without entropy the process and the moment have to do.
const name_draw := fn() -> u64 {
    let mut drawn: u64 = 0;
    _ = context.entropy.fill(meta.bytes_mut(&mut drawn));
    return hash.of((drawn, context.environment.process_id, context.clock.now())) >> (64 - 4 * NAME_DIGITS);
};

/// Locks the new file. `false` when another program took it for a leftover in the moment before that, and the caller
/// makes one anew; once it is locked nobody removes it.
const Replacement.claim := fn(replacement: *mut Replacement) -> b8 {
    let file := &mut replacement.file;
    let call := call_begin(.lock, file.path, file.object);
    let locked := @trace("file.range_lock") {
        context.files.range_lock(file, REPLACEMENT_LOCK, .exclusive, false)
    };
    if locked is .error(_) and not is_interrupted(&locked) {
        // A file system without locks, where nobody can tell a leftover either, so none is removed. The log tells of
        // each directory once.
        if is_told(f"{paths.directory(file.path)}: no locks") {
            log.count("file.errors", 1);
        } else {
            _ = call.end(locked);
        }
        return true;
    }
    if not (call.end(locked) is .value(true)) {
        return false;
    }
    return information(file.path, .{ follows_links = false }) is .value(_);
};

/// Removes the replacements of `target` that a crash left. Nothing here fails the write that asks for it.
///
/// A program lists each directory it writes into once. While a replacement of another target stands in it, it lists it
/// once for each target, and while one of this target is being written, at each write.
const leftovers_remove := fn(target: String, owner: ?Owner) {
    let directory := paths.directory(target);
    let mut table := context.files;
    while let .some(inner) := table.inner limit none {
        table = inner;
    }
    let directory_key := math.max(hash.wyhash(directory.bytes()), 1);
    let target_key := math.max(hash.wyhash(target.bytes()), 1);
    for key in .{ directory_key, target_key } {
        if table.settled_has(key) {
            return;
        }
    }
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let mut is_written := false;
    let mut has_others := false;
    if let .value(names) := names_list(directory, context.temporary) {
        let own := paths.name(target).bytes();
        for name in names {
            let .some(suffix) := replacement_suffix(*name) else {
                continue;
            };
            let is_own := name.count == own.count + suffix.count and text.starts_with(*name, own);
            if not is_own {
                has_others = true;
            } else if not leftover_remove(f"{target}{suffix}", owner) {
                is_written = true;
            }
        }
    }
    if not is_written {
        table.settled_add(if has_others { target_key } else { directory_key });
    }
};

/// Whether `key` stands at one of its two places.
const Table.settled_has := fn(table: *Table, key: u64) -> b8 {
    let first := key % SETTLED_MAX;
    return table.settled[first].load(.relaxed) == key or table.settled[first ^ 1].load(.relaxed) == key;
};

/// Puts `key` at a free one of its two places, and else at one of them that a bit of the key picks, so that two keys
/// that share a pair keep both while a third comes.
const Table.settled_add := fn(table: *mut Table, key: u64) {
    let first := key % SETTLED_MAX;
    let second := first ^ 1;
    let place := if table.settled[first].load(.relaxed) == 0 {
        first
    } else if table.settled[second].load(.relaxed) == 0 {
        second
    } else if ((key / SETTLED_MAX) & 1) == 0 {
        first
    } else {
        second
    };
    table.settled[place].store(key, .relaxed);
};

/// What stands behind the target's name in that of a replacement, `.none` for any other file.
const replacement_suffix := fn(name: Slice(*u8)) -> ?String {
    if name.count <= REPLACEMENT_SUFFIX_BYTES {
        return .none;
    }
    let suffix := name[name.count - REPLACEMENT_SUFFIX_BYTES..];
    if suffix[0] != '.' or not text.ends_with(suffix, REPLACEMENT_ENDING.bytes()) {
        return .none;
    }
    for byte in suffix[1 ..= NAME_DIGITS] {
        if not (byte >= '0' and byte <= '9') and not (byte >= 'a' and byte <= 'f') {
            return .none;
        }
    }
    return if let .value(shown) := text.from_utf8(suffix) { .some(shown) } else { .none };
};

/// `false` when a running program still writes the file. One that is not to be removed for another reason stays, and
/// counts as done, or every write would try it again.
const leftover_remove := fn(path: String, owner: ?Owner) -> b8 {
    let .value(status) := information(path, .{ follows_links = false }) else {
        return true;
    };
    // The write may have given the file to the owner of the old one already.
    let is_owners := if let .some(maker) := status.owner and let .some(wanted) := owner {
        maker.user == wanted.user
    } else {
        false
    };
    if status.kind != .file or not (status.is_owned or is_owners) {
        return true;
    }
    let .value(opened) := File.open(path) else {
        return true;
    };
    let mut leftover := opened;
    defer leftover.close();
    // Shared, since a file that may only be read, as the old one may have been, cannot be locked exclusively. Two
    // programs that remove one at once do no harm.
    switch leftover.range_lock_try(REPLACEMENT_LOCK, .shared) {
        case .value(true): {};
        case .value(false): { return false; };
        case .error(_): { return true; };
    }
    // Under the lock, or the writer could take it in between. After a rename the name is gone, and nothing is removed.
    if remove(path) is .value(_) {
        log.warn(
            "a file that a crash left in the middle of a write is removed",
            .{ path, size_bytes = status.size_bytes, modified = status.modified },
        );
    }
    return true;
};

/// Refuses what belongs to another user, or gives others one of the permissions `others`.
const secluded_check := fn(
    status: *Information,
    path: String,
    operation: Operation,
    others: u16,
) -> Result(void, Error) {
    let cause := if not status.is_owned {
        "to be private it has to belong to this user, and it belongs to another"
    } else if (status.permissions & others) != 0 {
        "to be private it has to be closed to other users, and it is open to them"
    } else {
        return;
    };
    log.warn("a private path is refused", .{ path, cause, permissions = status.permissions, owner = status.owner });
    return .error(.failed(.{ path, operation, code = code.DENIED, cause }));
};

/// Gives the new file the owner and the group of the one it replaces. An ordinary user may not give files away, and then
/// the write is refused: under another owner or group the old permissions would let in other people than before.
const Replacement.owner_keep := fn(
    replacement: *mut Replacement,
    made: *Information,
    wanted: Owner,
) -> Result(void, Error) {
    let .some(given) := made.owner else {
        return;
    };
    if given.user == wanted.user and given.group == wanted.group {
        return;
    }
    let number := switch replacement.file.owner_set(wanted) {
        case .value(_): { return; };
        case .error(.not_found(missing)): { missing.code };
        case .error(.failed(refusal)): { refusal.code };
    };
    let cause := "its owner and its group cannot be kept, and the write does not take it over";
    log.warn("a file is not replaced", .{ path = replacement.target, cause, wanted, given });
    return .error(.failed(.{ path = replacement.target, operation = .owner_set, code = number, cause }));
};

/// The file a write to `path` replaces.
const target_find := fn(path: String) -> Result(String, Error) {
    let found := switch information(path, .{ follows_links = false }) {
        case .value(status): { status };
        case .error(_): { return path; };
    };
    if found.kind != .link or not found.is_owned {
        return path;
    }
    // A link to nothing is replaced itself.
    return switch absolute(path, context.temporary) {
        case .value(target): { target };
        case .error(.not_found(_)): { path };
        case .error(.failed(reason)): { return .error(.failed(reason)); };
    };
};

/// Puts the file in the target's place, the contents on the disk before the name is.
const Replacement.finish := fn(replacement: *mut Replacement) -> Result(void, Error) {
    if replacement.is_direct {
        return .value(.{});
    }
    // By the open file, since its name may be another's by now, and before the flush, so that they are on the disk too.
    if let .some(permissions) := replacement.permissions {
        replacement.file.permissions_set(permissions)!;
    }
    if replacement.durability != .none {
        replacement.file.flush()!;
    }
    rename(replacement.file.path, replacement.target)!;
    if replacement.durability != .full {
        return .value(.{});
    }
    directory_flush(paths.directory(replacement.target))!;
};

/// Puts the names in the directory on the disk, which makes a rename inside it survive a power cut.
const directory_flush := fn(directory: String) -> Result(void, Error) {
    let call := call_begin(.flush, directory);
    return call.end(@trace("file.flush") { context.files.directory_flush(directory) });
};

const Replacement.abandon := fn(replacement: *mut Replacement) {
    if not replacement.is_direct {
        // It is gone already when only the last step failed, and the first failure is the one to tell of.
        _ = remove(replacement.file.path);
    }
};

// What a path names.

pub const Kind := enum u8 {
    file;
    directory;
    link;
    /// A device, a pipe or a socket.
    other;
};

/// Tells one file from another whatever their names are: a rename keeps it, and hard links share it. The number of a file
/// that is gone may go to a new one, but never while the old one is open anywhere. On Windows a pipe and a device have
/// zeros.
pub const Identity := struct {
    device: u64;
    inode: u64;
};

/// The user and the group a file belongs to, as the system numbers them.
pub const Owner := struct {
    user: u32;
    group: u32;
};

pub const Information := struct {
    kind: Kind;
    identity: Identity;
    /// Zero also where the system does not know it, as for a pipe or a file of `/proc`.
    size_bytes: u64;
    /// The read, write and execute bits of the owner, the group and all others. Windows has lists of who may do what in
    /// their place: the group and all others have what the list grants to anyone but the owner, this user, the system
    /// and the administrators, the owner writes unless the file is marked for reading only, and only a directory has
    /// an execute bit.
    permissions: u16;
    /// Whether it belongs to the user this process acts as: the one `Environment.user_id` holds, which is the effective
    /// user at the start of the program. A program that changes its user must set `user_id` again, or this is stale.
    is_owned: b8;
    /// `.none` on Windows, which has no numbers for them.
    owner: ?Owner;
    modified: time.Instant;
    accessed: time.Instant;
    /// `.none` where the file system does not keep it.
    created: ?time.Instant;
};

/// Whether users other than the owner may change it, which a file with secrets or commands in it should not allow.
pub const Information.is_writable_by_others := fn(status: *Information) -> b8 {
    return (status.permissions & PERMISSIONS_WRITE_OTHERS) != 0;
};

pub const InformationOptions := struct {
    /// Tells of what a link points at and not of the link.
    follows_links: b8 = true;
    /// Reads who may use the file: `permissions` and `is_owned`. Windows keeps them in an access list that takes a few
    /// calls to read, so a caller that wants the kind, the size or the times asks without. Then `permissions` is what
    /// the kind and the mark for reading only say, as if nobody else had access, and `is_owned` is `false`: neither is
    /// to be trusted. Linux reads them with the rest and ignores this.
    reads_access: b8 = true;
};

pub const information := fn(path: String, options: InformationOptions = .{}) -> Result(Information, Error) {
    let call := call_begin(.information, path);
    return call.end(@trace("file.information") { context.files.information(path, options) });
};

/// Whether `path` names anything; a link to nothing does not count.
pub const exists := fn(path: String) -> Result(b8, Error) {
    return switch information(path) {
        case .value(_): { true };
        case .error(.not_found(_)): { false };
        case .error(.failed(reason)): { return .error(.failed(reason)); };
    };
};

/// Follows links. Only the read, write and execute bits are set; setuid, setgid and the sticky bit are taken off.
///
/// On Windows, without a bit for the group and for others only this user and the system get in, with any of them who the
/// directory lets in, and without the owner's write bit the file is marked for reading only.
pub const permissions_set := fn(path: String, permissions: u16) -> Result(void, Error) {
    let call := call_begin(.permissions_set, path);
    return call.end(@trace("file.permissions_set") { context.files.permissions_set(path, permissions) });
};

pub const modified_set := fn(path: String, modified: time.Instant) -> Result(void, Error) {
    let call := call_begin(.modified_set, path);
    return call.end(@trace("file.modified_set") { context.files.modified_set(path, modified) });
};

/// `path` from the root with every link resolved. It has to exist.
pub const absolute := fn(path: String, memory: *mut arena.Arena) -> Result(String, Error) {
    let call := call_begin(.absolute, path);
    return call.end(@trace("file.absolute") { context.files.absolute(path, memory) });
};

/// In one step, replacing a file at `destination`. It fails across file systems, where only a copy can move a file.
pub const rename := fn(source: String, destination: String) -> Result(void, Error) {
    let call := call_begin(.rename, source);
    return call.end(@trace("file.rename") { context.files.rename(source, destination) });
};

/// Removes a file, an empty directory, or a link and not what it points at.
pub const remove := fn(path: String) -> Result(void, Error) {
    let call := call_begin(.remove, path);
    return call.end(@trace("file.remove") { context.files.remove(path) });
};

/// Where a link points, as it was written, so a relative target is seen from the link's directory. On Windows a mount
/// point is a link too.
pub const link_read := fn(path: String, memory: *mut arena.Arena) -> Result(String, Error) {
    let call := call_begin(.link_read, path);
    return call.end(@trace("file.link_read") { context.files.link_read(path, memory) });
};

/// Windows lets only an administrator make one, or any user in developer mode.
pub const link_create := fn(path: String, target: String) -> Result(void, Error) {
    let call := call_begin(.link_create, path);
    return call.end(@trace("file.link_create") { context.files.link_create(path, target) });
};

// Directories.

pub const Directory := struct {
    path: String;
    names: Slice(*Slice(*u8));
};

/// The names in `path`, read whole into `memory`, so there is nothing to close.
pub const Directory.open := fn(path: String, memory: *mut arena.Arena = context.allocator) -> Result(Directory, Error) {
    return .{ path, names = names_list(path, memory)! };
};

const names_list := fn(path: String, memory: *mut arena.Arena) -> Result(Slice(*Slice(*u8)), Error) {
    let call := call_begin(.list, path);
    return call.end(@trace("file.list") { context.files.list(path, memory) });
};

/// The names without `.` and `..`, in no order.
pub const Directory.entries := fn(directory: *Directory) -> Entries {
    return .{ rest = directory.names };
};

pub const Entries := struct {
    rest: Slice(*Slice(*u8));
};

pub const Entries.Item := Result(String, NotUtf8);

pub const Entries.walk := fn(entries: Entries) -> Entries {
    return entries;
};

pub const Entries.next := fn(entries: *mut Entries) -> ?Result(String, NotUtf8) {
    let .some((name, rest)) := slice.split_first(entries.rest) else {
        return .none;
    };
    entries.rest = rest;
    return .some(name_read(*name));
};

const name_read := fn(bytes: Slice(*u8)) -> Result(String, NotUtf8) {
    return switch text.from_utf8(bytes) {
        case .value(name): { .value(name) };
        case .error(_): { .error(.{ bytes }) };
    };
};

pub const DirectoryOptions := struct {
    /// Only this user may enter it. One that is there already has to be this user's, closed to others and no link; it is
    /// refused else, with the reason, and never closed here, since others may be in it on purpose.
    ///
    /// On a file system that keeps no permissions, as FAT, nothing can be closed. There the directory is taken, and the
    /// log warns once of each path; a file that `write` is to keep private is still refused in it.
    is_private: b8 = false;
};

/// Makes `path` and every directory above it that is missing. One that is there already is fine.
pub const Directory.create := fn(path: String, options: DirectoryOptions = .{}) -> Result(void, Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let whole := pushed(paths.normalize(context.temporary, path), path, .directory_create)!;
    let root_count := paths.root(whole).count;

    if whole.count > root_count {
        let permissions := if options.is_private { PERMISSIONS_DIRECTORY_PRIVATE } else { PERMISSIONS_DIRECTORY };
        let mut created := directory_make(whole, permissions);
        if is_not_found(&created) {
            // A directory above is missing, which is the one case that needs a call for each of them.
            parents_create(whole, root_count, path)!;
            created = directory_make(whole, permissions);
        }
        if not is_taken(&created) {
            named(created, path)!;
            if not options.is_private {
                return;
            }
            let made := named(information(whole, .{ follows_links = false }), path)!;
            if made.is_owned and (made.permissions & PERMISSIONS_OTHERS) == 0 {
                return;
            }
            // An access list of the directory above may have opened it. Setting the permissions takes that back, and
            // where it cannot, what follows finds out.
            if made.kind == .directory {
                _ = permissions_set(whole, PERMISSIONS_DIRECTORY_PRIVATE);
            }
        }
    }
    let found := named(information(whole, .{ follows_links = not options.is_private }), path)!;
    if found.kind != .directory {
        return .error(failure(path, .directory_create, code.EXISTS));
    }
    if not options.is_private or (found.is_owned and (found.permissions & PERMISSIONS_OTHERS) == 0) {
        return;
    }
    if is_unguarded(whole, &found) {
        unguarded_told(whole, &found);
        return;
    }
    return secluded_check(&found, path, .directory_create, PERMISSIONS_OTHERS);
};

/// Whether the directory is another's or open to others only because its file system keeps no owners and permissions. A
/// file made in it shows that, and the directory itself is not changed. It is asked by the open file, since in a
/// directory that others may write a name may be theirs a moment later. Whatever cannot be found out counts as `false`.
///
/// That the file is open is no proof but on Windows: an access list handed down from the directory opens it too. Nor is
/// it one that the file gets the owner of the directory: a server may give all users the same.
const is_unguarded := fn(path: String, directory: *Information) -> b8 {
    for _ in 0 .. NAME_ATTEMPTS_MAX {
        let name := f"{path}/.permissions.{name_draw():0>10x}.tmp";
        let opened := File.open(name, .{ access = .write, is_new = true, permissions = PERMISSIONS_FILE_PRIVATE });
        if is_taken(&opened) {
            continue;
        }
        let mut probe := switch opened {
            case .value(made): { made };
            case .error(_): { return false; };
        };
        defer {
            probe.close();
            _ = remove(name);
        }
        let .value(status) := probe.information() else {
            return false;
        };
        // Where what this program makes has another owner than the directory, somebody else made that.
        let is_same_user := if let .some(maker) := status.owner and let .some(owner) := directory.owner {
            maker.user == owner.user
        } else {
            status.is_owned == directory.is_owned
        };
        if not is_same_user {
            return false;
        }
        return if build.target.os == .windows {
            (status.permissions & PERMISSIONS_OTHERS) != 0
        } else {
            probe.is_unchangeable(status.permissions)
        };
    }
    return false;
};

/// Whether the file keeps the permissions `found` whatever it is given. FAT takes others without an error and drops them.
const File.is_unchangeable := fn(file: *mut File, found: u16) -> b8 {
    let wanted := if found == PERMISSIONS_FILE_PRIVATE { PERMISSIONS_DIRECTORY_PRIVATE } else { PERMISSIONS_FILE_PRIVATE };
    switch file.permissions_set(wanted) {
        case .value(_): {};
        case .error(.not_found(_)): { return false; };
        case .error(.failed(refusal)): {
            return refusal.code == code.NOT_PERMITTED or refusal.code == code.NOT_SUPPORTED;
        };
    }
    let .value(status) := file.information() else {
        return false;
    };
    return status.permissions == found;
};

/// Warns once of each path in the program.
const unguarded_told := fn(path: String, status: *Information) {
    if is_told(path) {
        return;
    }
    log.warn(
        "a private directory is on a file system that keeps no permissions, so others may read what is in it",
        .{ path, permissions = status.permissions, owner = status.owner },
    );
};

/// Whether the path was told of before; from now on it was.
const is_told := fn(path: String) -> b8 {
    let mut table := context.files;
    while let .some(inner) := table.inner limit none {
        table = inner;
    }
    let key := math.max(hash.wyhash(path.bytes()), 1);
    for index in 0 .. UNGUARDED_MAX {
        switch table.unguarded[index].compare_exchange(0, key, .relaxed) {
            case .value(_): { return false; };
            case .error(known): {
                if known == key {
                    return true;
                }
            };
        }
    }
    return false;
};

const directory_make := fn(path: String, permissions: u16) -> Result(void, Error) {
    let call := call_begin(.directory_create, path);
    return call.end(@trace("file.directory_create") { context.files.directory_create(path, permissions) });
};

/// Whether the path names nothing, or runs through something that is no directory.
const is_not_found := fn(result: *Result($T, Error)) -> b8 {
    return switch result {
        case .error(.not_found(_)): { true };
        case _: { false };
    };
};

/// Makes each directory above `whole`, from its root down, that is not there; `path` is what an error names.
const parents_create := fn(whole: String, root_count: u64, path: String) -> Result(void, Error) {
    for position in math.min(root_count + 1, whole.count) .. whole.count {
        if whole.bytes()[position] == paths.SEPARATOR.bytes()[0] {
            let created := directory_make(whole[..position], PERMISSIONS_DIRECTORY);
            if not is_taken(&created) {
                named(created, path)!;
            }
        }
    }
};

/// Makes a private directory of its own in the system's place for temporary files and gives its path. The caller
/// removes it, with `remove_tree`.
pub const Directory.create_temporary := fn(name: String, memory: *mut arena.Arena) -> Result(String, Error) {
    let parent := context.environment.temporary_directory();
    for _ in 0 .. NAME_ATTEMPTS_MAX {
        let path := f"{parent}/{name}-{name_draw():0>10x}";
        let created := directory_make(path, PERMISSIONS_DIRECTORY_PRIVATE);
        if not is_taken(&created) {
            named(created, parent)!;
            return pushed(path.copy(memory), parent, .directory_create);
        }
    }
    return .error(failure(parent, .directory_create, code.EXISTS));
};

/// Removes a directory and all under it, following no link. After a failure it carries on and gives the first one.
/// A `path` that is a link is refused, also with a separator behind it, and so is one the system would not remove once it
/// is empty, as `/`, a drive, or on Linux one that ends in `.`.
pub const remove_tree := fn(path: String) -> Result(void, Error) {
    let call := call_begin(.remove, path);
    return call.end(@trace("file.remove") { context.files.remove_tree(path) });
};

// Trees.

pub const Entry := struct {
    /// From the path the walk started at.
    path: String;
    /// Of a link itself, which the walk does not follow.
    information: Information;
    /// 0 for what lies in the root itself.
    depth: u32;
};

/// A name in a directory with the kind the system said it has, `.none` when it said nothing.
pub const Listed := struct {
    name: Slice(*u8);
    kind: ?Kind;
};

const Level := struct {
    path: String;
    names: Slice(*Listed);
};

/// All under a directory, each directory before what is in it. An entry it cannot read is an error item, and the walk
/// goes on with the next.
pub const Walk := struct {
    memory: *mut arena.Arena;
    levels: list.DynamicArray(Level);
    /// The directory the last item was, listed when the next one is asked for.
    entered: ?String;
    /// Its place in `context.live`.
    object: live.Object;
};

pub const Walk.Item := Result(Entry, TreeError);

/// Paths and listings are in `memory`, and stay there after the walk's `close`.
pub const walk := fn(
    path: String,
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Walk, Error) {
    let mut entries: Walk = .{ memory, levels = .create(memory), entered = .none, object = .{} };
    entries.enter(path)!;
    entries.object = context.live.open(&WALK, path, site);
    context.live.set(entries.object, WALK_DEPTH, 1);
    return entries;
};

pub const Walk.walk := fn(entries: *mut Walk) -> *mut Walk {
    return entries;
};

#resource.Release
pub const Walk.close := fn(entries: *mut Walk, site: meta.Location = meta.caller()) {
    context.live.close(entries.object, site);
};

/// Passes over what is in the directory that came last.
pub const Walk.skip := fn(entries: *mut Walk) {
    entries.entered = .none;
};

pub const Walk.next := fn(entries: *mut Walk) -> ?Result(Entry, TreeError) {
    let .some(item) := entries.advance(true) else {
        return .none;
    };
    let visited := switch item {
        case .value(found): { found };
        case .error(reason): { return .some(.error(reason)); };
    };
    return .some(
        switch visited.status() {
            case .value(status): { .value(.{ path = visited.path, information = status, depth = visited.depth }) };
            case .error(reason): { .error(reason) };
        },
    );
};

/// What `Walk.next_visit` gives: the kind of an entry, which the listing of its directory often tells, so that nothing
/// is asked of the system for it.
pub const Visit := struct {
    /// From the path the walk started at.
    path: String;
    /// Of a link itself, which the walk does not follow.
    kind: Kind;
    /// 0 for what lies in the root itself.
    depth: u32;
};

/// `next` for a walk that needs no more of an entry than its path and kind, as a search by name.
pub const Walk.next_visit := fn(entries: *mut Walk) -> ?Result(Visit, TreeError) {
    let .some(item) := entries.advance(false) else {
        return .none;
    };
    return .some(
        switch item {
            case .value(found): { .value(.{ path = found.path, kind = found.kind, depth = found.depth }) };
            case .error(reason): { .error(reason) };
        },
    );
};

/// An entry the walk came to. `information` is there when the walk had to ask for it.
const Visited := struct {
    path: String;
    kind: Kind;
    information: ?Information;
    depth: u32;
};

/// What the system says of the entry itself, asked for only if the walk did not.
const Visited.status := fn(visited: *Visited) -> Result(Information, TreeError) {
    if let .some(known) := visited.information {
        return known;
    }
    return information(visited.path, .{ follows_links = false })!;
};

/// The next entry, with its information when `wants_information` is set and else with what the listing told.
const Walk.advance := fn(entries: *mut Walk, wants_information: b8) -> ?Result(Visited, TreeError) {
    if let .some(directory) := entries.entered {
        entries.entered = .none;
        if entries.enter(directory) is .error(reason) {
            context.live.failed(entries.object, "a directory could not be listed");
            return .some(.error(reason));
        }
    }
    while entries.levels.items.count > 0 limit none {
        let level := &mut entries.levels[entries.levels.items.count - 1];
        if let .some((listed, rest)) := slice.split_first(level.names) {
            level.names = rest;
            let entry := entries.read(level.path, *listed, wants_information);
            if entry is .value(_) {
                context.live.add(entries.object, WALK_ENTRIES);
            } else {
                context.live.failed(entries.object, "an entry could not be read");
            }
            return .some(entry);
        }
        _ = entries.levels.pop();
        context.live.set(entries.object, WALK_DEPTH, entries.levels.items.count);
    }
    return .none;
};

const Walk.enter := fn(entries: *mut Walk, path: String) -> Result(void, Error) {
    if entries.levels.items.count >= TREE_DEPTH_MAX {
        return .error(failure(path, .list, code.LINK_LOOP));
    }
    let names := listed_read(path, entries.memory)!;
    _ = pushed(entries.levels.push(.{ path, names }), path, .list)!;
    context.live.set(entries.object, WALK_DEPTH, entries.levels.items.count);
};

const Walk.read := fn(
    entries: *mut Walk,
    directory: String,
    listed: Listed,
    wants_information: b8,
) -> Result(Visited, TreeError) {
    let leaf := switch name_read(listed.name) {
        case .value(found): { found };
        case .error(reason): { return .error(.not_utf8(reason)); };
    };
    let path := pushed(paths.join(entries.memory, directory, leaf), directory, .list)!;
    let depth := convert.exact(u32, entries.levels.items.count - 1);
    if let .some(kind) := listed.kind and not wants_information {
        if kind == .directory {
            entries.entered = .some(path);
        }
        return .{ path, kind, information = .none, depth };
    }
    let status := information(path, .{ follows_links = false, reads_access = wants_information })!;
    if status.kind == .directory {
        entries.entered = .some(path);
    }
    let kept: ?Information = if wants_information { .some(status) } else { .none };
    return .{ path, kind = status.kind, information = kept, depth };
};

/// The names in `path` with their kinds where the table knows them, read whole into `memory`.
const listed_read := fn(path: String, memory: *mut arena.Arena) -> Result(Slice(*Listed), Error) {
    if let .some(list_kinds) := context.files.list_kinds {
        let call := call_begin(.list, path);
        return call.end(@trace("file.list") { list_kinds(context.files, path, memory) });
    }
    let names := names_list(path, memory)!;
    let listed := pushed(memory.push_uninitialized(Listed, names.count), path, .list)!;
    for index in 0 .. names.count {
        listed[index] = .{ name = names[index], kind = .none };
    }
    return listed;
};

/// Where the work on a whole tree ended before its end.
pub const Stopped := struct {
    /// The files, links and directories done before.
    entry_count: u64;
    /// The last one of them, empty when there was none.
    last: String;
    reason: TreeError;
};

pub const Stopped.exit_code: u8 = 74;

/// `not_found` and `failed` before the first entry, and `stopped` from there on.
pub const SweepError := union {
    not_found: NotFound;
    failed: Failure;
    stopped: Stopped;
};

/// How far the work on a tree has come.
const Sweep := struct {
    root: String;
    entry_count: u64 = 0;
    last: String = "";
};

const Sweep.done := fn(sweep: *mut Sweep, path: String) {
    sweep.entry_count += 1;
    sweep.last = path;
};

const Sweep.stopped := fn(sweep: *Sweep, reason: TreeError) -> SweepError {
    log.warn(
        "the work on a tree stopped",
        .{ root = sweep.root, entry_count = sweep.entry_count, last = sweep.last, reason },
    );
    return .stopped(.{ entry_count = sweep.entry_count, last = sweep.last, reason });
};

/// `stopped` for a failure of a single call, and not of the walk.
const Sweep.stopped_by := fn(sweep: *Sweep, reason: Error) -> SweepError {
    return switch reason {
        case .not_found(missing): { sweep.stopped(.not_found(missing)) };
        case .failed(refusal): { sweep.stopped(.failed(refusal)) };
    };
};

/// `value` copied into `memory`, or empty where it does not fit.
const text_keep := fn(value: String, memory: *mut arena.Arena) -> String {
    return value.copy(memory).or("");
};

/// `reason` with its path in `memory`, for a failure that outlives the arena it was made in.
const TreeError.keep := fn(reason: TreeError, memory: *mut arena.Arena) -> TreeError {
    return switch reason {
        case .not_found(missing): {
            .not_found(.{ path = text_keep(missing.path, memory), operation = missing.operation, code = missing.code })
        };
        case .failed(refusal): {
            .failed(
                .{
                    path = text_keep(refusal.path, memory),
                    operation = refusal.operation,
                    code = refusal.code,
                    cause = refusal.cause,
                },
            )
        };
        case .not_utf8(name): { .not_utf8(.{ bytes = memory.copy(name.bytes).or(.{}) }) };
    };
};

/// `stopped` for the failure `reason` of a walk that listed and named in an arena `memory` does not hold: what the
/// stop tells of is copied into `memory` first.
const Sweep.stopped_kept := fn(sweep: *mut Sweep, reason: TreeError, memory: *mut arena.Arena) -> SweepError {
    sweep.last = text_keep(sweep.last, memory);
    return sweep.stopped(reason.keep(memory));
};

/// The files under `path` whose names end in one of `suffixes`, sorted, so two machines give one order. What goes while
/// this runs is passed over, and any other failure stops it. The walk lists and names in the scratch arena of `memory`,
/// which holds the paths found and nothing else once this returns.
pub const find := fn(
    path: String,
    suffixes: Slice(*String),
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Slice(*String), SweepError) {
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let mut found := list.DynamicArray(String).create(memory);
    let mut sweep: Sweep = .{ root = path };
    let mut entries := walk(path, scratch, site)!;
    defer entries.close();
    while let .some(item) := entries.next_visit() limit none {
        let visit := switch item {
            case .value(there): { there };
            case .error(.not_found(missing)): {
                log.debug("an entry went while its tree was searched", .{ root = path, path = missing.path });
                continue;
            };
            case .error(reason): { return .error(sweep.stopped_kept(reason, memory)); };
        };
        sweep.done(visit.path);
        if visit.kind != .file {
            continue;
        }
        for suffix in suffixes {
            if text.ends_with(visit.path, *suffix) {
                let kept := pushed(visit.path.copy(memory), path, .list)!;
                _ = pushed(found.push(kept), path, .list)!;
                break;
            }
        }
    }
    slice.sort(found.items, .some(scratch));
    return found.items;
};

/// A directory of a copy that is closed to others until all is in it.
const Closed := struct {
    path: String;
    permissions: u16;
};

/// What `copy_tree` keeps while it copies.
const Copying := struct {
    closed: list.DynamicArray(Closed);
    /// The directories that got a file, in the order they got them, each noted once for a run of files.
    parents: list.DynamicArray(String);
    takes_over: b8;
    durability: Durability;
};

/// Notes that a file was made in `directory`, for `directories_flush`.
const Copying.parent_note := fn(copying: *mut Copying, directory: String) -> Result(void, arena.OutOfMemory) {
    let count := copying.parents.items.count;
    if count > 0 and copying.parents.items[count - 1] == directory {
        return;
    }
    _ = copying.parents.push(directory)!;
};

/// Puts the names in each directory that got files on the disk, once each.
const Copying.directories_flush := fn(copying: *mut Copying) -> Result(void, Error) {
    slice.sort(copying.parents.items);
    for index in 0 .. copying.parents.items.count {
        let directory := copying.parents.items[index];
        if index > 0 and copying.parents.items[index - 1] == directory {
            continue;
        }
        directory_flush(directory)!;
    }
};

/// Copies a file, a link itself, or a directory with all under it, over what `destination` holds already and beside what
/// it holds else. A directory it makes is closed to others until the whole copy is there, and has the permissions of its
/// source from then on; one that was there keeps its own, so a private tree is private only in a new place. Each file
/// is copied as `copy` does it; a tree puts the names of each directory on the disk once at its end, and not after each
/// file.
///
/// It stops at the first failure, whose path is in `memory` as `walk`'s are, and tells how far it came. What it copied
/// until then stays, in directories that are still closed. A copy of a directory into itself is refused.
pub const copy_tree := fn(
    source: String,
    destination: String,
    memory: *mut arena.Arena,
    options: CopyOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(void, SweepError) {
    let mut copying: Copying = .{
        closed = .create(memory),
        parents = .create(memory),
        takes_over = options.takes_over,
        durability = if options.is_durable { .full } else { .none },
    };
    let status := information(source, .{ follows_links = false })!;
    Directory.create(paths.directory(destination))!;
    if status.kind != .directory {
        entry_copy(source, destination, &status, &mut copying, memory, site)!;
        return;
    }
    if options.is_durable {
        copying.durability = .contents;
    }

    let from := absolute(source, memory)!;
    directory_copy(destination, status.permissions, &mut copying)!;
    let to := absolute(destination, memory)!;
    if paths.contains(from, to) {
        let cause := "a directory cannot be copied into itself";
        return .error(.failed(.{ path = destination, operation = .directory_create, code = code.INVALID, cause }));
    }

    let mut sweep: Sweep = .{ root = source };
    let mut entries := walk(from, memory, site)!;
    defer entries.close();
    while let .some(item) := entries.next() limit none {
        switch item_copy(item, from, to, &mut copying, memory, site) {
            case .value(path): { sweep.done(path); };
            case .error(reason): { return .error(sweep.stopped(reason)); };
        }
    }
    if options.is_durable {
        if copying.directories_flush() is .error(reason) {
            return .error(sweep.stopped_by(reason));
        }
    }
    // The deepest first, since the source may be one that not even its owner may write.
    for index in 0 .. copying.closed.items.count {
        let directory := &copying.closed.items[copying.closed.items.count - 1 - index];
        if permissions_set(directory.path, directory.permissions) is .error(reason) {
            return .error(sweep.stopped_by(reason));
        }
    }
};

/// Copies what a walk of `from` gave to its place under `to`, and gives its path.
const item_copy := fn(
    item: Result(Entry, TreeError),
    from: String,
    to: String,
    copying: *mut Copying,
    memory: *mut arena.Arena,
    site: meta.Location,
) -> Result(String, TreeError) {
    let entry := item!;
    // The root of a drive ends in the separator that every other directory lacks.
    let skipped := if text.ends_with(from, paths.SEPARATOR) { from.count } else { from.count + 1 };
    let target := pushed(paths.join(memory, to, entry.path[skipped..]), entry.path, .directory_create)!;
    entry_copy(entry.path, target, &entry.information, copying, memory, site)!;
    return .value(entry.path);
};

const entry_copy := fn(
    source: String,
    destination: String,
    status: *Information,
    copying: *mut Copying,
    memory: *mut arena.Arena,
    site: meta.Location,
) -> Result(void, Error) {
    switch status.kind {
        case .file: {
            file_copy(source, destination, copying.takes_over, copying.durability, site)!;
            if copying.durability == .contents {
                pushed(copying.parent_note(paths.directory(destination)), destination, .directory_create)!;
            }
            return .value(.{});
        };
        case .directory: {
            return directory_copy(destination, status.permissions, copying);
        };
        case .link: {
            let target := link_read(source, memory)!;
            let created := link_create(destination, target);
            if not is_taken(&created) {
                return created;
            }
            remove(destination)!;
            return link_create(destination, target);
        };
        case .other: {
            // Reading a pipe or a device may never end, and what it gives is not what it is.
            return .error(failure(source, .open, code.NOT_SUPPORTED));
        };
    }
};

/// Makes a directory for the copy of one with `permissions`, or takes the one that is there.
const directory_copy := fn(path: String, permissions: u16, copying: *mut Copying) -> Result(void, Error) {
    let created := directory_make(path, PERMISSIONS_DIRECTORY_PRIVATE);
    if not is_taken(&created) {
        created!;
        _ = pushed(copying.closed.push(.{ path, permissions }), path, .directory_create)!;
        return;
    }
    if information(path)!.kind != .directory {
        return .error(failure(path, .directory_create, code.EXISTS));
    }
};

/// A path the system gave for `path`. One that is not UTF-8 cannot be a `String`.
const path_of := fn(bytes: Slice(*u8), path: String, operation: Operation) -> Result(String, Error) {
    let .value(found) := text.from_utf8(bytes) else {
        return .error(failure(path, operation, code.ILLEGAL_SEQUENCE));
    };
    return found;
};

// Linux.

const linux_handle := fn(file: *mut File) -> s32 {
    return convert.exact(s32, file.handle);
};

const linux_open := fn(_: *mut Table, path: String, options: OpenOptions) -> Result(File, Error) {
    let mut flags := switch options.access {
        case .read: { linux.READ };
        case .write: { linux.WRITE };
        case .read_write: { linux.READ_WRITE };
    };
    if options.creates or options.is_new {
        flags |= linux.CREATE;
    }
    if options.is_new {
        flags |= linux.EXCLUSIVE;
    }
    if options.truncates {
        flags |= linux.TRUNCATE;
    }
    if options.appends {
        flags |= linux.APPEND;
    }
    return .{ path, handle = answer(linux.open(path, flags, options.permissions), path, .open)! };
};

const linux_close := fn(_: *mut Table, file: *mut File) -> Result(void, Error) {
    let closed := linux.close_told(linux_handle(file));
    file.handle = -1;
    return answer(closed, file.path, .close);
};

const linux_read := fn(_: *mut Table, file: *mut File, into: Slice(*mut u8)) -> Result(u64, Error) {
    return answer(linux.read(linux_handle(file), into), file.path, .read);
};

const linux_write := fn(_: *mut Table, file: *mut File, bytes: Slice(*u8)) -> Result(u64, Error) {
    return answer(linux.write(linux_handle(file), bytes), file.path, .write);
};

const linux_read_at := fn(_: *mut Table, file: *mut File, into: Slice(*mut u8), offset: u64) -> Result(u64, Error) {
    return answer(linux.read_at(linux_handle(file), into, offset), file.path, .read);
};

const linux_write_at := fn(_: *mut Table, file: *mut File, bytes: Slice(*u8), offset: u64) -> Result(u64, Error) {
    return answer(linux.write_at(linux_handle(file), bytes, offset), file.path, .write);
};

const linux_seek := fn(_: *mut Table, file: *mut File, offset: s64, origin: Origin) -> Result(u64, Error) {
    let number: s32 = switch origin {
        case .start: { 0 };
        case .current: { 1 };
        case .end: { 2 };
    };
    return answer(linux.seek(linux_handle(file), offset, number), file.path, .seek);
};

const linux_truncate := fn(_: *mut Table, file: *mut File, size_bytes: u64) -> Result(void, Error) {
    return answer(linux.truncate(linux_handle(file), size_bytes), file.path, .truncate);
};

const linux_lock := fn(_: *mut Table, file: *mut File, waits: b8) -> Result(b8, Error) {
    return answer(linux.lock(linux_handle(file), waits), file.path, .lock);
};

const linux_unlock := fn(_: *mut Table, file: *mut File) -> Result(void, Error) {
    return answer(linux.unlock(linux_handle(file)), file.path, .lock);
};

const linux_range_lock := fn(
    _: *mut Table,
    file: *mut File,
    range: ByteRange,
    sharing: Sharing,
    waits: b8,
) -> Result(b8, Error) {
    return answer(
        linux.range_lock(linux_handle(file), range.start, range.count, sharing == .exclusive, waits),
        file.path,
        .lock,
    );
};

const linux_range_unlock := fn(_: *mut Table, file: *mut File, range: ByteRange) -> Result(void, Error) {
    return answer(linux.range_unlock(linux_handle(file), range.start, range.count), file.path, .lock);
};

const linux_flush := fn(_: *mut Table, file: *mut File) -> Result(void, Error) {
    return answer(linux.sync(linux_handle(file)), file.path, .flush);
};

const linux_file_information := fn(_: *mut Table, file: *mut File) -> Result(Information, Error) {
    let status := linux.file_status(linux_handle(file), context.environment.user_id);
    return linux_status_read(answer(status, file.path, .information)!);
};

const linux_information := fn(_: *mut Table, path: String, options: InformationOptions) -> Result(Information, Error) {
    let status := linux.status(path, options.follows_links, context.environment.user_id);
    return linux_status_read(answer(status, path, .information)!);
};

const linux_status_read := fn(status: linux.Status) -> Information {
    return .{
        kind = switch status.kind {
            case linux.MODE_REGULAR: { .file };
            case linux.MODE_DIRECTORY: { .directory };
            case linux.MODE_LINK: { .link };
            case _: { .other };
        },
        identity = .{ device = status.device, inode = status.inode },
        size_bytes = status.size,
        permissions = status.permissions,
        is_owned = status.is_owned,
        owner = .some(.{ user = status.user, group = status.group }),
        modified = linux_instant(status.modified),
        accessed = linux_instant(status.accessed),
        created = if let .some(created) := status.created { .some(linux_instant(created)) } else { .none },
    };
};

const linux_instant := fn(moment: linux.StatusTime) -> time.Instant {
    return time.Instant.from_unix(moment.seconds, moment.nanoseconds);
};

const linux_permissions_set := fn(_: *mut Table, path: String, permissions: u16) -> Result(void, Error) {
    return answer(linux.permissions_set(path, permissions), path, .permissions_set);
};

const linux_file_permissions_set := fn(_: *mut Table, file: *mut File, permissions: u16) -> Result(void, Error) {
    return answer(linux.file_permissions_set(linux_handle(file), permissions), file.path, .permissions_set);
};

const linux_file_owner_set := fn(_: *mut Table, file: *mut File, owner: Owner) -> Result(void, Error) {
    return answer(linux.file_owner_set(linux_handle(file), owner.user, owner.group), file.path, .owner_set);
};

const linux_modified_set := fn(_: *mut Table, path: String, modified: time.Instant) -> Result(void, Error) {
    let since := (modified - time.EPOCH).nanoseconds();
    // A time before the epoch has negative seconds and nanoseconds that still count forward.
    let seconds := math.div_floor(since, NANOSECONDS_PER_SECOND);
    let nanoseconds := convert.exact(u32, math.rem_floor(since, NANOSECONDS_PER_SECOND));
    return answer(linux.modified_set(path, seconds, nanoseconds), path, .modified_set);
};

const linux_absolute := fn(_: *mut Table, path: String, memory: *mut arena.Arena) -> Result(String, Error) {
    let mut room := meta.unwritten(linux.PathRoom);
    let bytes := answer(linux.absolute_room(path, &mut room), path, .absolute)!;
    return path_copy(bytes, path, .absolute, memory);
};

const linux_link_read := fn(_: *mut Table, path: String, memory: *mut arena.Arena) -> Result(String, Error) {
    let mut room := meta.unwritten(linux.PathRoom);
    let bytes := answer(linux.link_read_room(path, &mut room), path, .link_read)!;
    return path_copy(bytes, path, .link_read, memory);
};

const path_copy := fn(
    bytes: Slice(*u8),
    path: String,
    operation: Operation,
    memory: *mut arena.Arena,
) -> Result(String, Error) {
    return pushed(path_of(bytes, path, operation)!.copy(memory), path, operation);
};

const linux_link_create := fn(_: *mut Table, path: String, target: String) -> Result(void, Error) {
    return answer(linux.link_create(path, target), path, .link_create);
};

const linux_rename := fn(_: *mut Table, source: String, destination: String) -> Result(void, Error) {
    return answer(linux.rename(source, destination), source, .rename);
};

const linux_remove := fn(_: *mut Table, path: String) -> Result(void, Error) {
    return answer(linux.remove(path), path, .remove);
};

const linux_remove_tree := fn(_: *mut Table, path: String) -> Result(void, Error) {
    return answer(linux.tree_remove(path), path, .remove);
};

const linux_directory_create := fn(_: *mut Table, path: String, permissions: u16) -> Result(void, Error) {
    return answer(linux.directory_create(path, permissions), path, .directory_create);
};

const linux_directory_flush := fn(_: *mut Table, path: String) -> Result(void, Error) {
    return answer(linux.directory_sync(path), path, .flush);
};

/// The names of a directory as the system gave them, kept in an arena that does not outlive the call.
const Collected := struct {
    names: list.DynamicArray(Slice(*u8));
    /// What the system numbers each kind as, one for each name.
    kinds: list.DynamicArray(u8);
    /// What all the names come to.
    bytes_count: u64;
};

const linux_collect := fn(path: String, scratch: *mut arena.Arena) -> Result(Collected, Error) {
    let mut listing := answer(linux.Listing.open(path), path, .list)!;
    defer listing.close();
    let mut collected: Collected = .{ names = .create(scratch), kinds = .create(scratch), bytes_count = 0 };
    while let .some(record) := answer(listing.next_record(), path, .list)! limit none {
        let kept := pushed(scratch.copy(record.name), path, .list)!;
        _ = pushed(collected.names.push(kept), path, .list)!;
        _ = pushed(collected.kinds.push(record.kind), path, .list)!;
        collected.bytes_count += kept.count;
    }
    return collected;
};

/// Copies the names one behind the other into one block of `memory`, and sets `kept` to where each stands.
const Collected.names_keep := fn(
    collected: *Collected,
    kept: Slice(*mut Slice(*u8)),
    memory: *mut arena.Arena,
    path: String,
) -> Result(void, Error) {
    let bytes := pushed(memory.push_uninitialized(u8, collected.bytes_count), path, .list)!;
    let mut offset: u64 = 0;
    for index in 0 .. collected.names.items.count {
        let name := collected.names.items[index];
        let target := bytes[offset .. offset + name.count];
        storage.copy(target, name);
        kept[index] = target;
        offset += name.count;
    }
};

/// The names as one array in `memory`, with the bytes of all of them in one block behind it.
const Collected.names_array := fn(
    collected: *Collected,
    memory: *mut arena.Arena,
    path: String,
) -> Result(Slice(*Slice(*u8)), Error) {
    let count := collected.names.items.count;
    if count == 0 {
        let none: Slice(*Slice(*u8)) = .{};
        return none;
    }
    let names := pushed(memory.push_uninitialized(Slice(*u8), count), path, .list)!;
    collected.names_keep(names, memory, path)!;
    return names;
};

const linux_list := fn(_: *mut Table, path: String, memory: *mut arena.Arena) -> Result(Slice(*Slice(*u8)), Error) {
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let collected := linux_collect(path, scratch)!;
    return collected.names_array(memory, path);
};

const linux_list_kinds := fn(_: *mut Table, path: String, memory: *mut arena.Arena) -> Result(Slice(*Listed), Error) {
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let collected := linux_collect(path, scratch)!;
    let count := collected.names.items.count;
    if count == 0 {
        let none: Slice(*Listed) = .{};
        return none;
    }
    let kept := pushed(scratch.push_uninitialized(Slice(*u8), count), path, .list)!;
    collected.names_keep(kept, memory, path)!;
    let listed := pushed(memory.push_uninitialized(Listed, count), path, .list)!;
    for index in 0 .. count {
        listed[index] = .{ name = kept[index], kind = linux_kind(collected.kinds.items[index]) };
    }
    return listed;
};

/// The kind a directory record names, `.none` where the file system left it out.
const linux_kind := fn(number: u8) -> ?Kind {
    return switch number {
        case linux.KIND_UNKNOWN: { .none };
        case linux.KIND_DIRECTORY: { .some(.directory) };
        case linux.KIND_REGULAR: { .some(.file) };
        case linux.KIND_LINK: { .some(.link) };
        case _: { .some(.other) };
    };
};

const linux_copy_range := fn(_: *mut Table, target: *mut File, source: *mut File, count: u64) -> Result(?u64, Error) {
    let copied := answer(linux.range_copy(linux_handle(source), linux_handle(target), count), target.path, .write);
    switch copied {
        case .value(taken): { return .value(.some(taken)); };
        case .error(.failed(refusal)): {
            if linux.range_copy_is_unsupported(refusal.code) {
                return .value(.none);
            }
            return .error(.failed(refusal));
        };
        case .error(reason): { return .error(reason); };
    }
};

// Windows.

const windows_handle := fn(file: *mut File) -> u64 {
    return convert.exact(u64, file.handle);
};

const windows_open := fn(_: *mut Table, path: String, options: OpenOptions) -> Result(File, Error) {
    let opened := windows.open(
        path,
        .{
            reads = options.access != .write,
            writes = options.access != .read,
            creates = options.creates,
            is_new = options.is_new,
            truncates = options.truncates,
            is_private = (options.permissions & PERMISSIONS_OTHERS) == 0,
            is_read_only = (options.permissions & PERMISSIONS_WRITE_OWNER) == 0,
        },
    );
    return .{ path, handle = convert.exact(s64, answer(opened, path, .open)!), appends = options.appends };
};

const windows_close := fn(_: *mut Table, file: *mut File) -> Result(void, Error) {
    // What the system could not write it tells the user and not the program.
    windows.close(windows_handle(file));
    file.handle = -1;
};

const windows_read := fn(_: *mut Table, file: *mut File, into: Slice(*mut u8)) -> Result(u64, Error) {
    position_resolve(file)!;
    let count := answer(windows.read(windows_handle(file), into, file.position), file.path, .read)!;
    file.position += count;
    return count;
};

/// Reads the end of the file as the position, after a write at the end left it behind. A file that is not appended to
/// never needs it.
const position_resolve := fn(file: *mut File) -> Result(void, Error) {
    if not file.is_position_stale {
        return .value(.{});
    }
    file.position = answer(windows.size(windows_handle(file)), file.path, .seek)!;
    file.is_position_stale = false;
};

const windows_write := fn(_: *mut Table, file: *mut File, bytes: Slice(*u8)) -> Result(u64, Error) {
    let offset := if file.appends { windows.AT_END } else { file.position };
    let count := answer(windows.write(windows_handle(file), bytes, offset), file.path, .write)!;
    // Where the end is now another's writes may have moved, so it is asked for when the position is, if ever.
    if file.appends {
        file.is_position_stale = true;
    } else {
        file.position += count;
    }
    return count;
};

const windows_read_at := fn(_: *mut Table, file: *mut File, into: Slice(*mut u8), offset: u64) -> Result(u64, Error) {
    offset_check(file, offset, .read)!;
    return answer(windows.read(windows_handle(file), into, offset), file.path, .read);
};

const windows_write_at := fn(_: *mut Table, file: *mut File, bytes: Slice(*u8), offset: u64) -> Result(u64, Error) {
    offset_check(file, offset, .write)!;
    let place := if file.appends { windows.AT_END } else { offset };
    return answer(windows.write(windows_handle(file), bytes, place), file.path, .write);
};

/// The highest offsets have meanings of their own to the system, the end of the file among them.
const offset_check := fn(file: *File, offset: u64, operation: Operation) -> Result(void, Error) {
    if convert.checked(s64, offset) is .none {
        return .error(failure(file.path, operation, code.INVALID));
    }
};

const windows_seek := fn(_: *mut Table, file: *mut File, offset: s64, origin: Origin) -> Result(u64, Error) {
    // A pipe has no position, and the size is what says so. It is asked once for the origins that need no end, and for
    // `.end` each time, since the end moves.
    let mut end: u64 = 0;
    if origin == .end or not file.is_seekable {
        end = answer(windows.size(windows_handle(file)), file.path, .seek)!;
        file.is_seekable = true;
    }
    if origin == .current {
        position_resolve(file)!;
    }
    let start := switch origin {
        case .start: { 0 };
        case .current: { file.position };
        case .end: { end };
    };
    let moved := s128.(start) + s128.(offset);
    let .some(position) := convert.checked(s64, moved) else {
        return .error(failure(file.path, .seek, code.INVALID));
    };
    if position < 0 {
        return .error(failure(file.path, .seek, code.INVALID));
    }
    file.position = convert.exact(u64, position);
    file.is_position_stale = false;
    return file.position;
};

const windows_truncate := fn(_: *mut Table, file: *mut File, size_bytes: u64) -> Result(void, Error) {
    return answer(windows.truncate(windows_handle(file), size_bytes), file.path, .truncate);
};

const windows_lock := fn(table: *mut Table, file: *mut File, waits: b8) -> Result(b8, Error) {
    return windows_range_lock(table, file, WINDOWS_LOCK, .exclusive, waits);
};

const windows_unlock := fn(table: *mut Table, file: *mut File) -> Result(void, Error) {
    return windows_range_unlock(table, file, WINDOWS_LOCK);
};

const windows_range_lock := fn(
    _: *mut Table,
    file: *mut File,
    range: ByteRange,
    sharing: Sharing,
    waits: b8,
) -> Result(b8, Error) {
    return answer(
        windows.range_lock(windows_handle(file), range.start, range.count, sharing == .exclusive, waits),
        file.path,
        .lock,
    );
};

const windows_range_unlock := fn(_: *mut Table, file: *mut File, range: ByteRange) -> Result(void, Error) {
    return answer(windows.range_unlock(windows_handle(file), range.start, range.count), file.path, .lock);
};

const windows_flush := fn(_: *mut Table, file: *mut File) -> Result(void, Error) {
    return answer(windows.sync(windows_handle(file)), file.path, .flush);
};

const windows_file_information := fn(_: *mut Table, file: *mut File) -> Result(Information, Error) {
    return windows_status_read(answer(windows.file_status(windows_handle(file)), file.path, .information)!);
};

const windows_information := fn(
    _: *mut Table,
    path: String,
    options: InformationOptions,
) -> Result(Information, Error) {
    return windows_status_read(
        answer(windows.status(path, options.follows_links, options.reads_access), path, .information)!,
    );
};

const windows_status_read := fn(status: windows.Status) -> Information {
    let is_directory := status.kind == .directory;
    let mut permissions := if is_directory { PERMISSIONS_DIRECTORY_PRIVATE } else { PERMISSIONS_FILE_PRIVATE };
    if status.rights.is_read_by_others {
        permissions |= PERMISSIONS_READ_OTHERS;
        if is_directory {
            permissions |= PERMISSIONS_ENTER_OTHERS;
        }
    }
    if status.rights.is_written_by_others {
        permissions |= PERMISSIONS_WRITE_OTHERS;
    }
    if status.is_read_only {
        permissions &= ~PERMISSIONS_WRITE;
    }
    return .{
        kind = switch status.kind {
            case .file: { .file };
            case .directory: { .directory };
            case .link: { .link };
            case .other: { .other };
        },
        identity = .{ device = status.volume, inode = status.index },
        size_bytes = status.size,
        permissions,
        is_owned = status.rights.is_owned,
        owner = .none,
        modified = time.EPOCH + time.nanoseconds(status.modified.or(0)),
        accessed = time.EPOCH + time.nanoseconds(status.accessed.or(0)),
        created = if let .some(created) := status.created { .some(
            time.EPOCH + time.nanoseconds(created),
        ) } else { .none },
    };
};

const windows_permissions_set := fn(_: *mut Table, path: String, permissions: u16) -> Result(void, Error) {
    let is_private := (permissions & PERMISSIONS_OTHERS) == 0;
    let is_read_only := (permissions & PERMISSIONS_WRITE_OWNER) == 0;
    return answer(windows.permissions_set(path, is_private, is_read_only), path, .permissions_set);
};

const windows_file_permissions_set := fn(_: *mut Table, file: *mut File, permissions: u16) -> Result(void, Error) {
    let is_private := (permissions & PERMISSIONS_OTHERS) == 0;
    let is_read_only := (permissions & PERMISSIONS_WRITE_OWNER) == 0;
    let done := windows.file_permissions_set(windows_handle(file), is_private, is_read_only);
    return answer(done, file.path, .permissions_set);
};

const windows_file_owner_set := fn(_: *mut Table, file: *mut File, _: Owner) -> Result(void, Error) {
    return .error(failure(file.path, .owner_set, code.NOT_SUPPORTED));
};

const windows_modified_set := fn(_: *mut Table, path: String, modified: time.Instant) -> Result(void, Error) {
    return answer(windows.modified_set(path, (modified - time.EPOCH).nanoseconds()), path, .modified_set);
};

const windows_absolute := fn(_: *mut Table, path: String, memory: *mut arena.Arena) -> Result(String, Error) {
    return path_of(answer(windows.absolute(path, memory), path, .absolute)!, path, .absolute);
};

const windows_link_read := fn(_: *mut Table, path: String, memory: *mut arena.Arena) -> Result(String, Error) {
    return path_of(answer(windows.link_read(path, memory), path, .link_read)!, path, .link_read);
};

const windows_link_create := fn(_: *mut Table, path: String, target: String) -> Result(void, Error) {
    return answer(windows.link_create(path, target), path, .link_create);
};

const windows_rename := fn(_: *mut Table, source: String, destination: String) -> Result(void, Error) {
    return answer(windows.rename(source, destination), source, .rename);
};

const windows_remove := fn(_: *mut Table, path: String) -> Result(void, Error) {
    return answer(windows.remove(path), path, .remove);
};

const windows_remove_tree := fn(_: *mut Table, path: String) -> Result(void, Error) {
    return answer(windows.tree_remove(path), path, .remove);
};

const windows_directory_create := fn(_: *mut Table, path: String, permissions: u16) -> Result(void, Error) {
    let is_private := (permissions & PERMISSIONS_OTHERS) == 0;
    return answer(windows.directory_create(path, is_private), path, .directory_create);
};

const windows_directory_flush := fn(_: *mut Table, path: String) -> Result(void, Error) {
    return answer(windows.directory_sync(path), path, .flush);
};

const windows_list := fn(_: *mut Table, path: String, memory: *mut arena.Arena) -> Result(Slice(*Slice(*u8)), Error) {
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let mut listing := answer(windows.Listing.open(path, scratch), path, .list)!;
    defer listing.close();
    // Windows tells no kinds here, so `kinds` stays empty.
    let mut collected: Collected = .{ names = .create(scratch), kinds = .create(scratch), bytes_count = 0 };
    while let .some(name) := answer(listing.next(), path, .list)! limit none {
        let kept := answer(windows_code.wide_bytes(scratch, name), path, .list)!;
        _ = pushed(collected.names.push(kept), path, .list)!;
        collected.bytes_count += kept.count;
    }
    return collected.names_array(memory, path);
};
