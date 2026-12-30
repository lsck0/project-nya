//! SQLite's files on this program's effects. SQLite reaches the system only through a table it calls a VFS, and this is
//! one over `context.files`, `context.clock` and `context.entropy`, so a simulated program has a simulated database: a
//! full disk, a failed or reordered write, a slow one, a power loss between two writes all come from the seed, R-264.
//!
//! Several connections of this program share one file through locks and a log index kept here, in memory. Another
//! program could not see them, so `Database.open` holds SQLite's own lock on the file, `program_lock_try`, and keeps
//! every other out, one that uses SQLite's VFS as the `sqlite3` tool does too.
scope storage;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const convert := scope "std/convert";
const failure := scope "std/db/failure";
const file := scope "std/file";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const paths := scope "std/path";
const sqlite := scope "sqlite";
const thread := scope "std/thread";
const time := scope "std/time";

/// SQLite's own page cache block for each connection, taken in one piece.
const PAGE_CACHE_BLOCK_KIB: s32 = 2048;

/// Only the owner reads a database and what stands beside it.
pub const PERMISSIONS: u16 = 0o600;

/// The address space the index of one write-ahead log may take, 32 KiB for each 16 MiB of log, and the open files.
const MEMORY_BYTES_MAX: u64 = 268435456;

const PATH_BYTES_MAX: c_int = 4096;
const SECTOR_BYTES: c_int = 4096;

/// How many locks a log index has, SQLite's `SQLITE_SHM_NLOCK`.
const INDEX_LOCKS: u32 = 8;

/// The bytes SQLite's own VFS locks, one for a writer that waits, one for a writer and 510 for the readers. No page of a
/// database is kept there. A program that uses the file in any way holds some of them.
const PROGRAM_RANGE: file.ByteRange = .{ start = 0x40000000, count = 512 };

/// What the writer of a copy locks in its file, far past any page a database can have, so that SQLite's own locks on the
/// copy go on beside it.
const COPY_RANGE: file.ByteRange = .{ start = 0x4000000000000000, count = 1 };

/// Julian milliseconds at the Unix epoch.
const JULIAN_EPOCH_MILLISECONDS: s64 = 210866760000000;
const MILLISECONDS_PER_DAY: f64 = 86400000.0;

/// How far a connection's hold on the database file goes, in SQLite's order.
const Level := enum u8 {
    none = 0;
    shared = 1;
    reserved = 2;
    pending = 3;
    exclusive = 4;
};

const Level.is_past := fn(level: Level, other: Level) -> b8 {
    return meta.enum_value(level) > meta.enum_value(other);
};

/// What a connection does now, which its files read when they take a lock and write when they flush or are refused one.
/// Only the connection's own thread touches it.
pub const Caller := struct {
    site: meta.Location = meta.zero(meta.Location);
    started: time.Duration = .{};
    /// What the flushes since `started` took.
    flushed: time.Duration = .{};
    /// Who held the lock that was last refused.
    blocker: ?failure.Holder = .none;
};

/// One file SQLite has open.
const Opened := struct {
    store: *mut Store;
    handle: file.File;
    is_database: b8;
    /// Set for a file whose name may not be on the disk yet, which its directory brings there.
    flushes_directory: b8;
    level: Level = .none;
    uses_index: b8 = false;
    /// One bit for each lock of the index.
    index_shared: u32 = 0;
    index_exclusive: u32 = 0;
    /// The database a journal or a log belongs to.
    main: ?*mut Opened = .none;
    /// Of the connection that opened the database's file, set by `caller_set`.
    caller: ?*mut Caller = .none;
    /// Who took what this file holds shared, and what it holds alone.
    reading: failure.Holder = .{};
    writing: failure.Holder = .{};
    /// The next free one, or the next of the database's open ones.
    next: ?*mut Opened = .none;
};

/// What SQLite allocates for a file: its own part, then ours.
@c_layout
const Handle := struct {
    base: sqlite.sqlite3_file;
    opened: ?*mut Opened;
};

const IndexLock := struct {
    shared: u32 = 0;
    is_exclusive: b8 = false;
};

