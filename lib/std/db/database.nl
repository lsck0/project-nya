//! One database file and what its connections share: the lock that keeps other programs out, the key, the log of
//! statements and the notices of what was committed.
scope database;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const connection := scope "std/db/connection";
const crypto := scope "std/crypto";
const failure := scope "std/db/failure";
const file := scope "std/file";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const notice := scope "std/db/notice";
const paths := scope "std/path";
const record := scope "std/db/record";
const sqlite := scope "sqlite";
const storage := scope "std/db/storage";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";

/// SQLCipher's raw key, 256 bits nobody could guess, never a password.
pub const KEY_BYTES: u64 = 32;

pub const IN_MEMORY := ":memory:";

const LOCK_SLEEP_MAX: time.Duration = time.milliseconds(10);

/// Where SQLite's file header says how the file is written, 2 for a write-ahead log.
const HEADER_WRITTEN_AS: u64 = 18;

/// What a copy is called until it is whole.
pub const PART_ENDING := ".part";

/// What a restore keeps beside the database: the copy while it is written and read, the copy once it is whole, and the
/// marker that says of which file it is so. Whole and marked, the copy is the database, and whoever opens it next ends
/// the restore. A file called so by anybody else fits no marker, and nothing is done to it.
pub const RESTORE_PART_ENDING := ".nya-restore-part";
pub const RESTORE_ENDING := ".nya-restore";
pub const RESTORE_MARKER_ENDING := ".nya-restore-marker";

/// What every database begins with, unless it is encrypted, and none is shorter.
pub const HEADER_BYTES: u64 = 100;

const MARKER_BYTES_MAX: u64 = 96;

/// The database's own files, which nobody else may have put there.
const ENDINGS: Slice(*String) = .{
    "",
    "-wal",
    "-shm",
    "-journal",
    PART_ENDING,
    RESTORE_PART_ENDING,
    RESTORE_ENDING,
    RESTORE_MARKER_ENDING,
};

pub const Journal := enum u8 {
    /// A writer and any number of readers at once.
    write_ahead;
    /// One file at rest, for a medium that takes no second one.
    rollback;
};

pub const Synchronous := enum u8 {
    /// A power loss may take the last commits, never the file.
    normal;
    /// A commit that returned is on the disk.
    full;
};

pub const Options := struct {
    /// Encrypts the file. It is copied, so the caller may destroy its own.
    key: ?*crypto.Secret(KEY_BYTES) = .none;
    /// Makes the file when it is missing, for its owner alone.
    creates: b8 = true;
    journal: Journal = .write_ahead;
    /// `.none` is `normal` with a write-ahead journal and `full` with a rollback one.
    synchronous: ?Synchronous = .none;
    /// How long a statement waits for another connection's lock. Zero fails at once.
    busy_timeout: time.Duration = time.seconds(5);
    /// For each connection.
    cache_bytes: u64 = 16777216;
    /// A statement that runs longer is listed in `context.live` while it does and logged with its plan.
    slow_query: time.Duration = time.milliseconds(100);
    /// Lets SQL define functions with `define` and run text with `eval`. Never for a database that runs others' text.
    is_privileged: b8 = false;
};

/// Its first three numbers are `storage`'s.
const DATABASE: live.Kind = .{
    name = "database",
    numbers = .{
        .{ name = "read", unit = .bytes },
        .{ name = "written", unit = .bytes },
        .{ name = "flushes" },
        .{ name = "connections" },
        .{ name = "statements" },
        .{ name = "slow statements" },
        .{ name = "failed statements" },
        .{ name = "commits" },
        .{ name = "rollbacks" },
        .{ name = "waited for locks", unit = .nanoseconds },
        .{ name = "log", unit = .count },
    },
};
pub const CONNECTIONS: u64 = 3;
pub const STATEMENTS: u64 = 4;
pub const SLOW: u64 = 5;
pub const FAILED: u64 = 6;
pub const COMMITS: u64 = 7;
pub const ROLLBACKS: u64 = 8;
pub const WAITED: u64 = 9;
/// Pages in the write-ahead log after the last commit.
pub const LOG_PAGES: u64 = 10;

