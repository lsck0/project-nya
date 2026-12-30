//! Copies of a database that is in use, a copy put in the place of a database, and the checkpoints that empty its log.
scope backup;

const connections := scope "std/db/connection";
const convert := scope "std/convert";
const crypto := scope "std/crypto";
const database := scope "std/db/database";
const failure := scope "std/db/failure";
const file := scope "std/file";
const arena := scope "std/arena";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const queries := scope "std/sql";
const sqlite := scope "sqlite";
const storage := scope "std/db/storage";
const time := scope "std/time";

const sql := queries.sql;

const BUSY_WAITS_MAX: u64 = 100;
const BUSY_WAIT: time.Duration = time.milliseconds(25);

/// How often others may make the copy of a rollback journal's file begin again before they have to wait for it.
const RESTARTS_MAX: u64 = 3;

const BACKUP: live.Kind = .{
    name = "database copy",
    numbers = .{ .{ name = "pages copied" }, .{ name = "pages left" }, .{ name = "restarts" }, .{ name = "waits" } },
    states = .{ "copying", "waiting for a lock", "keeping writers waiting" },
    links = .{ "of" },
};
const COPIED: u64 = 0;
const LEFT: u64 = 1;
const RESTARTS: u64 = 2;
const WAITS: u64 = 3;
const COPYING: u64 = 0;
const WAITING: u64 = 1;
const HOLDING: u64 = 2;

/// What the copy needs for its own connection.
const MEMORY_BYTES_MAX: u64 = 4194304;

pub const BackupOptions := struct {
    /// Encrypts the copy; it may be another key than the database's. An encrypted database is copied only with one, and
    /// one in the clear only without, since SQLCipher copies pages as they are.
    key: ?*crypto.Secret(database.KEY_BYTES) = .none;
    /// How much is copied before others get their turn, in a file without a write-ahead log.
    pages_per_step: u32 = 256;
};

pub const BackupError := union {
    /// There is a file at the path already, and no copy is written over it.
    exists;
    key_required;
    key_unexpected;
    failed: failure.Error;
};

const from_failure := fn(problem: failure.Error) -> BackupError {
    return .failed(problem);
};

/// A copy under way, in a file of its own beside the path it is for.
const Part := struct {
    /// In `context.temporary`.
    written: String;
    /// Locked, so nobody takes it for one a crash has left.
    file: file.File;
};

/// Makes `<path>.part`, which only its owner reads, in the place of one a crash has left.
const Part.create := fn(path: String) -> Result(Part, BackupError) {
    if file.exists(path).or(true) {
        return .error(.exists);
    }
    let written := f"{path}{database.PART_ENDING}".copy(context.temporary).map_error(
        fn(_) BackupError.failed(.out_of_memory),
    )!;
    let unmade := BackupError.failed(failure.create(sqlite.SQLITE_CANTOPEN, "the copy's file cannot be made"));
    if let .value(found) := file.File.open(written, .{ access = .read_write }) {
        let mut left := found;
        defer left.close();
        if not storage.copy_lock_try(&mut left).or_error(unmade)! {
            // Another copy to the same path is being written.
            return .error(.exists);
        }
        // Whoever had the lock before may have removed this file and made its own, which is the one at the path now.
        let locked := left.information().or_error(unmade)!.identity;
        let is_named := if let .value(named) := file.information(written, .{ follows_links = false }) {
            named.identity == locked
        } else { false };
        if not is_named {
            return .error(.exists);
        }
        // Removed and made anew, since a file somebody else put there would be theirs to read.
        side_remove(written);
    }
    sides_clear(written).map_error(fn(problem) BackupError.failed(problem))!;
    let mut opened := file.File.open(
        written,
        .{ access = .read_write, creates = true, is_new = true, permissions = storage.PERMISSIONS },
    ).or_error(unmade)!;
    defer(.error) opened.close();
    if not storage.copy_lock_try(&mut opened).or_error(unmade)! {
        return .error(.exists);
    }
    return .{ written, file = opened };
};

/// What SQLite may leave beside a file.
const SIDE_ENDINGS: Slice(*String) = .{ "-journal", "-wal", "-shm" };

const side_remove := fn(path: String) {
    if let .error(.failed(problem)) := file.remove(path) {
        log.error("a file of a copy could not be deleted", .{ path, reason = problem.reason() });
    }
};