/// The files of one database: what its connections share. SQLite keeps its address, so it never moves.
@synchronizes
pub const Store := struct {
    vfs: sqlite.sqlite3_vfs;
    path: String;
    /// Of the file `Database.open` has locked and holds open, so no other file is given its number meanwhile.
    identity: file.Identity = .{ device = 0, inode = 0 };
    /// Where the bytes and flushes are counted, `READ`, `WRITTEN` and `FLUSHES` of the database's kind.
    object: live.Object = .{};
    /// Guards all below it.
    guard: thread.Lock;
    memory: arena.Arena;
    free: ?*mut Opened = .none;
    /// The database's file, once for each connection.
    databases: ?*mut Opened = .none;
    /// Connections with a shared lock on the file or more.
    shared_count: u32 = 0;
    /// The one with a reserved lock or more.
    writer: ?*mut Opened = .none;
    is_pending: b8 = false;
    index_users: u32 = 0;
    /// Vacuums under way, whose connections keep their scratch data in files.
    scratch_users: atomic.Atomic(u32) = .{};
    /// The log's index, piece by piece. A piece keeps its place and is used again after the last user left.
    index_pieces: list.DynamicArray(Slice(*mut u64)) = .{};
    index_locks: IndexLock[INDEX_LOCKS] = .{};
    /// Counts the locks that were let go, which is what a connection that waits for one sleeps on.
    released: atomic.Atomic(u32) = .{};
    /// Connections that wait for a lock, so a release that nobody waits for costs nothing.
    waiting: atomic.Atomic(u32) = .{};
};

/// Wakes the connections that wait for a lock, after the guard's holder let one go. They try again, and one that
/// does not get it waits again.
const Store.released_note := fn(store: *mut Store) {
    if store.waiting.load(.acquire) == 0 {
        return;
    }
    store.released.add(1, .release);
    context.threads.wake(&store.released, u32.maximum);
};

/// Makes the connection wait until a lock is let go, or `patience` has passed. A release between its last try and
/// this wait is not seen, which is why `patience` stays short.
pub const Store.release_wait := fn(store: *mut Store, patience: time.Duration) {
    store.waiting.add(1, .acquire_release);
    defer _ = store.waiting.subtract(1, .release);
    let seen := store.released.load(.acquire);
    _ = context.threads.wait(&store.released, seen, convert.exact(u64, math.max(patience.nanoseconds(), 0)));
};

/// The numbers of a database's kind that this module moves.
pub const READ: u64 = 0;
pub const WRITTEN: u64 = 1;
pub const FLUSHES: u64 = 2;

/// SQLite's settings hold for the whole program and must stand before its first use. Its counters of memory, off here,
/// would take one lock at every allocation. The default VFS becomes one that belongs to no database and opens nothing,
/// so SQLite's own waits and random numbers cross the context too, and no file is opened past this module.
#program.Startup
const library_start := fn() {
    set(sqlite.sqlite3_config(sqlite.SQLITE_CONFIG_MEMSTATUS, c_int.(0)));
    let piece := c_int.(-PAGE_CACHE_BLOCK_KIB);
    set(sqlite.sqlite3_config(sqlite.SQLITE_CONFIG_PAGECACHE, meta.zero(?*mut u8), c_int.(0), piece));
    set(sqlite.sqlite3_initialize());

    // SQLite keeps the table's address until the program ends, so its memory is never given back.
    let .value(created) := arena.Arena.create_unlisted(.{ capacity_bytes = 4096 }) else {
        meta.trap(.out_of_memory, "no memory for SQLite's table of the system");
    };
    let mut memory := created;
    let .value(room) := memory.push_uninitialized(sqlite.sqlite3_vfs, 1) else {
        meta.trap(.out_of_memory, "no memory for SQLite's table of the system");
    };
    room[0] = vfs_create("nya", .none);
    set(sqlite.sqlite3_vfs_register(&mut room[0], 1));
};

const set := fn(answer: c_int) {
    meta.check(answer == sqlite.SQLITE_OK, .assert, "SQLite refused a setting it takes before its first use");
};

const vfs_create := fn(name: *u8, store: ?*mut Store) -> sqlite.sqlite3_vfs {
    return .{
        iVersion = 2,
        szOsFile = meta.size_of(Handle),
        mxPathname = PATH_BYTES_MAX,
        pNext = .none,
        zName = name,
        pAppData = if let .some(held) := store { .some(meta.cast(*mut u8, held)) } else { .none },
        xOpen = vfs_open,
        xDelete = vfs_delete,
        xAccess = vfs_access,
        xFullPathname = vfs_full_path,
        // SQLite asks for these only to load an extension from a file, which stays off.
        xDlOpen = .none,
        xDlError = .none,
        xDlSym = .none,
        xDlClose = .none,
        xRandomness = vfs_randomness,
        xSleep = vfs_sleep,
        xCurrentTime = vfs_time_days,
        xGetLastError = vfs_last_error,
        xCurrentTimeInt64 = vfs_time,
        xSetSystemCall = .none,
        xGetSystemCall = .none,
        xNextSystemCall = .none,
    };
};