@synchronizes
pub const State := struct {
    store: storage.Store;
    /// Absolute, or `IN_MEMORY`.
    path: String;
    path_text: *u8;
    vfs_name: *u8;
    options: Options;
    /// Filled where the file is encrypted.
    key: crypto.Secret(KEY_BYTES) = .{};
    /// Held open for its lock against other programs, `.none` in memory.
    lock_file: ?file.File = .none;
    connection_count: atomic.Atomic(u32) = .{};
    /// Guards the list of the open connections, and each of them against its closing while another thread stops it.
    guard: thread.Lock;
    connections: ?*mut connection.State = .none;
    records: record.Log;
    notices: notice.Notices;
    object: live.Object;
    is_open: b8 = true;
};

/// A database every thread may use. A copy is the same one, and whoever opened it closes it once, after its
/// connections. Its state lives in the memory `open` was given.
@synchronizes
pub const Database := struct {
    state: *mut State;
};

/// Opens the file at `path` and keeps every other program from it that uses SQLite, the `sqlite3` tool among them; one
/// that uses it already makes this `busy`, and so does a second `Database` on the file in this one: share the first.
///
/// A file this program may only read is kept from every program that would write it, and is `refused` where it has a
/// write-ahead log, whose index another program could not share: look into a copy made with `Connection.backup`.
///
/// `":memory:"` is a database without a file, for one connection. A wrong key shows at `connect`.
pub const Database.open := fn(
    path: String,
    options: Options = .{},
    memory: *mut arena.Arena = context.allocator,
    site: meta.Location = meta.caller(),
) -> Result(Database, failure.Error) {
    if path.count == 0 {
        return .error(failure.create(sqlite.SQLITE_CANTOPEN, "the database's path is empty"));
    }
    let is_memory := path == IN_MEMORY;
    let absolute := if is_memory { path.copy(memory)! } else { file_prepare(path, options, memory)! };
    let mut lock_file: ?file.File = .none;
    if not is_memory {
        files_check(absolute)!;
        lock_file = .some(
            file_lock(absolute, options.busy_timeout, if options.key is .some(_) { .encrypted } else { .clear })!,
        );
    }
    defer(.error) file_unlock(&mut lock_file);
    let mut identity: file.Identity = .{ device = 0, inode = 0 };
    if let .some(locked) := &mut lock_file {
        let status := locked.information().map_error(
            fn(problem) from_file(problem, "the database's file cannot be looked at"),
        )!;
        identity = status.identity;
    }

    let state := memory.push_uninitialized(State, 1)!.start;
    let object := context.live.open(&DATABASE, absolute, site);
    defer(.error) context.live.close(object);
    // The address tells two databases of one program apart, and only SQLite reads it.
    let vfs_name := text.c_string(memory, f"nya-{meta.address(state)}")!;
    let path_text := text.c_string(memory, absolute)!;
    state.store.start(absolute, identity, vfs_name, object)!;
    state.path = absolute;
    state.path_text = path_text;
    state.vfs_name = vfs_name;
    state.options = options;
    state.options.key = .none;
    state.key = .{};
    if let .some(key) := options.key {
        state.key.set("database key", key.view(), site);
    }
    state.lock_file = lock_file;
    state.connection_count = .{};
    state.guard = thread.Lock.create("database connections", site);
    state.connections = .none;
    state.records = record.Log.create(options.slow_query);
    state.notices = notice.Notices.create();
    state.object = object;
    state.is_open = true;
    log.info(
        "database opened",
        .{ path = absolute, is_encrypted = options.key is .some(_), journal = options.journal },
    );
    return Database.{ state };
};

/// Every connection, writer and statement must be closed before.
#resource.Release
pub const Database.close := fn(database: Database, site: meta.Location = meta.caller()) {
    let state := database.state;
    if not context.live.close(state.object, site) or not state.is_open {
        return;
    }
    let left := state.connection_count.load(.acquire);
    meta.check(left == 0, .assert, "a database closes while a connection to it is open");
    state.is_open = false;
    state.guard.destroy();
    state.notices.close();
    state.records.destroy();
    state.store.stop();
    state.key.destroy();
    file_unlock(&mut state.lock_file);
    log.info("database closed", .{ path = state.path });
};

pub const Database.path := fn(database: Database) -> String {
    return database.state.path;
};