/// Deletes what a crash left beside a file that is written next. SQLite would write a journal that stays into it, so
/// then there is no copy.
const sides_clear := fn(path: String) -> Result(void, failure.Error) {
    for ending in SIDE_ENDINGS {
        if file.remove(f"{path}{*ending}") is .error(.failed(_)) {
            return .error(failure.create(sqlite.SQLITE_CANTOPEN, f"an old file cannot be deleted: {path}{*ending}"));
        }
    }
};

/// Deletes a copy that is not whole.
const Part.abandon := fn(part: *mut Part) {
    side_remove(part.written);
    for ending in SIDE_ENDINGS {
        side_remove(f"{part.written}{*ending}");
    }
};

/// Gives the whole copy its name, once it is on the disk, so a crash leaves no part of one under it.
const Part.finish := fn(part: *mut Part, name: String) -> Result(void, failure.Error) {
    part.file.flush().map_error(fn(problem) database.from_file(problem, "the copy cannot be flushed"))!;
    file.rename(part.written, name).map_error(
        fn(problem) database.from_file(problem, "the copy cannot be given its name"),
    )!;
    if let .error(problem) := database.directory_flush(name) {
        // What is told to have failed must not be found there.
        side_remove(name);
        return .error(problem);
    }
};

/// Runs `write` on a new part for `path` and gives it its name when that went well.
const part_write := fn(
    path: String,
    $write: fn(written: String) -> Result(u64, failure.Error),
) -> Result(u64, BackupError) {
    let mut part := Part.create(path)!;
    defer part.file.close();
    let written := write(part.written);
    if let .error(problem) := written {
        part.abandon();
        return .error(.failed(problem));
    }
    if file.exists(path).or(true) {
        // Somebody else's file came there meanwhile, and the rename would put this one over it.
        part.abandon();
        return .error(.exists);
    }
    if let .error(problem) := part.finish(path) {
        part.abandon();
        return .error(.failed(problem));
    }
    return written.map_error(from_failure);
};