/// Makes `store`, which stands in memory that outlives it, the VFS called `name`, a C string that does too.
///
/// `identity` is the locked file's, and zero for a database in memory.
pub const Store.start := fn(
    store: *mut Store,
    path: String,
    identity: file.Identity,
    name: *u8,
    object: live.Object,
) -> Result(void, failure.Error) {
    let memory := arena.Arena.create(.{ name = "database files", capacity_bytes = MEMORY_BYTES_MAX })!;
    *store = .{
        vfs = vfs_create(name, store),
        path,
        identity,
        object,
        guard = thread.Lock.create("database files"),
        memory,
    };
    store.index_pieces = list.DynamicArray.create(&mut store.memory);
    let answer := sqlite.sqlite3_vfs_register(&mut store.vfs, 0);
    if answer != sqlite.SQLITE_OK {
        store.guard.destroy();
        store.memory.destroy();
        return .error(failure.create(answer, "SQLite did not take the database's files"));
    }
    // SQLite draws its random numbers from a stream it seeds once. Seeded anew by each database, a run of a seed does
    // not depend on what ran before it in this program.
    sqlite.sqlite3_randomness(0, .none);
};

/// Every connection must be closed.
pub const Store.stop := fn(store: *mut Store) {
    _ = sqlite.sqlite3_vfs_unregister(&mut store.vfs);
    store.guard.destroy();
    store.memory.destroy();
};

/// Tells the files of a connection what it does from now on. `caller` must outlive it. A database in memory has none.
pub const caller_set := fn(handle: *mut sqlite.sqlite3, caller: *mut Caller) {
    let mut base: ?*mut sqlite.sqlite3_file = .none;
    let answer := sqlite.sqlite3_file_control(
        handle,
        "main",
        sqlite.SQLITE_FCNTL_FILE_POINTER,
        .some(meta.cast(*mut u8, &mut base)),
    );
    if answer == sqlite.SQLITE_OK and let .some(found) := base {
        opened_of(found).caller = .some(caller);
    }
};

/// Whether the file at the path is still the one that was locked. One put in its place shares no lock with it, and the
/// log beside it would be written into the wrong file.
const Store.is_in_place := fn(store: *Store) -> b8 {
    let .value(status) := file.information(store.path) else {
        return false;
    };
    return status.identity == store.identity;
};

/// Takes the file for this program alone, until `opened` is closed; `false` when another program uses it.
///
/// `.shared`, all that a file open only for reading can have, still lets other programs read it. None can write it then
/// or give it a write-ahead log.
pub const program_lock_try := fn(opened: *mut file.File, sharing: file.Sharing) -> Result(b8, file.Error) {
    return opened.range_lock_try(PROGRAM_RANGE, sharing);
};

/// Claims the file of a copy for the one that writes it; `false` when another does.
pub const copy_lock_try := fn(opened: *mut file.File) -> Result(b8, file.Error) {
    return opened.range_lock_try(COPY_RANGE, .exclusive);
};

// What the callbacks share.

const has := fn(flags: c_int, flag: c_int) -> b8 {
    return (convert.exact(u32, flags) & convert.exact(u32, flag)) != 0;
};

const store_of := fn(vfs: *mut sqlite.sqlite3_vfs) -> ?*mut Store {
    let .some(data) := vfs.pAppData else {
        return .none;
    };
    return meta.cast(*mut Store, data);
};

const opened_of := fn(base: *mut sqlite.sqlite3_file) -> *mut Opened {
    // SQLite calls no method of a file whose open failed, since that leaves it without methods.
    let .some(opened) := meta.cast(*mut Handle, base).opened else {
        unreachable("SQLite used a file that is not open");
    };
    return opened;
};

/// SQLite's code for a write that failed. `std/file` has logged the failure with its path and the system's reason.
const write_code := fn(problem: *file.Error, otherwise: c_int) -> c_int {
    return switch problem {
        case .failed(refusal) if refusal.is_full(): { sqlite.SQLITE_FULL };
        case .failed(_), .not_found(_): { otherwise };
    };
};

const Store.take := fn(store: *mut Store, opened: Opened) -> Result(*mut Opened, arena.OutOfMemory) {
    store.guard.acquire();
    defer store.guard.release();
    let place := if let .some(free) := store.free {
        store.free = free.next;
        free
    } else {
        store.memory.push_uninitialized(Opened, 1)!.start
    };
    *place = opened;
    if opened.is_database {
        place.next = store.databases;
        store.databases = .some(place);
    }
    return place;
};

const Store.give_back := fn(store: *mut Store, opened: *mut Opened) {
    store.guard.acquire();
    defer store.guard.release();
    if opened.is_database {
        store.database_forget(opened);
    }
    opened.next = store.free;
    store.free = .some(opened);
};