/// Its place in `context.live`, to link another object to.
pub const Database.object := fn(database: Database) -> live.Object {
    return database.state.object;
};

/// A connection for the calling thread. Its state lives in `memory`, so it is there until that arena is reset.
pub const Database.connect := fn(
    database: Database,
    memory: *mut arena.Arena = context.allocator,
    site: meta.Location = meta.caller(),
) -> Result(connection.Connection, failure.Error) {
    return connection.create(database.state, .{}, memory, site);
};

/// The last statements of every connection, the newest first, as many as `out` holds.
pub const Database.records := fn(database: Database, out: Slice(*mut record.Record)) -> Slice(*record.Record) {
    return database.state.records.read(out);
};

/// Stops what a connection does now, from any thread: a statement of it that runs or waits for a lock fails with
/// `stopped`, a copy it makes with `backup` too, and so does the next `next` of one still open. A write stopped inside a
/// transaction undoes all of it, so one of a `Writer` fails with every write of its batch. A connection that does
/// nothing is left as it is. False when no open connection of this database is `object`, which
/// `context.live` lists and `Connection.object` gives; a listed query or copy names its connection.
pub const Database.statement_stop := fn(database: Database, object: live.Object) -> b8 {
    let state := database.state;
    state.guard.acquire();
    defer state.guard.release();
    let mut next := state.connections;
    while let .some(open) := next limit none {
        if open.object == object {
            _ = open.stops.add(1, .release);
            sqlite.sqlite3_interrupt(open.handle);
            log.warn("a database connection was told to stop", .{ path = state.path });
            return true;
        }
        next = open.next;
    }
    return false;
};

pub const State.connection_add := fn(state: *mut State, open: *mut connection.State) {
    state.guard.acquire();
    defer state.guard.release();
    open.next = state.connections;
    state.connections = .some(open);
};

/// After this no other thread stops the connection, so it may close.
pub const State.connection_remove := fn(state: *mut State, closing: *mut connection.State) {
    state.guard.acquire();
    defer state.guard.release();
    let mut link := &mut state.connections;
    while let .some(open) := *link limit none {
        if meta.same(open, closing) {
            *link = closing.next;
            return;
        }
        link = &mut open.next;
    }
};

pub const Database.slow_query_set := fn(database: Database, longest: time.Duration) {
    database.state.records.slow_set(longest);
};

/// Committed changes from now on, for one thread to read.
pub const Database.subscribe := fn(database: Database) -> Result(notice.Subscription, failure.Error) {
    return notice.subscribe(&mut database.state.notices)!;
};

pub const sqlite_version := fn() -> String {
    return failure.text_of(sqlite.sqlite3_libversion());
};

/// The version of `sqlite-vec`, as `v0.1.9`.
pub const vector_version := fn() -> String {
    return sqlite.SQLITE_VEC_VERSION;
};

// Opening the file.

pub const from_file := fn(problem: file.Error, message: String) -> failure.Error {
    return switch problem {
        case .not_found(_) { failure.create(sqlite.SQLITE_CANTOPEN, message) }
        case .failed(_) { failure.create(sqlite.SQLITE_IOERR, message) }
    };
};

/// Makes the file where it is missing and gives its path from the root.
pub const file_prepare := fn(
    path: String,
    options: Options,
    memory: *mut arena.Arena,
) -> Result(String, failure.Error) {
    if not file.exists(path).map_error(fn(problem) from_file(problem, "the database cannot be looked at"))! {
        if not options.creates {
            return .error(failure.create(sqlite.SQLITE_CANTOPEN, "there is no database, and `creates` is off"));
        }
        let made := file.File.open(
            path,
            .{ access = .read_write, creates = true, is_new = true, permissions = storage.PERMISSIONS },
        );
        if let .value(opened) := made {
            let mut unused := opened;
            unused.close();
        } else if not file.exists(path).or(false) {
            // Another program making it first is as good.
            return .error(failure.create(sqlite.SQLITE_CANTOPEN, "the database cannot be created"));
        }
    }
    return file.absolute(path, memory).map_error(
        fn(problem) from_file(problem, "the database's path does not resolve"),
    );
};