/// Copies the database page by page while others use it, and tells how many pages.
///
/// With a write-ahead log the copy is as of its beginning and nobody waits. Without one it is as of its end, and others
/// write between two steps; when they have made it begin again three times, they wait until it is done.
///
/// `context.live` lists it as a `database copy` with the pages done and left and how often it began again, and
/// `Database.statement_stop` on its connection ends it: it fails with `stopped` and leaves no file.
pub const create := fn(
    connection: connections.Connection,
    path: String,
    options: BackupOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(u64, BackupError)
requires options.pages_per_step > 0
{
    let source := connection.state;
    let is_encrypted := source.database.key.is_set;
    if is_encrypted and options.key is .none {
        return .error(.key_required);
    }
    if not is_encrypted and options.key is .some(_) {
        return .error(.key_unexpected);
    }
    if source.is_in_transaction() and not source.is_reading {
        // SQLite copies nothing beside a write of the same connection, and would be asked again and again.
        return .error(
            .failed(failure.create(sqlite.SQLITE_MISUSE, "a database is not copied inside a transaction that writes")),
        );
    }
    let copied := @trace("db.backup") {
        part_write(path, fn[source, options, site](written) copy(source, written, options, site))
    };
    copied_log(source, path, copied);
    return copied;
};

const copied_log := fn(source: *connections.State, path: String, copied: Result(u64, BackupError)) {
    let from := source.database.path;
    switch copied {
        case .value(pages): { log.info("database copied", .{ from, path, pages }); };
        case .error(.failed(problem)): {
            log.error("a database copy failed", .{ from, path, reason = problem.reason() });
        };
        case .error(.exists): { log.error("a database copy failed", .{ from, path, reason = "the file is there" }); };
        case .error(.key_required), .error(.key_unexpected): {};
    }
};

const copy := fn(
    source: *mut connections.State,
    path: String,
    options: BackupOptions,
    site: meta.Location,
) -> Result(u64, failure.Error) {
    let stops := source.stops.load(.acquire);
    let mut memory := arena.Arena.create(.{ name = "database copy", capacity_bytes = MEMORY_BYTES_MAX }, site)!;
    defer memory.destroy();
    let shown := context.live.open(&BACKUP, path, site);
    defer context.live.close(shown);
    context.live.link_set(shown, 0, source.object);
    let target := database.Database.open(
        path,
        .{ key = options.key, creates = false, journal = .rollback },
        &mut memory,
        site,
    )!;
    defer target.close();
    let connection := connections.create(target.state, .{ optimizes = false }, &mut memory, site)!;
    defer connection.close();

    let handle := connection.state.handle;
    let .some(running) := sqlite.sqlite3_backup_init(handle, "main", source.handle, "main") else {
        return .error(failure.of_handle(handle, sqlite.sqlite3_extended_errcode(handle)));
    };
    let stepped := copy_steps(running, source, options.pages_per_step, stops, shown, site);
    let pages := convert.exact(u64, sqlite.sqlite3_backup_pagecount(running));
    // It gives the target back, which must not close before.
    let finished := sqlite.sqlite3_backup_finish(running);
    stepped!;
    if finished != sqlite.SQLITE_OK {
        return .error(failure.of_code(finished));
    }
    return pages;
};

/// Each commit of another connection makes SQLite begin the copy again, so under steady writes it would never end. A
/// snapshot of the source keeps the pages as they are.
const copy_steps := fn(
    running: *mut sqlite.sqlite3_backup,
    source: *mut connections.State,
    pages_per_step: u32,
    /// How often the source had been stopped when the copy began.
    stops: u32,
    shown: live.Object,
    site: meta.Location,
) -> Result(void, failure.Error) {
    let mut holds := false;
    if source.is_reading {
        // A snapshot of the program that has read nothing yet holds nothing yet.
        snapshot_read(source, site)!;
    } else if source.is_logged {
        snapshot_hold(source, site)!;
        holds = true;
    }
    defer if holds and let .error(problem) := source.snapshot_end() {
        log.error("the snapshot of a copy did not hold", .{ path = source.database.path, reason = problem.reason() });
    }
    let mut waits: u64 = 0;
    let mut restarts: u64 = 0;
    let mut left_before: ?u64 = .none;
    loop limit none {
        if source.stops.load(.acquire) != stops {
            return .error(connections.stopped());
        }
        let answer := sqlite.sqlite3_backup_step(running, convert.exact(c_int, pages_per_step));
        if answer == sqlite.SQLITE_DONE {
            return .value;
        }
        if answer != sqlite.SQLITE_OK {
            let code := convert.exact(s32, answer);
            let is_busy := failure.is_code(code, sqlite.SQLITE_BUSY) or failure.is_code(code, sqlite.SQLITE_LOCKED);
            if not is_busy or waits == BUSY_WAITS_MAX {
                return .error(failure.of_code(answer));
            }
            waits += 1;
            context.live.add(shown, WAITS);
            context.live.state_set(shown, WAITING);
            context.clock.sleep(BUSY_WAIT);
            continue;
        }
        waits = 0;
        let left := convert.exact(u64, sqlite.sqlite3_backup_remaining(running));
        let pages := convert.exact(u64, sqlite.sqlite3_backup_pagecount(running));
        context.live.set(shown, LEFT, left);
        context.live.set(shown, COPIED, math.subtract_saturate(pages, left));
        let keeps_waiting := holds and not source.is_logged;
        context.live.state_set(shown, if keeps_waiting { HOLDING } else { COPYING });
        let has_restarted := left >= left_before.or(u64.maximum);
        left_before = .some(left);
        if not has_restarted or holds or source.is_reading {
            continue;
        }
        restarts += 1;
        context.live.add(shown, RESTARTS);
        if restarts == RESTARTS_MAX {
            log.info("writers wait for a copy they made begin again", .{ path = source.database.path, restarts });
            snapshot_hold(source, site)!;
            holds = true;
        }
    }
};

const snapshot_hold := fn(source: *mut connections.State, site: meta.Location) -> Result(void, failure.Error) {
    source.snapshot_begin(site)!;
    if let .error(problem) := snapshot_read(source, site) {
        source.snapshot_end()!;
        return .error(problem);
    }
};

/// A transaction that only reads takes its state with its first read.
const snapshot_read := fn(source: *mut connections.State, site: meta.Location) -> Result(void, failure.Error) {
    source.command("select count(*) from sqlite_schema", site)!;
};

/// Writes a compact copy, without the free pages, under the database's own key, and tells how many pages. It reads as of
/// one moment, and a writer is not kept waiting where there is a write-ahead log.
pub const compact_into := fn(
    connection: connections.Connection,
    path: String,
    site: meta.Location = meta.caller(),
) -> Result(u64, BackupError) {
    let source := connection.state;
    let copied := @trace("db.compact") {
        part_write(path, fn[connection, site](written) compact_write(connection, written, site))
    };
    copied_log(source, path, copied);
    return copied;
};

const compact_write := fn(
    connection: connections.Connection,
    written: String,
    site: meta.Location,
) -> Result(u64, failure.Error) {
    let target := file.absolute(written, context.temporary).map_error(
        fn(problem) database.from_file(problem, "the copy's path does not resolve"),
    )!;
    vacuum(connection, sql"vacuum into {target}", site)!;
    let size := file.information(target).map_error(
        fn(problem) database.from_file(problem, "the copy cannot be looked at"),
    )!.size_bytes;
    let mut statement := connection.statement(sql"pragma page_size", site)!;
    defer statement.close();
    let page_bytes := if let .some(row) := statement.next()! and let .integer(bytes) := row.value(0) {
        convert.exact(u64, bytes)
    } else { size };
    return size / math.max(page_bytes, 1);
};

/// A vacuum attaches a file and begins a transaction, which a statement of the program may not.
const vacuum := fn(
    connection: connections.Connection,
    query: queries.Query,
    site: meta.Location,
) -> Result(void, failure.Error) {
    let state := connection.state;
    let was_internal := state.is_internal;
    state.is_internal = true;
    defer state.is_internal = was_internal;
    _ = connection.execute(query, site)!;
};

/// Writes the database anew without the free pages, which gives their space back. It keeps every writer waiting and runs
/// outside of a transaction only. Meanwhile it needs up to twice the new size again on the disk: for a scratch file
/// beside the database, this user's alone, without a name and encrypted as the database is, and for the log. The
/// temporary tables of the connection are gone afterwards.
pub const compact := fn(
    connection: connections.Connection,
    site: meta.Location = meta.caller(),
) -> Result(void, failure.Error) {
    let state := connection.state;
    if state.database.path == database.IN_MEMORY {
        @trace("db.compact") {
            vacuum(connection, sql"vacuum", site)!;
        }
        return .value;
    }
    // A connection keeps its scratch data in memory, which here would be the whole database.
    state.command("pragma temp_store = file", site)!;
    let store := &mut state.database.store;
    _ = store.scratch_users.add(1, .acquire_release);
    let compacted := @trace("db.compact") { vacuum(connection, sql"vacuum", site) };
    _ = store.scratch_users.subtract(1, .acquire_release);
    if let .error(problem) := state.insist("pragma temp_store = memory", site) {
        state.give_up("scratch data could not be kept in memory again", &problem);
    }
    return compacted;
};

pub const RestoreOptions := struct {
    /// The copy's, which is the database's from then on.
    key: ?*crypto.Secret(database.KEY_BYTES) = .none;
    /// How long to wait for whoever has the database open.
    busy_timeout: time.Duration = time.seconds(5);
    /// Reads every page and index of the copy first. Without it only its header is known to be a database's.
    checks: b8 = true;
};

pub const RestoreError := union {
    /// The database is the old one, and stays it.
    failed: failure.Error;
    /// It got so far that it could neither end nor be taken back for certain. The next `Database.open` ends it and finds
    /// the copy, or the old one where the disk lost the last step; whole in both cases. Nothing beside the database is to
    /// be cleaned up before.
    pending: failure.Error;
};

/// Puts a copy that `Connection.backup` or `compact_into` made in the place of the database at `path`, which nobody may
/// have open, this program neither, and which need not be there. The copy stays, and nobody may write to it meanwhile.
///
/// For this library the database is the old one or the copy, whole, whenever a crash comes: `Database.open` ends what was
/// begun. Another program that reads the file between a crash and that sees the old one without the end of its log. A
/// file copied over a database by hand is neither, as the old one's log is still beside it and is written into it.
pub const restore := fn(
    copy_path: String,
    path: String,
    options: RestoreOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(void, RestoreError) {
    let restored := @trace("db.restore") { restore_run(copy_path, path, options, site) };
    switch restored {
        case .value(_): { log.info("database restored", .{ from = copy_path, path }); };
        case .error(.failed(problem)): {
            log.error("a database could not be restored", .{ from = copy_path, path, reason = problem.reason() });
        };
        case .error(.pending(problem)): {
            log.error(
                "a restore did not end, and the next open of the database decides it",
                .{ from = copy_path, path, reason = problem.reason() },
            );
        };
    }
    return restored;
};

const restore_run := fn(
    copy_path: String,
    path: String,
    options: RestoreOptions,
    site: meta.Location,
) -> Result(void, RestoreError) {
    let created := arena.Arena.create(.{ name = "database restore", capacity_bytes = MEMORY_BYTES_MAX }, site);
    let mut memory := created.or_error(.failed(.out_of_memory))!;
    defer memory.destroy();
    let is_new := not file.exists(path).or(true);
    let mut held: ?file.File = .none;
    defer database.file_unlock(&mut held);
    let absolute := restore_claim(path, options, &mut held, &mut memory).map_error(restore_failed)!;
    let restored := if let .error(problem) := restore_prepare(copy_path, absolute, options, &mut memory, site) {
        restore_failed_at(problem)
    } else {
        restore_place(absolute, &mut held)
    };
    if restored is .error(.failed(_)) {
        restore_clean(absolute);
        if is_new and let .value(status) := file.information(absolute) and status.size_bytes == 0 {
            // Made for its lock alone, it would pass for a database without a table.
            side_remove(absolute);
        }
    }
    return restored;
};

const restore_failed := fn(problem: failure.Error) -> RestoreError {
    return .failed(problem);
};

const restore_failed_at := fn(problem: failure.Error) -> Result(void, RestoreError) {
    return .error(.failed(problem));
};

/// The path from the root of the database that is replaced, locked for this program alone.
const restore_claim := fn(
    path: String,
    options: RestoreOptions,
    held: *mut ?file.File,
    memory: *mut arena.Arena,
) -> Result(String, failure.Error) {
    let absolute := database.file_prepare(path, .{}, memory)!;
    database.files_check(absolute)!;
    *held = .some(database.file_lock(absolute, options.busy_timeout, .restore)!);
    return absolute;
};

/// Writes the copy beside the database, sees that it is one, and marks it. Nothing of the database is touched.
const restore_prepare := fn(
    copy_path: String,
    path: String,
    options: RestoreOptions,
    memory: *mut arena.Arena,
    site: meta.Location,
) -> Result(void, failure.Error) {
    let mut source := file.File.open(copy_path, .{}, site).map_error(
        fn(problem) database.from_file(problem, "the copy cannot be opened"),
    )!;
    defer source.close();
    let is_unused := storage.program_lock_try(&mut source, .shared).map_error(
        fn(problem) database.from_file(problem, "the copy cannot be locked"),
    )!;
    if not is_unused {
        return .error(failure.create(sqlite.SQLITE_BUSY, "this is no copy but a database that a program has open"));
    }
    for ending in .{ "-wal", "-journal" } {
        let log_size := switch file.information(f"{copy_path}{ending}") {
            case .value(status): { status.size_bytes };
            case .error(.not_found(_)): { 0 };
            case .error(.failed(_)): {
                return .error(failure.create(sqlite.SQLITE_IOERR, "what is beside the copy cannot be read"));
            };
        };
        if log_size > 0 {
            return .error(
                failure.create(sqlite.SQLITE_BUSY, "this is no copy but a database in use, with its log beside it"),
            );
        }
    }

    let part := f"{path}{database.RESTORE_PART_ENDING}".copy(memory)!;
    sides_clear(part)!;
    file.copy(copy_path, part, site).map_error(
        fn(problem) database.from_file(problem, "the copy cannot be read, or not be written beside the database"),
    )!;
    // The copy may have come from anywhere, and its permissions with it.
    file.permissions_set(part, storage.PERMISSIONS).map_error(
        fn(problem) database.from_file(problem, "the copy cannot be closed to others"),
    )!;
    let size := file.information(part).map_error(
        fn(problem) database.from_file(problem, "the copy cannot be looked at"),
    )!.size_bytes;
    if size < database.HEADER_BYTES {
        // SQLite takes an empty file for a database without a table.
        return .error(failure.create(sqlite.SQLITE_NOTADB, "the copy is empty or cut short, so it is no database"));
    }
    restore_check(part, options, memory, site)!;

    let .some(words) := database.marker_text(part)! else {
        return .error(failure.create(sqlite.SQLITE_NOTADB, "the copy is no database"));
    };
    file.write(f"{path}{database.RESTORE_MARKER_ENDING}", words, .{ takes_over = true }, site).map_error(
        fn(problem) database.from_file(problem, "the marker of the restore cannot be written"),
    )!;
    // On the disk before the copy gets the name that it vouches for.
    database.directory_flush(path)!;
};

/// Gives the marked copy its name, from where on it is the database's own, and puts it in the place of the old one.
const restore_place := fn(path: String, held: *mut ?file.File) -> Result(void, RestoreError) {
    let marked := f"{path}{database.RESTORE_ENDING}";
    file.rename(f"{path}{database.RESTORE_PART_ENDING}", marked).map_error(
        fn(problem) RestoreError.failed(database.from_file(problem, "the copy cannot be given its name")),
    )!;
    let placed: Result(void, database.Unfinished) = if let .error(reason) := database.directory_flush(path) { .error(
        .{ reason, has_begun = false },
    ) } else {
        database.restore_finish(path, held)
    };
    let .error(unfinished) := placed else {
        return .value;
    };
    // What is told to have failed must not happen later. It is taken back while the old database is whole, and only
    // once the directory says so on the disk too.
    let is_undone := not unfinished.has_begun and file.remove(marked) is .value(_)
        and database.directory_flush(path) is .value(_);
    return .error(if is_undone { .failed(unfinished.reason) } else { .pending(unfinished.reason) });
};

/// Deletes what a restore that failed had written beside the database.
const restore_clean := fn(path: String) {
    let part := f"{path}{database.RESTORE_PART_ENDING}";
    side_remove(part);
    for ending in SIDE_ENDINGS {
        side_remove(f"{part}{*ending}");
    }
    database.marker_remove(path);
};

/// Opens the copy, which proves the key, and has SQLite read all of it. That may write to it, so it is not done to the
/// one that was given.
const restore_check := fn(
    part: String,
    options: RestoreOptions,
    memory: *mut arena.Arena,
    site: meta.Location,
) -> Result(void, failure.Error) {
    {
        let opened := database.Database.open(
            part,
            .{ key = options.key, creates = false, journal = .rollback },
            memory,
            site,
        )!;
        defer opened.close();
        let connection := connections.create(opened.state, .{ optimizes = false }, memory, site)!;
        defer connection.close();
        if options.checks {
            let found := connection.query(memory, sql"pragma integrity_check(1)", .{}, site)!;
            let is_whole := found.count == 1 and found.values.count == 1 and (if let .text(word) := found.values[0] {
                word == "ok"
            } else { false });
            if not is_whole {
                return .error(failure.create(sqlite.SQLITE_CORRUPT, "the copy is damaged"));
            }
        }
    }
    let mut written := file.File.open(part, .{ access = .read_write }).map_error(
        fn(problem) database.from_file(problem, "the copy cannot be opened"),
    )!;
    defer written.close();
    written.flush().map_error(fn(problem) database.from_file(problem, "the copy cannot be flushed"))!;
};

pub const Checkpoint := enum u8 {
    /// Copies what no reader needs any more and waits for nobody.
    passive;
    /// Waits for the writers and for readers of older data, then copies all.
    full;
    /// Waits for every reader too, so the next write starts the log over.
    restart;
    /// The same, and cuts the log to nothing.
    truncate;
};

pub const Checkpointed := struct {
    /// False when somebody held on longer than `busy_timeout`, or the log was not copied whole.
    is_complete: b8;
    /// Pages in the log, and how many of them are in the file now. Both are 0 without a write-ahead log.
    log_pages: u64;
    copied_pages: u64;
    /// Who held on, where it was busy.
    holder: ?failure.Holder = .none;
};

/// Copies the write-ahead log into the file. SQLite does so by itself every 4 MiB.
pub const checkpoint := fn(
    connection: connections.Connection,
    mode: Checkpoint = .passive,
    site: meta.Location = meta.caller(),
) -> Result(Checkpointed, failure.Error) {
    let state := connection.state;
    let code := switch mode {
        case .passive: { sqlite.SQLITE_CHECKPOINT_PASSIVE };
        case .full: { sqlite.SQLITE_CHECKPOINT_FULL };
        case .restart: { sqlite.SQLITE_CHECKPOINT_RESTART };
        case .truncate: { sqlite.SQLITE_CHECKPOINT_TRUNCATE };
    };
    let answer := state.checkpoint(code, site);
    let is_busy := failure.is_code(convert.exact(s32, answer.code), sqlite.SQLITE_BUSY);
    if answer.code != sqlite.SQLITE_OK and not is_busy {
        return .error(failure.of_handle(state.handle, answer.code));
    }
    // SQLite says -1 where there is no log.
    let log_pages := convert.saturate(u64, answer.logged);
    let copied_pages := convert.saturate(u64, answer.copied);
    return .{
        is_complete = not is_busy and copied_pages == log_pages,
        log_pages,
        copied_pages,
        holder = if is_busy { state.caller.blocker } else { .none },
    };
};