/// The caller holds the guard.
const Store.database_forget := fn(store: *mut Store, opened: *mut Opened) {
    let mut link := &mut store.databases;
    while let .some(found) := *link limit none {
        if meta.same(found, opened) {
            *link = opened.next;
            return;
        }
        link = &mut found.next;
    }
};

// The VFS.

@c_export("nya_sqlite_open")
const vfs_open := fn(
    vfs: *mut sqlite.sqlite3_vfs,
    name: ?*u8,
    base: *mut sqlite.sqlite3_file,
    flags: c_int,
    flags_out: ?*mut c_int,
) -> c_int {
    let handle := meta.cast(*mut Handle, base);
    *handle = .{ base = .{ pMethods = .none }, opened = .none };
    let .some(store) := store_of(vfs) else {
        log.error("SQLite asked for a file no database owns");
        return sqlite.SQLITE_CANTOPEN;
    };
    let .some(start) := name else {
        return store.scratch_open(handle, flags, flags_out);
    };

    let creates := has(flags, sqlite.SQLITE_OPEN_CREATE);
    let mut options: file.OpenOptions = .{
        access = if has(flags, sqlite.SQLITE_OPEN_READWRITE) { .read_write } else { .read },
        creates,
        is_new = has(flags, sqlite.SQLITE_OPEN_EXCLUSIVE),
        permissions = PERMISSIONS,
    };
    // SQLite keeps the text until the file closes.
    let path := failure.text_of(start);
    // A compact copy is written through the same VFS and shares no lock with the database.
    let is_database := has(flags, sqlite.SQLITE_OPEN_MAIN_DB) and path == store.path;
    let is_journal := has(flags, sqlite.SQLITE_OPEN_WAL) or has(flags, sqlite.SQLITE_OPEN_MAIN_JOURNAL);
    let base_main := if is_journal { sqlite.sqlite3_database_file_object(start) } else { .none };
    let main: ?*mut Opened = if let .some(found) := base_main { .some(opened_of(found)) } else { .none };
    let is_guarded := if let .some(found) := main { found.is_database } else { is_database };
    if is_guarded and not store.is_in_place() {
        log.error("another file was put in the place of an open database", .{ path = store.path });
        return sqlite.SQLITE_CANTOPEN;
    }
    let existed := file.exists(path).or(true);
    let mut result := file.File.open(path, options);
    if result is .error(.failed(_)) and options.access == .read_write and existed and not options.is_new {
        options.access = .read;
        options.creates = false;
        result = file.File.open(path, options);
    }
    let .value(file_opened) := result else {
        return sqlite.SQLITE_CANTOPEN;
    };

    let .value(opened) := store.take(
        .{
            store,
            handle = file_opened,
            is_database,
            // Whoever made a journal may never have flushed it, and a commit counts on finding it after a power loss.
            flushes_directory = creates and (is_journal or not existed),
            main,
        },
    ) else {
        let mut unused := file_opened;
        unused.close();
        return sqlite.SQLITE_NOMEM;
    };
    handle.opened = .some(opened);
    handle.base.pMethods = .some(&METHODS);
    if let .some(out) := flags_out {
        *out = if options.access == .read { sqlite.SQLITE_OPEN_READONLY } else { flags };
    }
    return sqlite.SQLITE_OK;
};

/// A file without a name, which only this user could ever open and which is gone when it is closed or the program ends.
///
/// Only a vacuum gets one, and only for the database it builds, which is encrypted where the old one is. Everything else
/// SQLite puts aside, a large sort for one, would be in the clear, so it stays in memory.
const Store.scratch_open := fn(store: *mut Store, handle: *mut Handle, flags: c_int, flags_out: ?*mut c_int) -> c_int {
    if store.scratch_users.load(.acquire) == 0 or not has(flags, sqlite.SQLITE_OPEN_TEMP_DB) {
        log.error("SQLite asked for a scratch file that it may not have", .{ path = store.path });
        return sqlite.SQLITE_CANTOPEN;
    }
    let mut drawn: u64 = 0;
    if context.entropy.fill(meta.bytes_mut(&mut drawn)) is .error(_) {
        return sqlite.SQLITE_CANTOPEN;
    }
    let path := f"{store.path}.nya-scratch-{drawn}";
    let .value(made) := file.File.open(
        path,
        .{ access = .read_write, creates = true, is_new = true, permissions = PERMISSIONS },
    ) else {
        return sqlite.SQLITE_CANTOPEN;
    };
    let mut scratch := made;
    // Open it goes on without its name, on every system `std/file` runs on.
    if file.remove(path) is .error(_) {
        scratch.close();
        return sqlite.SQLITE_CANTOPEN;
    }
    let .value(opened) := store.take(
        .{ store, handle = scratch, is_database = false, flushes_directory = false },
    ) else {
        scratch.close();
        return sqlite.SQLITE_NOMEM;
    };
    handle.opened = .some(opened);
    handle.base.pMethods = .some(&METHODS);
    if let .some(out) := flags_out {
        *out = flags;
    }
    return sqlite.SQLITE_OK;
};