/// Refuses a file of another user in a directory others write to, a link too: whoever put it there first would read
/// and write this program's data. A file in a directory of its own is taken, as a container's volume has any owner.
pub const files_check := fn(path: String) -> Result(void, failure.Error) {
    let .value(parent) := file.information(paths.directory(path)) else {
        return .error(failure.create(sqlite.SQLITE_CANTOPEN, "the database's directory cannot be read"));
    };
    if not parent.is_writable_by_others() {
        return .value;
    }
    for ending in ENDINGS {
        let beside := f"{path}{*ending}";
        switch file.information(beside, .{ follows_links = false }) {
            case .value(status) if not status.is_owned {
                log.error("a database file belongs to another user", .{ path = beside });
                return .error(
                    failure.create(
                        sqlite.SQLITE_PERM,
                        "a file of the database belongs to another user, in a directory others write to",
                    ),
                );
            }
            case .value(_), .error(.not_found(_)) {}
            case .error(.failed(_)) {
                return .error(failure.create(sqlite.SQLITE_IOERR, "who owns the database cannot be read"));
            }
        }
    }
};

/// Closes the file, which gives its lock back. Once is enough, and a second time does nothing.
pub const file_unlock := fn(lock_file: *mut ?file.File) {
    if let .some(locked) := lock_file {
        locked.close();
        *lock_file = .none;
    }
};

pub const read_only_refused := fn() -> failure.Error {
    return failure.create(
        sqlite.SQLITE_READONLY,
        "a database with a write-ahead log cannot be open for reading only; read a copy made with `Connection.backup`",
    );
};

/// What a locked file is for, which says what is to be done with one that this program may only read.
pub const LockUse := enum u8 {
    /// Its header tells whether it has a write-ahead log.
    clear;
    /// Its header is hidden, and the first connection asks SQLite.
    encrypted;
    /// It is replaced, which takes the right to write it.
    restore;
};

/// Opens the file with the lock that keeps other programs out until it is closed. It ends a restore that a crash cut
/// short, and refuses what only looks like one.
pub const file_lock := fn(path: String, timeout: time.Duration, use: LockUse) -> Result(file.File, failure.Error) {
    let started := context.clock.elapsed();
    let mut pause := time.microseconds(100);
    loop limit none {
        // The lock that keeps others out needs a file open for writing.
        let writable := file.File.open(path, .{ access = .read_write });
        let sharing: file.Sharing = if writable is .value(_) { .exclusive } else { .shared };
        let either := if writable is .value(_) { writable } else { file.File.open(path) };
        let mut held: ?file.File = .some(
            either.map_error(fn(problem) from_file(problem, "the database cannot be opened"))!,
        );
        defer(.error) file_unlock(&mut held);
        let .some(opened) := &mut held else {
            unreachable("it was opened just now");
        };
        let is_held := storage.program_lock_try(opened, sharing).map_error(
            fn(problem) from_file(problem, "the database cannot be locked"),
        )!;
        if is_held and file_settle(&mut held, path, sharing)! {
            if sharing == .shared {
                read_only_check(opened, use)!;
                log.info("a database is open for reading only", .{ path });
            }
            return *opened;
        }
        if not is_held and context.clock.elapsed() - started >= timeout {
            return .error(lock_missed(path, timeout));
        }
        file_unlock(&mut held);
        if not is_held {
            context.clock.sleep(pause);
            pause = math.min(pause * 2, LOCK_SLEEP_MAX);
        }
    }
};

