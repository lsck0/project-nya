//! What goes wrong with a database, sorted by what a caller can do about it.
scope failure;

const convert := scope "std/convert";
const sqlite := scope "sqlite";
const meta := scope "std/meta";
const storage := scope "std/memory";
const text := scope "std/text";
const time := scope "std/time";

/// The bytes kept of SQLite's message.
pub const MESSAGE_BYTES_MAX: u64 = 192;

/// Who has a lock: the place that took it, on the thread of that index, `context.clock.elapsed()` when it began.
pub const Holder := struct {
    site: meta.Location = meta.zero(meta.Location);
    thread: u32 = 0;
    since: time.Duration = .{};
};

pub const Failure := struct {
    /// SQLite's extended result code.
    code: s32;
    /// The byte in the query the message is about.
    offset: ?u64 = .none;
    message_bytes: u8[MESSAGE_BYTES_MAX] = .{};
    message_count: u64 = 0;
    /// Who held the lock a `busy` one waited for in vain, always a connection of this program. The message names it too.
    holder: ?Holder = .none;
};

pub const Failure.exit_code: u8 = 74;

/// SQLite's own words, or this module's. They name tables, columns, files and places in the program. SQLite quotes what
/// was bound in some of its own, so once a statement has values they are taken only where they cannot, by `of_values`.
pub const Failure.message := fn(failure: *Failure) -> String {
    return .{ start = &failure.message_bytes[0], count = failure.message_count };
};

pub const ConstraintKind := enum u8 {
    unique;
    primary_key;
    foreign_key;
    not_null;
    check;
    other;
};

pub const Constraint := struct {
    kind: ConstraintKind;
    failure: Failure;
};

pub const Constraint.exit_code: u8 = 65;

pub const Error := union {
    /// The path leads nowhere, or the file is missing and `creates` is off.
    not_found: Failure;
    /// A file that cannot be written, belongs to another user or lies where a restore keeps its own, or SQL this
    /// connection may not run.
    refused: Failure;
    /// Another connection held the lock longer than `busy_timeout`.
    busy: Failure;
    /// The key is wrong, or the file is encrypted and none was given, or it never was a database.
    wrong_key: Failure;
    corrupt: Failure;
    disk_full: Failure;
    failed_io: Failure;
    constraint: Constraint;
    /// Somebody stopped it with `Database.statement_stop`, or it was open beside what was stopped.
    stopped: Failure;
    /// SQL that does not parse or names nothing, or values that do not fit it.
    invalid: Failure;
    out_of_memory;
};

/// The failure inside, `.none` for a full memory.
pub const Error.failure := fn(problem: *Error) -> ?*Failure {
    return switch problem {
        case .not_found(found), .refused(found), .busy(found), .wrong_key(found), .corrupt(found), .disk_full(found),
            .failed_io(found), .invalid(found), .stopped(found): { found };
        case .constraint(broken): { &broken.failure };
        case .out_of_memory: { .none };
    };
};

pub const Error.reason := fn(problem: *Error) -> String {
    return if let .some(found) := problem.failure() { found.message() } else { "out of memory" };
};

/// The code without what the extended one adds.
const primary := fn(code: s32) -> u32 {
    return convert.exact(u32, code) % 256;
};

pub const is_code := fn(code: s32, wanted: c_int) -> b8 {
    return primary(code) == convert.exact(u32, wanted);
};

/// The error for a result code of SQLite with its message.
pub const create := fn(answer: c_int, message: String, offset: ?u64 = .none) -> Error {
    let mut failure: Failure = .{ code = convert.exact(s32, answer), offset };
    let kept := text.truncate(message, MESSAGE_BYTES_MAX).bytes();
    storage.copy(failure.message_bytes[0 .. kept.count], kept);
    failure.message_count = kept.count;

    let code := failure.code;
    if is_code(code, sqlite.SQLITE_NOMEM) {
        return .out_of_memory;
    }
    if is_code(code, sqlite.SQLITE_CONSTRAINT) {
        return .constraint(.{ kind = constraint_kind(answer), failure });
    }
    if is_code(code, sqlite.SQLITE_CANTOPEN) or is_code(code, sqlite.SQLITE_NOTFOUND) {
        return .not_found(failure);
    }
    if is_code(code, sqlite.SQLITE_PERM) or is_code(code, sqlite.SQLITE_AUTH) or is_code(code, sqlite.SQLITE_READONLY) {
        return .refused(failure);
    }
    if is_code(code, sqlite.SQLITE_BUSY) or is_code(code, sqlite.SQLITE_LOCKED) {
        return .busy(failure);
    }
    if is_code(code, sqlite.SQLITE_NOTADB) {
        return .wrong_key(failure);
    }
    if is_code(code, sqlite.SQLITE_CORRUPT) {
        return .corrupt(failure);
    }
    if is_code(code, sqlite.SQLITE_FULL) {
        return .disk_full(failure);
    }
    if is_code(code, sqlite.SQLITE_IOERR) {
        return .failed_io(failure);
    }
    if is_code(code, sqlite.SQLITE_INTERRUPT) {
        return .stopped(failure);
    }
    return .invalid(failure);
};

const constraint_kind := fn(answer: c_int) -> ConstraintKind {
    if answer == sqlite.SQLITE_CONSTRAINT_UNIQUE or answer == sqlite.SQLITE_CONSTRAINT_ROWID {
        return .unique;
    }
    if answer == sqlite.SQLITE_CONSTRAINT_PRIMARYKEY {
        return .primary_key;
    }
    if answer == sqlite.SQLITE_CONSTRAINT_FOREIGNKEY {
        return .foreign_key;
    }
    if answer == sqlite.SQLITE_CONSTRAINT_NOTNULL {
        return .not_null;
    }
    if answer == sqlite.SQLITE_CONSTRAINT_CHECK {
        return .check;
    }
    return .other;
};

/// Text SQLite hands out, empty for none and cut before a byte that is no UTF-8.
pub const text_of := fn(pointer: ?*u8) -> String {
    let .some(start) := pointer else {
        return "";
    };
    return switch text.from_c(start) {
        case .value(whole): { whole };
        case .error(.invalid_utf8(count)): { .{ start, count } };
    };
};

/// The error the last call on `handle` ended with.
pub const of_handle := fn(handle: *mut sqlite.sqlite3, answer: c_int) -> Error {
    let offset := convert.checked(u64, convert.exact(s64, sqlite.sqlite3_error_offset(handle)));
    return create(answer, text_of(sqlite.sqlite3_errmsg(handle)), offset);
};

/// The same with SQLite's general words for the code alone.
pub const of_code := fn(answer: c_int) -> Error {
    return create(answer, text_of(sqlite.sqlite3_errstr(answer)));
};

/// The error of a statement with bound values. SQLite's message may quote one, as for a search that does not parse. Those
/// of the constraints it checks itself name the column or the check alone.
pub const of_values := fn(handle: *mut sqlite.sqlite3, answer: c_int) -> Error {
    let names_columns_only := constraint_kind(answer) != .other;
    return if names_columns_only { of_handle(handle, answer) } else { of_code(answer) };
};

/// The error for a lock that `holder` has had for `held`.
pub const of_lock := fn(answer: c_int, holder: Holder, held: time.Duration) -> Error {
    let words := text_of(sqlite.sqlite3_errstr(answer));
    let site := holder.site;
    let mut problem := create(answer, f"{words}, for {held} by {site.file}:{site.line} on thread {holder.thread}");
    if let .busy(failure) := &mut problem {
        failure.holder = .some(holder);
    }
    return problem;
};