@c_export("nya_sqlite_delete")
const vfs_delete := fn(_: *mut sqlite.sqlite3_vfs, name: *u8, flushes_directory: c_int) -> c_int {
    let path := failure.text_of(name);
    switch file.remove(path) {
        case .value(_): {};
        case .error(.not_found(_)): { return sqlite.SQLITE_IOERR_DELETE_NOENT; };
        case .error(.failed(_)): { return sqlite.SQLITE_IOERR_DELETE; };
    }
    if flushes_directory != 0 and directory_flush(path) is .error(_) {
        return sqlite.SQLITE_IOERR_DIR_FSYNC;
    }
    return sqlite.SQLITE_OK;
};

/// Brings the names in the directory of the file at `path` to the disk.
pub const directory_flush := fn(path: String) -> Result(void, file.Error) {
    context.files.directory_flush(paths.directory(path))!;
};

@c_export("nya_sqlite_access")
const vfs_access := fn(_: *mut sqlite.sqlite3_vfs, name: *u8, _: c_int, answer: *mut c_int) -> c_int {
    *answer = 0;
    switch file.information(failure.text_of(name)) {
        // An empty journal is as good as none, and SQLite's own VFS answers the same.
        case .value(status): { *answer = if status.kind != .file or status.size_bytes > 0 { 1 } else { 0 }; };
        case .error(.not_found(_)): {};
        case .error(.failed(_)): { return sqlite.SQLITE_IOERR_ACCESS; };
    }
    return sqlite.SQLITE_OK;
};

/// `Database.open` has made the path absolute, so it is only copied.
@c_export("nya_sqlite_full_path")
const vfs_full_path := fn(_: *mut sqlite.sqlite3_vfs, name: *u8, room: c_int, out: *mut u8) -> c_int {
    let path := failure.text_of(name).bytes();
    if path.count + 1 > convert.exact(u64, room) {
        return sqlite.SQLITE_CANTOPEN;
    }
    let into: Slice(*mut u8) = .{ start = out, count = path.count + 1 };
    for index in 0 .. path.count {
        into[index] = path[index];
    }
    into[path.count] = 0;
    return sqlite.SQLITE_OK;
};

@c_export("nya_sqlite_randomness")
const vfs_randomness := fn(_: *mut sqlite.sqlite3_vfs, count: c_int, out: *mut u8) -> c_int {
    let bytes: Slice(*mut u8) = .{ start = out, count = convert.exact(u64, count) };
    if context.entropy.fill(bytes) is .error(_) {
        // SQLite has no way to hear of it and would salt an encrypted page with zeroes.
        meta.trap(.assert, "the system gave SQLite no randomness");
    }
    return count;
};

@c_export("nya_sqlite_sleep")
const vfs_sleep := fn(_: *mut sqlite.sqlite3_vfs, microseconds: c_int) -> c_int {
    context.clock.sleep(time.microseconds(convert.exact(s64, microseconds)));
    return microseconds;
};

const julian_milliseconds := fn() -> s64 {
    let nanoseconds := (context.clock.now() - time.EPOCH).nanoseconds();
    return JULIAN_EPOCH_MILLISECONDS + math.div_truncate(nanoseconds, 1000000);
};

@c_export("nya_sqlite_time")
const vfs_time := fn(_: *mut sqlite.sqlite3_vfs, out: *mut s64) -> c_int {
    *out = julian_milliseconds();
    return sqlite.SQLITE_OK;
};

@c_export("nya_sqlite_time_days")
const vfs_time_days := fn(_: *mut sqlite.sqlite3_vfs, out: *mut f64) -> c_int {
    *out = convert.round_nearest(f64, julian_milliseconds()) / MILLISECONDS_PER_DAY;
    return sqlite.SQLITE_OK;
};

@c_export("nya_sqlite_last_error")
const vfs_last_error := fn(_: *mut sqlite.sqlite3_vfs, _: c_int, _: ?*mut u8) -> c_int {
    return 0;
};

// An open file.

/// Version 2, without the mapped reads of 3: a mapping reads past `context.files`, and a failed disk is a signal there.
const METHODS: sqlite.sqlite3_io_methods = .{
    iVersion = 2,
    xClose = file_close,
    xRead = file_read,
    xWrite = file_write,
    xTruncate = file_truncate,
    xSync = file_flush,
    xFileSize = file_size,
    xLock = file_lock,
    xUnlock = file_unlock,
    xCheckReservedLock = file_is_reserved,
    xFileControl = file_control,
    xSectorSize = file_sector_size,
    xDeviceCharacteristics = file_characteristics,
    xShmMap = index_map,
    xShmLock = index_lock,
    xShmBarrier = index_barrier,
    xShmUnmap = index_unmap,
    xFetch = .none,
    xUnfetch = .none,
};