/// False when the locked file is not, or no more, the one at the path, so the lock keeps nobody from that one.
const file_settle := fn(held: *mut ?file.File, path: String, sharing: file.Sharing) -> Result(b8, failure.Error) {
    let .some(opened) := held else {
        return false;
    };
    let locked := opened.information().map_error(
        fn(problem) from_file(problem, "the database's file cannot be looked at"),
    )!;
    let named := file.information(path).map_error(
        fn(problem) from_file(problem, "the database's file cannot be looked at"),
    )!;
    if locked.identity != named.identity {
        return false;
    }
    // Now that nobody can put another file in its place unseen, and before anything beside it is believed.
    files_check(path)!;
    let copy := f"{path}{RESTORE_ENDING}";
    switch file.information(copy, .{ follows_links = false }) {
        case .value(_) {}
        case .error(.not_found(_)) {
            if sharing == .exclusive {
                // Left by a crash before the copy had its name, or after the restore was over.
                marker_remove(path);
            }
            return true;
        }
        case .error(.failed(_)) {
            return .error(failure.create(sqlite.SQLITE_IOERR, "the database's directory cannot be read"));
        }
    }
    let wanted := marker_text(copy)!;
    let is_ours := if let .some(words) := wanted { marker_holds(path, words)! } else { false };
    if not is_ours {
        // The marker fits no more either when the directory was copied elsewhere in the middle of a restore. The old
        // log may be gone by then, and this file be the only whole database.
        log.error(
            "a file lies where a restore keeps its copy, and no marker fits it; it may be the only whole database",
            .{ path = copy },
        );
        return .error(
            failure.create(sqlite.SQLITE_PERM, f"no restore left this file as it is; move it away but keep it: {copy}"),
        );
    }
    if sharing == .shared {
        return .error(
            failure.create(sqlite.SQLITE_READONLY, "a restore was cut short, and this program may not write to end it"),
        );
    }
    log.warn("a restore that was cut short goes on", .{ path });
    restore_finish(path, held).map_error(fn(unfinished) unfinished.reason)!;
    return false;
};

/// What the marker of a restore says about the copy at `copy_path`, `.none` where that is no file, or too short for a
/// database. The device is left out, since some systems number theirs anew at each start.
pub const marker_text := fn(copy_path: String) -> Result(?String, failure.Error) {
    let status := file.information(copy_path, .{ follows_links = false }).map_error(
        fn(problem) from_file(problem, "the copy that is restored cannot be looked at"),
    )!;
    if status.kind != .file or status.size_bytes < HEADER_BYTES {
        return .value(.none);
    }
    return .value(.some(f"nya restore\nfile {status.identity.inode}\nbytes {status.size_bytes}\n"));
};

const marker_holds := fn(path: String, words: String) -> Result(b8, failure.Error) {
    let mut opened := switch file.File.open(f"{path}{RESTORE_MARKER_ENDING}") {
        case .value(found) { found }
        case .error(.not_found(_)) { return false; }
        case .error(.failed(_)) {
            return .error(failure.create(sqlite.SQLITE_IOERR, "the marker of a restore cannot be read"));
        }
    };
    defer opened.close();
    let mut found: u8[MARKER_BYTES_MAX] = .{};
    let count := opened.read_at(found[..], 0).map_error(
        fn(problem) from_file(problem, "the marker of a restore cannot be read"),
    )!;
    return text.from_utf8(found[..count]).or("") == words;
};

pub const marker_remove := fn(path: String) {
    let marker := f"{path}{RESTORE_MARKER_ENDING}";
    if let .error(.failed(problem)) := file.remove(marker) {
        log.warn("the marker of a restore stays", .{ path = marker, reason = problem.reason() });
    }
};

/// A restore that did not come to its end.
pub const Unfinished := struct {
    reason: failure.Error;
    /// Something of the old database is gone, so it can only go on.
    has_begun: b8;
};

/// Puts the whole and marked copy in the place of the database. The logs of the old one go first: beside the new one
/// they would be written into it. A crash between any two steps leaves the copy, and the next `file_lock` goes on.
///
/// `held` is the old file with its lock.
pub const restore_finish := fn(path: String, held: *mut ?file.File) -> Result(void, Unfinished) {
    let mut has_begun := false;
    for ending in .{ "-wal", "-journal", "-shm" } {
        switch file.remove(f"{path}{ending}") {
            case .value(_) { has_begun = true; }
            case .error(.not_found(_)) {}
            case .error(.failed(_)) {
                let reason := failure.create(sqlite.SQLITE_IOERR, "the log of the database that is replaced stays");
                return .error(.{ reason, has_begun });
            }
        }
    }
    directory_flush(path).map_error(fn[has_begun](reason) Unfinished.{ reason, has_begun })!;
    let copy := f"{path}{RESTORE_ENDING}";
    if file.rename(copy, path) is .error(_) {
        // Some file systems of Windows replace only a file that nobody has open. Whoever takes the lock meanwhile finds
        // the copy and ends the restore, so one that is gone has its place.
        file_unlock(held);
        if let .error(.failed(_)) := file.rename(copy, path) {
            let reason := failure.create(sqlite.SQLITE_IOERR, "the copy cannot be put in the place of the database");
            return .error(.{ reason, has_begun = true });
        }
    }
    directory_flush(path).map_error(fn(reason) Unfinished.{ reason, has_begun = true })!;
    marker_remove(path);
};