@c_export("nya_sqlite_close")
const file_close := fn(base: *mut sqlite.sqlite3_file) -> c_int {
    let opened := opened_of(base);
    opened.unlock(.none);
    opened.handle.close();
    opened.store.give_back(opened);
    *meta.cast(*mut Handle, base) = .{ base = .{ pMethods = .none }, opened = .none };
    return sqlite.SQLITE_OK;
};

@c_export("nya_sqlite_read")
const file_read := fn(base: *mut sqlite.sqlite3_file, out: *mut u8, count: c_int, offset: s64) -> c_int {
    let opened := opened_of(base);
    let into: Slice(*mut u8) = .{ start = out, count = convert.exact(u64, count) };
    let start := convert.exact(u64, offset);
    let mut filled: u64 = 0;
    while filled < into.count limit iterations into.count {
        let .value(taken) := opened.handle.read_at(into[filled..], start + filled) else {
            return sqlite.SQLITE_IOERR_READ;
        };
        if taken == 0 {
            break;
        }
        filled += taken;
    }
    context.live.add(opened.store.object, READ, filled);
    if filled == into.count {
        return sqlite.SQLITE_OK;
    }
    // SQLite counts on zeroes past the end.
    for index in filled .. into.count {
        into[index] = 0;
    }
    return sqlite.SQLITE_IOERR_SHORT_READ;
};

@c_export("nya_sqlite_write")
const file_write := fn(base: *mut sqlite.sqlite3_file, bytes: *u8, count: c_int, offset: s64) -> c_int {
    let opened := opened_of(base);
    let from: Slice(*u8) = .{ start = bytes, count = convert.exact(u64, count) };
    if let .error(problem) := opened.handle.write_at(from, convert.exact(u64, offset)) {
        return write_code(&problem, sqlite.SQLITE_IOERR_WRITE);
    }
    context.live.add(opened.store.object, WRITTEN, from.count);
    return sqlite.SQLITE_OK;
};

@c_export("nya_sqlite_truncate")
const file_truncate := fn(base: *mut sqlite.sqlite3_file, size: s64) -> c_int {
    if let .error(problem) := opened_of(base).handle.truncate(convert.exact(u64, size)) {
        return write_code(&problem, sqlite.SQLITE_IOERR_TRUNCATE);
    }
    return sqlite.SQLITE_OK;
};

@c_export("nya_sqlite_flush")
const file_flush := fn(base: *mut sqlite.sqlite3_file, _: c_int) -> c_int {
    let opened := opened_of(base);
    let started := context.clock.elapsed();
    let caller := if let .some(main) := opened.main { main.caller } else { opened.caller };
    defer flush_count(caller, started);
    context.live.add(opened.store.object, FLUSHES);
    if let .error(problem) := opened.handle.flush() {
        return write_code(&problem, sqlite.SQLITE_IOERR_FSYNC);
    }
    if opened.flushes_directory {
        if directory_flush(opened.handle.path) is .error(_) {
            return sqlite.SQLITE_IOERR_DIR_FSYNC;
        }
        opened.flushes_directory = false;
    }
    return sqlite.SQLITE_OK;
};

const flush_count := fn(caller: ?*mut Caller, started: time.Duration) {
    if let .some(found) := caller {
        found.flushed = found.flushed + (context.clock.elapsed() - started);
    }
};

@c_export("nya_sqlite_size")
const file_size := fn(base: *mut sqlite.sqlite3_file, out: *mut s64) -> c_int {
    let .value(status) := opened_of(base).handle.information() else {
        return sqlite.SQLITE_IOERR_FSTAT;
    };
    *out = convert.exact(s64, status.size_bytes);
    return sqlite.SQLITE_OK;
};

/// No request of SQLite's is needed; `SQLITE_NOTFOUND` says so.
@c_export("nya_sqlite_control")
const file_control := fn(_: *mut sqlite.sqlite3_file, _: c_int, _: ?*mut u8) -> c_int {
    return sqlite.SQLITE_NOTFOUND;
};

@c_export("nya_sqlite_sector_size")
const file_sector_size := fn(_: *mut sqlite.sqlite3_file) -> c_int {
    return SECTOR_BYTES;
};