pub const directory_flush := fn(path: String) -> Result(void, failure.Error) {
    storage.directory_flush(path).map_error(
        fn(problem) from_file(problem, "the database's directory cannot be flushed"),
    )!;
};

/// Another program may append to a write-ahead log beside a reader, and tells readers of it through an index that this
/// program keeps to itself. So nothing here would notice, and pages of two states would be read as one.
const read_only_check := fn(opened: *mut file.File, use: LockUse) -> Result(void, failure.Error) {
    switch use {
        case .clear {}
        case .encrypted { return .value; }
        case .restore {
            return .error(
                failure.create(sqlite.SQLITE_READONLY, "the database may not be written, so not be replaced"),
            );
        }
    }
    let mut header: u8[HEADER_WRITTEN_AS + 1] = .{};
    let count := opened.read_at(header[..], 0).map_error(
        fn(problem) from_file(problem, "the database cannot be read"),
    )!;
    if count == header.count and header[HEADER_WRITTEN_AS] == 2 {
        return .error(read_only_refused());
    }
};

/// The error for a lock that did not come: held by a `Database` of this program where one is listed for the path.
const lock_missed := fn(path: String, waited: time.Duration) -> failure.Error {
    let mut open := context.live.walk(.{ kind = .some(DATABASE.name) });
    while let .some(resource) := open.next() limit none {
        // The list keeps the end of a long name.
        let is_same := if path.count > live.NAME_BYTES_MAX { text.ends_with(path, resource.name()) } else {
            path == resource.name()
        };
        if not is_same {
            continue;
        }
        let site := resource.site;
        log.warn("a database is open twice in this program", .{ path, waited, opened_at = f"{site.file}:{site.line}" });
        let mut problem := failure.create(
            sqlite.SQLITE_BUSY,
            f"this program has the database open already, from {site.file}:{site.line}",
        );
        if let .busy(found) := &mut problem {
            found.holder = .some(.{ site, thread = resource.thread, since = resource.opened });
        }
        return problem;
    }
    log.warn("a database is open in another program", .{ path, waited });
    return failure.create(sqlite.SQLITE_BUSY, "another program has the database open");
};

// The key.

pub const KeyError := union {
    /// Neither `name` nor `name_FILE` is set to anything.
    missing;
    /// Not 64 hexadecimal digits.
    malformed;
    /// The file `name_FILE` names cannot be read.
    unreadable;
};

/// Fills `key` from the file that the variable `<name>_FILE` names, or else from the variable `name`: 64 hexadecimal
/// digits. No error tells any of them.
pub const key_from_environment := fn(
    name: String,
    key: *mut crypto.Secret(KEY_BYTES),
    site: meta.Location = meta.caller(),
) -> Result(void, KeyError) {
    let memory := arena.scratch(context.allocator);
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let held := switch context.environment.secret(name, memory) {
        case .value(found) { found }
        case .error(.missing) { return .error(.missing); }
        case .error(.too_long), .error(.invalid_utf8(_)) { return .error(.malformed); }
        case .error(.out_of_memory), .error(.not_found(_)), .error(.failed(_)) { return .error(.unreadable); }
    };
    let digits := held.text.bytes();
    // The copy is this function's own, and the arena would keep it.
    defer crypto.wipe(.{ start = meta.cast(*mut u8, digits.start), count = digits.count });
    if digits.count != 2 * KEY_BYTES {
        return .error(.malformed);
    }
    let mut bytes: u8[KEY_BYTES] = .{};
    defer crypto.wipe(bytes[..]);
    for index in 0 .. KEY_BYTES {
        let high := text.hex_digit_value(digits[2 * index]).or_error(.malformed)!;
        let low := text.hex_digit_value(digits[2 * index + 1]).or_error(.malformed)!;
        bytes[index] = high * 16 + low;
    }
    key.set("database key", bytes[..], site);
};