/// A write that power cuts short leaves the bytes around it alone, as SQLite's own VFS says of every disk.
@c_export("nya_sqlite_characteristics")
const file_characteristics := fn(_: *mut sqlite.sqlite3_file) -> c_int {
    return sqlite.SQLITE_IOCAP_POWERSAFE_OVERWRITE;
};

// The locks between this program's connections.

/// What a connection is written down as when it takes a lock.
const Opened.holder := fn(opened: *Opened) -> failure.Holder {
    let .some(caller) := opened.caller else {
        return .{};
    };
    return .{ site = caller.site, thread = context.thread.index, since = caller.started };
};

/// What `lock_refused` looks for among the other connections.
const Held := union {
    /// The file itself, shared or for writing.
    file: file.Sharing;
    /// This lock of the index.
    index: (u32, file.Sharing);
};

const Opened.holds := fn(opened: *Opened, held: Held) -> b8 {
    return switch held {
        case .file(.shared): { opened.level != .none };
        case .file(.exclusive): { opened.level.is_past(.shared) };
        case .index((place, .shared)): { (opened.index_shared & (1 << place)) != 0 };
        case .index((place, .exclusive)): { (opened.index_exclusive & (1 << place)) != 0 };
    };
};

/// Keeps for the error who stands in the way: of several, the one that has for the longest. The caller holds the guard.
const Opened.lock_refused := fn(opened: *mut Opened, held: Held) {
    let .some(caller) := opened.caller else {
        return;
    };
    let is_writer := switch held {
        case .file(sharing), .index((_, sharing)): { sharing == .exclusive };
    };
    caller.blocker = .none;
    let mut next := opened.store.databases;
    while let .some(other) := next limit none {
        next = other.next;
        if meta.same(other, opened) or not other.holds(held) {
            continue;
        }
        let holder := if is_writer { other.writing } else { other.reading };
        let is_older := if let .some(oldest) := &caller.blocker { holder.since < oldest.since } else { true };
        if is_older {
            caller.blocker = .some(holder);
        }
    }
};

@c_export("nya_sqlite_lock")
const file_lock := fn(base: *mut sqlite.sqlite3_file, wanted: c_int) -> c_int {
    let opened := opened_of(base);
    let level := Level.from_value(convert.exact(u8, wanted)).or(.exclusive);
    if not opened.is_database or not level.is_past(opened.level) {
        return sqlite.SQLITE_OK;
    }
    return if opened.lock(level) { sqlite.SQLITE_OK } else { sqlite.SQLITE_BUSY };
};

const Opened.is_writer := fn(opened: *mut Opened) -> b8 {
    let .some(writer) := opened.store.writer else {
        return false;
    };
    return meta.same(writer, opened);
};

/// Takes `level`, or as much of it as others leave; false when that is not all.
const Opened.lock := fn(opened: *mut Opened, level: Level) -> b8 {
    let store := opened.store;
    store.guard.acquire();
    defer store.guard.release();
    if opened.level == .none {
        // A writer that waits for the readers to leave lets no new one in.
        if store.is_pending {
            opened.lock_refused(.file(.exclusive));
            return false;
        }
        store.shared_count += 1;
        opened.level = .shared;
        opened.reading = opened.holder();
    }
    if level == .shared {
        return true;
    }
    if not opened.is_writer() {
        if store.writer is .some(_) {
            opened.lock_refused(.file(.exclusive));
            return false;
        }
        store.writer = .some(opened);
        opened.writing = opened.holder();
    }
    if level == .reserved {
        opened.level = .reserved;
        return true;
    }
    store.is_pending = true;
    opened.level = .pending;
    if store.shared_count > 1 {
        opened.lock_refused(.file(.shared));
        return false;
    }
    opened.level = level;
    return true;
};

/// Goes down to `level`, shared or none.
const Opened.unlock := fn(opened: *mut Opened, level: Level) {
    if not opened.level.is_past(level) {
        return;
    }
    let store := opened.store;
    store.guard.acquire();
    defer store.guard.release();
    if opened.is_writer() {
        store.writer = .none;
        store.is_pending = false;
    }
    if level == .none {
        store.shared_count -= 1;
    }
    opened.level = level;
    store.released_note();
};

@c_export("nya_sqlite_unlock")
const file_unlock := fn(base: *mut sqlite.sqlite3_file, wanted: c_int) -> c_int {
    opened_of(base).unlock(if wanted == sqlite.SQLITE_LOCK_NONE { .none } else { .shared });
    return sqlite.SQLITE_OK;
};

@c_export("nya_sqlite_is_reserved")
const file_is_reserved := fn(base: *mut sqlite.sqlite3_file, out: *mut c_int) -> c_int {
    let opened := opened_of(base);
    let store := opened.store;
    store.guard.acquire();
    defer store.guard.release();
    *out = if opened.is_database and store.writer is .some(_) { 1 } else { 0 };
    return sqlite.SQLITE_OK;
};

// The index of the write-ahead log, which SQLite would share between programs through a mapped file. The log alone
// says what was committed, so the index need not outlive the program.

@c_export("nya_sqlite_index_map")
const index_map := fn(
    base: *mut sqlite.sqlite3_file,
    piece: c_int,
    piece_bytes: c_int,
    extends: c_int,
    out: *mut ?*mut u8,
) -> c_int {
    let opened := opened_of(base);
    let store := opened.store;
    let index := convert.exact(u64, piece);
    *out = .none;

    store.guard.acquire();
    defer store.guard.release();
    if not opened.uses_index {
        opened.uses_index = true;
        store.index_users += 1;
    }
    if index >= store.index_pieces.items.count and extends == 0 {
        return sqlite.SQLITE_OK;
    }
    while store.index_pieces.items.count <= index limit iterations index + 1 {
        let words := convert.exact(u64, piece_bytes) / meta.size_of(u64);
        let .value(pushed) := store.memory.push_slice(u64, words) else {
            return sqlite.SQLITE_IOERR_NOMEM;
        };
        if store.index_pieces.push(pushed) is .error(_) {
            return sqlite.SQLITE_IOERR_NOMEM;
        }
    }
    *out = .some(meta.cast(*mut u8, store.index_pieces.items[index].start));
    return sqlite.SQLITE_OK;
};

@c_export("nya_sqlite_index_lock")
const index_lock := fn(base: *mut sqlite.sqlite3_file, first: c_int, count: c_int, flags: c_int) -> c_int {
    let opened := opened_of(base);
    let store := opened.store;
    let start := convert.exact(u32, first);
    let end := start + convert.exact(u32, count);

    store.guard.acquire();
    defer store.guard.release();
    if has(flags, sqlite.SQLITE_SHM_UNLOCK) {
        opened.index_unlock(start, end);
        return sqlite.SQLITE_OK;
    }
    let is_exclusive := has(flags, sqlite.SQLITE_SHM_EXCLUSIVE);
    for place in start .. end {
        let held := &store.index_locks[place];
        let is_own_shared := (opened.index_shared & (1 << place)) != 0;
        let others := held.shared - (if is_own_shared { 1 } else { 0 });
        if held.is_exclusive or (is_exclusive and others > 0) {
            opened.lock_refused(.index((place, if held.is_exclusive { .exclusive } else { .shared })));
            return sqlite.SQLITE_BUSY;
        }
    }
    // The first lock of its kind says since when: a writer takes more of them on its way.
    if is_exclusive and opened.index_exclusive == 0 {
        opened.writing = opened.holder();
    }
    if not is_exclusive and opened.index_shared == 0 {
        opened.reading = opened.holder();
    }
    for place in start .. end {
        let held := &mut store.index_locks[place];
        let bit: u32 = 1 << place;
        if is_exclusive {
            held.is_exclusive = true;
            opened.index_exclusive |= bit;
        } else if (opened.index_shared & bit) == 0 {
            held.shared += 1;
            opened.index_shared |= bit;
        }
    }
    return sqlite.SQLITE_OK;
};

/// Lets go of what it holds of the locks from `start` to `end`. The caller holds the store's guard.
const Opened.index_unlock := fn(opened: *mut Opened, start: u32, end: u32) {
    for place in start .. end {
        let held := &mut opened.store.index_locks[place];
        let bit: u32 = 1 << place;
        if (opened.index_exclusive & bit) != 0 {
            held.is_exclusive = false;
            opened.index_exclusive &= ~bit;
        }
        if (opened.index_shared & bit) != 0 {
            held.shared -= 1;
            opened.index_shared &= ~bit;
        }
    }
    opened.store.released_note();
};

@c_export("nya_sqlite_index_barrier")
const index_barrier := fn(_: *mut sqlite.sqlite3_file) {
    atomic.fence(.sequential);
};

@c_export("nya_sqlite_index_unmap")
const index_unmap := fn(base: *mut sqlite.sqlite3_file, _: c_int) -> c_int {
    let opened := opened_of(base);
    let store := opened.store;
    store.guard.acquire();
    defer store.guard.release();
    if not opened.uses_index {
        return sqlite.SQLITE_OK;
    }
    opened.index_unlock(0, INDEX_LOCKS);
    opened.uses_index = false;
    store.index_users -= 1;
    if store.index_users == 0 {
        // The next user finds an empty index and rebuilds it from the log.
        for piece in store.index_pieces.items {
            for word in *piece {
                *word = 0;
            }
        }
    }
    return sqlite.SQLITE_OK;
};
