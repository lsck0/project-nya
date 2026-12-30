//! One thread's connection to a database: prepared statements, transactions, and what the connection does now.
scope connection;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const backup := scope "std/db/backup";
const convert := scope "std/convert";
const crypto := scope "std/crypto";
const database := scope "std/db/database";
const failure := scope "std/db/failure";
const file := scope "std/file";
const build := scope "std/build";
const hash := scope "std/hash";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const migrate := scope "std/db/migrate";
const notice := scope "std/db/notice";
const queries := scope "std/sql";
const record := scope "std/db/record";
const retention := scope "std/db/retention";
const sqlite := scope "sqlite";
const storage := scope "std/db/storage";
const text := scope "std/text";
const time := scope "std/time";
const types := scope "std/types";

/// How many prepared statements a connection keeps, the least recently used going first.
pub const STATEMENTS_KEPT: u64 = 64;

/// How deep transactions nest.
const NESTED_MAX: u64 = 64;

/// Pages after which a commit copies the log back into the file, 4 MiB.
const CHECKPOINT_PAGES: u64 = 1000;

/// What a log is cut to once it is started over, so one long reader does not cost its size for ever.
const LOG_BYTES_KEPT: u64 = 67108864;

const BUSY_SLEEP_MAX: time.Duration = time.milliseconds(1);

/// Steps of SQLite's machine between two looks at how long a statement runs, about a tenth of a millisecond.
const PROGRESS_STEPS: c_int = 10000;

const CONNECTION: live.Kind = .{
    name = "database connection",
    numbers = .{
        .{ name = "statements" },
        .{ name = "failed statements" },
        .{ name = "waited for locks", unit = .nanoseconds },
        .{ name = "prepared statements", bound = .evicts },
        .{ name = "found prepared", measured_only = true },
        .{ name = "page cache", unit = .bytes, measured_only = true },
        .{ name = "open statements" },
    },
    states = .{ "idle", "running", "waiting for a lock", "in a transaction", "unusable" },
    links = .{ "of" },
};
const CONNECTION_STATEMENTS: u64 = 0;
const CONNECTION_FAILED: u64 = 1;
const CONNECTION_WAITED: u64 = 2;
const CONNECTION_PREPARED: u64 = 3;
const CONNECTION_FOUND: u64 = 4;
const CONNECTION_CACHE: u64 = 5;
const CONNECTION_OPEN: u64 = 6;
const IDLE: u64 = 0;
const RUNNING: u64 = 1;
const WAITING: u64 = 2;
const IN_TRANSACTION: u64 = 3;
const UNUSABLE: u64 = 4;

const TRANSACTION: live.Kind = .{
    name = "database transaction",
    numbers = .{ .{ name = "statements" }, .{ name = "nested" } },
    states = .{ "writing", "reading", "cannot end" },
    links = .{ "on" },
};
const TRANSACTION_STATEMENTS: u64 = 0;
const TRANSACTION_NESTED: u64 = 1;
const TRANSACTION_READING: u64 = 1;
const TRANSACTION_STUCK: u64 = 2;

/// A statement that waits for a lock or runs longer than `slow_query`, under its text, `?` for each value.
const QUERY: live.Kind = .{
    name = "database query",
    numbers = .{ .{ name = "running since", unit = .nanoseconds }, .{ name = "rows" } },
    states = .{ "running", "slow", "waiting for a lock" },
    links = .{ "on" },
};
const QUERY_SINCE: u64 = 0;
const QUERY_ROWS: u64 = 1;
const QUERY_RUNNING: u64 = 0;
const QUERY_SLOW: u64 = 1;
const QUERY_WAITING: u64 = 2;

const Prepared := struct {
    handle: *mut sqlite.sqlite3_stmt;
    /// SQLite's own copy, which stands as long as the statement and ends before a last `;` and what follows it.
    source: String;
    /// The hash and the bytes of the whole text.
    key: u64;
    bytes: u64;
    used: u64;
    /// Prepared past the authorizer, so never given to a query of the program.
    is_internal: b8;
    is_running: b8;
};

/// What a statement has cost up to now, moved by the callbacks SQLite makes while it works on it.
const Work := struct {
    source: String = "";
    site: meta.Location = meta.zero(meta.Location);
    started: time.Duration = .{};
    /// When SQLite last began to work on it.
    entered: time.Duration = .{};
    worked: time.Duration = .{};
    waited: time.Duration = .{};
    flushed: time.Duration = .{};
    rows: u64 = 0;
    object: live.Object = .{};
};

pub const Statistics := struct {
    statements: u64 = 0;
    slow: u64 = 0;
    failed: u64 = 0;
    /// Statements found prepared, those that had to be, and those another took the place of.
    prepared_hits: u64 = 0;
    prepared_misses: u64 = 0;
    prepared_evictions: u64 = 0;
};

/// The state of a connection. SQLite's callbacks hold its address, so it never moves.
pub const State := struct {
    database: *mut database.State;
    handle: *mut sqlite.sqlite3;
    memory: *mut arena.Arena;
    prepared: list.Fixed(Prepared, STATEMENTS_KEPT) = .{};
    uses: u64 = 0;
    /// The statement SQLite works on now, and what its files know of it.
    work: Work = .{};
    caller: storage.Caller;
    /// The wait for a lock that is under way: since when, and how much of it was slept.
    is_waiting: b8 = false;
    wait_started: time.Duration = .{};
    wait_slept: time.Duration = .{};
    busy_timeout: time.Duration;
    /// Set when a statement stopped waiting for a lock because somebody stopped it.
    is_stopped: b8 = false;
    /// Statements given out and not closed.
    open_count: u64 = 0;
    /// The transaction and the savepoints in it.
    depth: u64 = 0;
    /// How many changes there were when each of them began.
    changes_before: u64[NESTED_MAX] = .{};
    options: CreateOptions;
    /// Pages in the write-ahead log after this connection's last commit.
    log_pages: u64 = 0;
    /// Whether the file has a write-ahead log, whatever the options asked for.
    is_logged: b8 = false;
    transaction_object: live.Object = .{};
    transaction_site: meta.Location = meta.zero(meta.Location);
    /// The transaction is a `snapshot`, so nothing in it may write.
    is_reading: b8 = false;
    /// What made SQLite end the transaction while the program was still in it, or why it can only be rolled back.
    ended: ?failure.Error = .none;
    /// Set while this module itself speaks to SQLite, whose authorizer then lets everything pass.
    is_internal: b8 = false;
    is_open: b8 = true;
    /// Why every later statement is refused: foreign keys that could not be turned on again, or a transaction that
    /// could not be left.
    unusable: ?String = .none;
    /// How often `Database.statement_stop` named this connection, for what is no statement, as a copy.
    stops: atomic.Atomic(u32) = .{};
    /// How often `cursors_end` reset the statements at work, and what those hear of it.
    cursors_ended: u64 = 0;
    cursors_problem: ?failure.Error = .none;
    /// Rows changed and not yet committed, kept only once somebody subscribed.
    changes: Slice(*mut notice.Change) = .{};
    change_count: u64 = 0;
    /// Those there was no room for, and those from before anybody subscribed.
    changes_lost: u64 = 0;
    statistics: Statistics = .{};
    object: live.Object;
    /// The next connection of the database, which guards it.
    next: ?*mut State = .none;
};

/// A connection for one thread at a time. A copy is the same one.
pub const Connection := struct {
    state: *mut State;
};

/// What the writer sets apart from the database's own options.
pub const CreateOptions := struct {
    synchronous: ?database.Synchronous = .none;
    /// Pages in the log after which a commit checkpoints, `.none` where another thread does.
    checkpoint_pages: ?u64 = .some(CHECKPOINT_PAGES);
    /// Off for a copy that must stay as it was written.
    optimizes: b8 = true;
};

pub const create := fn(
    shared: *mut database.State,
    options: CreateOptions,
    memory: *mut arena.Arena,
    site: meta.Location,
) -> Result(Connection, failure.Error) {
    let before := shared.connection_count.add(1, .acquire_release);
    defer(.error) _ = shared.connection_count.subtract(1, .acquire_release);
    if shared.path == database.IN_MEMORY and before > 0 {
        return .error(failure.create(sqlite.SQLITE_CANTOPEN, "a database in memory has one connection only"));
    }

    let mut opened: ?*mut sqlite.sqlite3 = .none;
    let flags := convert.exact(u32, sqlite.SQLITE_OPEN_READWRITE) | convert.exact(u32, sqlite.SQLITE_OPEN_CREATE)
        | convert.exact(u32, sqlite.SQLITE_OPEN_NOMUTEX) | convert.exact(u32, sqlite.SQLITE_OPEN_EXRESCODE);
    let answer := sqlite.sqlite3_open_v2(shared.path_text, &mut opened, convert.exact(c_int, flags), shared.vfs_name);
    let .some(handle) := opened else {
        return .error(.out_of_memory);
    };
    defer(.error) _ = sqlite.sqlite3_close_v2(handle);
    if answer != sqlite.SQLITE_OK {
        return .error(failure.of_handle(handle, answer));
    }

    let state := memory.push_uninitialized(State, 1)!.start;
    let object := context.live.open(&CONNECTION, shared.path, site);
    *state = .{
        database = shared,
        handle,
        memory,
        options,
        busy_timeout = shared.options.busy_timeout,
        caller = .{ site, started = context.clock.elapsed() },
        is_internal = true,
        object,
    };
    defer(.error) context.live.close(object);
    context.live.link_set(object, 0, shared.object);
    context.live.capacity_set(object, CONNECTION_PREPARED, STATEMENTS_KEPT);

    if shared.path != database.IN_MEMORY {
        storage.caller_set(handle, &mut state.caller);
    }
    if shared.key.is_set {
        key_set(handle, &shared.key)!;
    }
    let data := meta.cast(*mut u8, state);
    // First, since the journal's mode is the first thing that takes a lock.
    state.check(sqlite.sqlite3_busy_handler(handle, busy_wait, data))!;
    sqlite.sqlite3_progress_handler(handle, PROGRESS_STEPS, progress, data);
    state.configure(options)!;
    state.settings_apply()!;
    // Last of all, `define` makes its table, which waits for a lock.
    extensions_register(state, shared.options.is_privileged)!;
    state.check(sqlite.sqlite3_set_authorizer(handle, authorize, data))!;
    _ = sqlite.sqlite3_update_hook(handle, row_changed, data);
    _ = sqlite.sqlite3_wal_hook(handle, log_grown, data);
    state.is_internal = false;
    state.wait_over();
    context.live.state_set(object, IDLE);

    context.live.add(shared.object, database.CONNECTIONS);
    shared.connection_add(state);
    return Connection.{ state };
};

/// Every statement of it must be closed.
#resource.Release
pub const Connection.close := fn(connection: Connection, site: meta.Location = meta.caller()) {
    let state := connection.state;
    if not context.live.close(state.object, site) or not state.is_open {
        return;
    }
    meta.check(state.open_count == 0, .assert, "a connection closes while a statement of it is open");
    let is_stuck := state.unusable is .some(_);
    meta.check(state.depth == 0 or is_stuck, .assert, "a connection closes inside its transaction");
    state.database.connection_remove(state);
    for prepared in &state.prepared {
        _ = sqlite.sqlite3_finalize(prepared.handle);
    }
    state.is_internal = true;
    if state.options.optimizes and not is_stuck and let .error(problem) := state.run("pragma optimize") {
        log.warn(
            "a database could not be optimized at close",
            .{ path = state.database.path, reason = problem.reason() },
        );
    }
    let answer := sqlite.sqlite3_close_v2(state.handle);
    meta.check(answer == sqlite.SQLITE_OK, .assert, "SQLite did not close a connection without statements");
    if state.transaction_object != .{} {
        // One that could not end is over now, and its lock free.
        context.live.close(state.transaction_object);
    }
    state.is_open = false;
    context.live.subtract(state.database.object, database.CONNECTIONS);
    _ = state.database.connection_count.subtract(1, .acquire_release);
};

pub const Connection.database := fn(connection: Connection) -> database.Database {
    return .{ state = connection.state.database };
};

/// Its place in `context.live`, to link another object to.
pub const Connection.object := fn(connection: Connection) -> live.Object {
    return connection.state.object;
};

pub const Connection.statistics := fn(connection: Connection) -> Statistics {
    return connection.state.statistics;
};

pub const Connection.busy_timeout_set := fn(connection: Connection, timeout: time.Duration) {
    connection.state.busy_timeout = timeout;
};

// Opening.

const State.check := fn(state: *State, answer: c_int) -> Result(void, failure.Error) {
    if answer != sqlite.SQLITE_OK {
        return .error(state.problem_of(answer, false));
    }
};

/// The error for what SQLite answered to this connection, before anything else is asked of it.
const State.problem_of := fn(state: *State, answer: c_int, has_values: b8) -> failure.Error {
    let is_busy := failure.is_code(convert.exact(s32, answer), sqlite.SQLITE_BUSY);
    if is_busy and state.is_stopped {
        return failure.create(sqlite.SQLITE_INTERRUPT, "stopped by hand while it waited for a lock");
    }
    if is_busy and let .some(holder) := state.caller.blocker {
        return failure.of_lock(answer, holder, context.clock.elapsed() - holder.since);
    }
    if answer == sqlite.SQLITE_INTERRUPT {
        return stopped();
    }
    return if has_values { failure.of_values(state.handle, answer) } else { failure.of_handle(state.handle, answer) };
};

pub const stopped := fn() -> failure.Error {
    return failure.create(sqlite.SQLITE_INTERRUPT, "stopped by hand");
};

/// Runs text of this module that binds nothing and gives nothing.
pub const State.run := fn(state: *State, source: *u8) -> Result(void, failure.Error) {
    state.check(sqlite.sqlite3_exec(state.handle, source, .none, .none, .none))!;
};

/// SQLite ignores this inside a transaction without a word, so the setting is read back.
pub const State.foreign_keys_set := fn(state: *mut State, is_on: b8) -> Result(void, failure.Error) {
    state.run(if is_on { "pragma foreign_keys = on" } else { "pragma foreign_keys = off" })!;
    let now := state.word_read("pragma foreign_keys")!;
    if (now == "1") != is_on {
        return .error(failure.create(sqlite.SQLITE_MISUSE, "SQLite did not change whether foreign keys hold"));
    }
};

/// The first column of the one row this module's own text gives, in `context.temporary`.
const State.word_read := fn(state: *mut State, source: String) -> Result(String, failure.Error) {
    let handle := state.compile(source, 0)!;
    defer _ = sqlite.sqlite3_finalize(handle);
    let answer := sqlite.sqlite3_step(handle);
    if answer != sqlite.SQLITE_ROW {
        return .error(state.problem_of(answer, false));
    }
    return failure.text_of(sqlite.sqlite3_column_text(handle, 0)).copy(context.temporary)!;
};

const HEX: String = "0123456789abcdef";

/// Gives SQLCipher the key itself, `x'<hex>'`. A password would go through 256000 rounds that a random key has no use
/// for.
const key_set := fn(
    handle: *mut sqlite.sqlite3,
    key: *crypto.Secret(database.KEY_BYTES),
) -> Result(void, failure.Error) {
    let mut quoted: u8[2 * database.KEY_BYTES + 3] = .{};
    defer crypto.wipe(quoted[..]);
    let bytes := key.view().bytes;
    quoted[0] = 'x';
    quoted[1] = '\'';
    for index in 0 .. bytes.count {
        quoted[2 + 2 * index] = HEX[bytes[index] / 16];
        quoted[3 + 2 * index] = HEX[bytes[index] % 16];
    }
    quoted[quoted.count - 1] = '\'';
    let answer := sqlite.sqlite3_key_v2(handle, "main", &quoted[0], convert.exact(c_int, quoted.count));
    if answer != sqlite.SQLITE_OK {
        return .error(failure.of_handle(handle, answer));
    }
};

const State.configure := fn(state: *mut State, options: CreateOptions) -> Result(void, failure.Error) {
    let chosen := &state.database.options;
    let synchronous := options.synchronous.or(
        chosen.synchronous.or(if chosen.journal == .write_ahead { .normal } else { .full }),
    );
    let journal := switch chosen.journal {
        case .write_ahead: { "wal" };
        case .rollback: { "delete" };
    };
    let flush := switch synchronous {
        case .normal: { "normal" };
        case .full: { "full" };
    };
    let kibibytes := math.max(chosen.cache_bytes / 1024, 1);
    // The first one that reads the file, so a wrong key shows here.
    state.journal_choose(journal)!;
    state.run_format(f"pragma synchronous = {flush}")!;
    state.run_format(f"pragma cache_size = -{kibibytes}; pragma temp_store = memory; pragma foreign_keys = on")!;
    state.run_format(f"pragma journal_size_limit = {LOG_BYTES_KEPT}")!;
    if not options.optimizes {
        return .value;
    }
    // Brings the statistics up to date that indexes are picked by, over a few hundred rows of each.
    if let .error(problem) := state.run("pragma optimize = 0x10002") {
        log.warn(
            "a database could not be optimized at open",
            .{ path = state.database.path, reason = problem.reason() },
        );
    }
};

/// Asks for the journal and looks which one SQLite took. A file that may only be read keeps the one it has.
const State.journal_choose := fn(state: *mut State, wanted: String) -> Result(void, failure.Error) {
    let is_read_only := sqlite.sqlite3_db_readonly(state.handle, "main") == 1;
    let mode := state.word_read(if is_read_only { "pragma journal_mode" } else { f"pragma journal_mode = {wanted}" })!;
    state.is_logged = mode == "wal";
    if is_read_only and state.is_logged {
        // `Database.open` has seen to it, except where the file's header is encrypted.
        return .error(database.read_only_refused());
    }
    if not is_read_only and mode != wanted and state.database.path != database.IN_MEMORY {
        log.warn(
            "a database keeps another journal than the one asked for",
            .{ path = state.database.path, wanted, mode },
        );
    }
};

const Setting := struct {
    option: c_int;
    value: c_int;
};

/// SQL is `std/sql`'s, but the schema comes with the file: it must neither run what only the program may nor write
/// SQLite's own tables, and a quoted name that names nothing is a mistake and not a text.
const SETTINGS: Slice(*Setting) = .{
    .{ option = sqlite.SQLITE_DBCONFIG_DEFENSIVE, value = 1 },
    .{ option = sqlite.SQLITE_DBCONFIG_TRUSTED_SCHEMA, value = 0 },
    .{ option = sqlite.SQLITE_DBCONFIG_DQS_DML, value = 0 },
    .{ option = sqlite.SQLITE_DBCONFIG_DQS_DDL, value = 0 },
};

const State.settings_apply := fn(state: *State) -> Result(void, failure.Error) {
    for setting in SETTINGS {
        let mut now: c_int = -1;
        state.check(sqlite.sqlite3_db_config(state.handle, setting.option, setting.value, &mut now))!;
        if now != setting.value {
            return .error(failure.create(sqlite.SQLITE_MISUSE, "SQLite did not take a setting that guards the schema"));
        }
    }
};

const State.run_format := fn(state: *State, source: String) -> Result(void, failure.Error) {
    let terminated := text.c_string(context.temporary, source)!;
    state.run(terminated)!;
};

const Extension := struct {
    name: String;
    start: c_fn(
        fn(handle: *mut sqlite.sqlite3, message: ?*mut ?*mut u8, table: ?*sqlite.sqlite3_api_routines) -> c_int,
    );
    is_privileged: b8 = false;
    is_posix: b8 = false;
};

const EXTENSIONS: Slice(*Extension) = .{
    .{ name = "fuzzy", start = sqlite.sqlite3_fuzzy_init },
    .{ name = "math", start = sqlite.sqlite3_math_init },
    .{ name = "stats", start = sqlite.sqlite3_stats_init },
    .{ name = "text", start = sqlite.sqlite3_text_init },
    .{ name = "time", start = sqlite.sqlite3_time_init },
    .{ name = "unicode", start = sqlite.sqlite3_unicode_init },
    .{ name = "uuid", start = sqlite.sqlite3_uuid_init },
    .{ name = "ipaddr", start = sqlite.sqlite3_ipaddr_init, is_posix = true },
    .{ name = "vec", start = sqlite.sqlite3_vec_init },
    // `vsv` reads any file through a virtual table, and `define` runs any text.
    .{ name = "vsv", start = sqlite.sqlite3_vsv_init, is_privileged = true },
    .{ name = "define", start = sqlite.sqlite3_define_init, is_privileged = true },
};

const extensions_register := fn(state: *State, is_privileged: b8) -> Result(void, failure.Error) {
    unroll for extension in EXTENSIONS {
        let is_here := not extension.is_posix or build.target.os != .windows;
        if is_here and (is_privileged or not extension.is_privileged) {
            let answer := extension.start(state.handle, .none, .none);
            if answer != sqlite.SQLITE_OK {
                log.error("an extension of SQLite did not start", .{ extension = extension.name });
                return .error(failure.of_handle(state.handle, answer));
            }
        }
    }
};

// What SQLite calls back.

const state_of := fn(data: ?*mut u8) -> *mut State {
    let .some(held) := data else {
        unreachable("SQLite lost what a callback was registered with");
    };
    return meta.cast(*mut State, held);
};

/// SQLite is about to work on `work`, until `work_end` gives it back with what that cost.
const State.work_begin := fn(state: *mut State, work: Work) {
    // A wait this module's own text had, while it opened the connection for one, is no statement's.
    state.wait_over();
    state.work = work;
    state.work.entered = context.clock.elapsed();
    state.caller = .{ site = work.site, started = work.started };
    state.is_stopped = false;
};

const State.work_end := fn(state: *mut State) -> Work {
    state.wait_over();
    let mut work := state.work;
    work.worked = work.worked + (context.clock.elapsed() - work.entered);
    work.flushed = work.flushed + state.caller.flushed;
    state.work = .{};
    return work;
};

const Work.hide := fn(work: *mut Work) {
    if work.object != .{} {
        context.live.close(work.object);
        work.object = .{};
    }
};

/// Shows the statement under way in `context.live`, from the first time it waits or turns slow until it is closed.
const State.query_show := fn(state: *mut State, doing: u64) {
    let work := &mut state.work;
    if work.source.count == 0 {
        return;
    }
    if work.object == .{} {
        work.object = context.live.open(&QUERY, work.source, work.site);
        context.live.set(work.object, QUERY_SINCE, convert.saturate(u64, work.started.nanoseconds()));
        context.live.link_set(work.object, 0, state.object);
    }
    context.live.set(work.object, QUERY_ROWS, work.rows);
    context.live.state_set(work.object, doing);
};

/// Another connection holds the lock: waits until a lock of the database is let go, a millisecond at most, and again, until
/// `busy_timeout` is spent. SQLite's own handler begins at a millisecond and goes to a hundred, for a lock held a fifth of one.
/// Whoever stops the statement ends the wait too, which SQLite alone would not.
@c_export("nya_sqlite_busy")
const busy_wait := fn(data: ?*mut u8, attempts: c_int) -> c_int {
    let state := state_of(data);
    let now := context.clock.elapsed();
    if attempts == 0 {
        // One statement may wait more than once.
        state.wait_over();
        state.is_waiting = true;
        state.wait_started = now;
        context.live.state_set(state.object, WAITING);
        state.query_show(QUERY_WAITING);
    }
    if sqlite.sqlite3_is_interrupted(state.handle) != 0 {
        state.is_stopped = true;
        return 0;
    }
    let spent := now - state.wait_started;
    if spent >= state.busy_timeout {
        return 0;
    }
    // Until the holder lets go, which wakes it, and for a millisecond at most: a release that came before it began to
    // wait is not seen.
    @trace("db.lock.wait") {
        state.database.store.release_wait(math.min(BUSY_SLEEP_MAX, state.busy_timeout - spent));
    }
    state.wait_slept = state.wait_slept + (context.clock.elapsed() - now);
    return 1;
};

/// The lock is there, or it was given up. SQLite tells of neither, so whoever notices first that it goes on calls this.
const State.wait_over := fn(state: *mut State) {
    if not state.is_waiting {
        return;
    }
    let slept := state.wait_slept;
    state.is_waiting = false;
    state.wait_slept = .{};
    state.work.waited = state.work.waited + slept;
    let nanoseconds := convert.saturate(u64, slept.nanoseconds());
    context.live.add(state.object, CONNECTION_WAITED, nanoseconds);
    context.live.add(state.database.object, database.WAITED, nanoseconds);
    context.live.state_set(state.object, RUNNING);
    log.histogram("db.lock_wait_nanoseconds", slept.nanoseconds());
};

/// Between steps of a long statement: shows it once it is slow. It stops none, as `Database.statement_stop` does.
@c_export("nya_sqlite_progress")
const progress := fn(data: ?*mut u8) -> c_int {
    let state := state_of(data);
    state.wait_over();
    let work := &state.work;
    let worked := work.worked + (context.clock.elapsed() - work.entered);
    if worked > state.database.records.slow_limit() {
        state.query_show(QUERY_SLOW);
    } else if work.object != .{} {
        context.live.state_set(work.object, QUERY_RUNNING);
    }
    return 0;
};

/// Runs text: `define` keeps one as a function, `eval` runs one, and `load_extension` runs a library.
const REFUSED_FUNCTIONS: Slice(*String) = .{
    "define",
    "undefine",
    "define_free",
    "define_cache",
    "eval",
    "load_extension",
};
const REFUSED_MODULES: Slice(*String) = .{ "define", "vsv" };
/// A pragma that is not listed is refused: many take the place of a callback of this module, change what a commit or a
/// foreign key is worth, or tell the key. Those that a virtual table asks for itself pass here too.
const PRAGMAS: Slice(*String) = .{
    "table_info",
    "table_xinfo",
    "table_list",
    "index_list",
    "index_info",
    "index_xinfo",
    "foreign_key_list",
    "foreign_key_check",
    "integrity_check",
    "quick_check",
    "user_version",
    "application_id",
    "optimize",
    "defer_foreign_keys",
};
/// These only without a value.
const PRAGMAS_READ: Slice(*String) = .{
    "foreign_keys",
    "journal_mode",
    "synchronous",
    "schema_version",
    "data_version",
    "page_count",
    "page_size",
    "freelist_count",
    "cache_size",
    "encoding",
    "collation_list",
    "function_list",
    "module_list",
    "pragma_list",
    "compile_options",
};

const names_hold := fn(names: Slice(*String), name: String) -> b8 {
    for listed in names {
        if text.equal_ignore_ascii_case(*listed, name) {
            return true;
        }
    }
    return false;
};

/// Asked about each part of a statement while it is prepared. No statement of the program opens another file, touches
/// the key, turns off what this module relies on, or begins or ends a transaction, whatever text reached it.
@c_export("nya_sqlite_authorize")
const authorize := fn(data: ?*mut u8, action: c_int, first: ?*u8, second: ?*u8, _: ?*u8, _: ?*u8) -> c_int {
    let state := state_of(data);
    if state.is_internal {
        return sqlite.SQLITE_OK;
    }
    let is_privileged := state.database.options.is_privileged;
    let is_refused := if action == sqlite.SQLITE_ATTACH {
        // `vacuum` attaches too, and begins a transaction: `compact` runs it.
        true
    } else if action == sqlite.SQLITE_TRANSACTION or action == sqlite.SQLITE_SAVEPOINT {
        true
    } else if action == sqlite.SQLITE_PRAGMA {
        let name := failure.text_of(first);
        not names_hold(PRAGMAS, name) and not (second is .none and names_hold(PRAGMAS_READ, name))
    } else if action == sqlite.SQLITE_FUNCTION {
        not is_privileged and names_hold(REFUSED_FUNCTIONS, failure.text_of(second))
    } else if action == sqlite.SQLITE_CREATE_VTABLE {
        not is_privileged and names_hold(REFUSED_MODULES, failure.text_of(second))
    } else {
        false
    };
    if is_refused {
        log.warn(
            "a database refused what a statement asked for",
            .{ path = state.database.path, first = failure.text_of(first), second = failure.text_of(second) },
        );
        return sqlite.SQLITE_DENY;
    }
    return sqlite.SQLITE_OK;
};

@c_export("nya_sqlite_row_changed")
const row_changed := fn(data: ?*mut u8, operation: c_int, _: *u8, table: *u8, rowid: s64) {
    let state := state_of(data);
    if not state.database.notices.are_wanted() {
        // Counted, since who subscribes before the commit must learn that it gets no whole transaction.
        state.changes_lost += 1;
        return;
    }
    if state.changes.count == 0 {
        let .value(room) := state.memory.push_slice(notice.Change, notice.CHANGES_KEPT) else {
            state.changes_lost += 1;
            return;
        };
        state.changes = room;
    }
    if state.change_count == state.changes.count {
        state.changes_lost += 1;
        return;
    }
    let kind: notice.Operation = if operation == sqlite.SQLITE_INSERT { .insert } else if operation == sqlite.SQLITE_UPDATE {
        .update
    } else { .delete };
    state.changes[state.change_count] = notice.Change.create(kind, failure.text_of(table), rowid);
    state.change_count += 1;
};

/// After each commit into the write-ahead log, in place of the hook SQLite's own checkpoints hang on. The commit stands
/// whatever comes of the checkpoint, and SQLite would report an error from here as the commit's.
@c_export("nya_sqlite_log_grown")
const log_grown := fn(data: ?*mut u8, handle: *mut sqlite.sqlite3, name: *u8, pages: c_int) -> c_int {
    let state := state_of(data);
    let count := convert.exact(u64, pages);
    context.live.set(state.database.object, database.LOG_PAGES, count);
    state.log_pages = count;
    if count < state.options.checkpoint_pages.or(u64.maximum) {
        return sqlite.SQLITE_OK;
    }
    @trace("db.checkpoint") {
        let answer := sqlite.sqlite3_wal_checkpoint_v2(handle, name, sqlite.SQLITE_CHECKPOINT_PASSIVE, .none, .none);
        // Busy with another checkpoint, or locked by an open statement of this connection, it is the next commit's.
        let code := convert.exact(s32, answer);
        let is_waited_for := failure.is_code(code, sqlite.SQLITE_BUSY) or failure.is_code(code, sqlite.SQLITE_LOCKED);
        if answer != sqlite.SQLITE_OK and not is_waited_for {
            log.count("db.checkpoints_failed", 1);
            let problem := failure.of_code(answer);
            log.warn(
                "a checkpoint after a commit failed",
                .{ path = state.database.path, pages = count, reason = problem.reason() },
            );
        }
    }
    return sqlite.SQLITE_OK;
};

// Preparing.

/// A statement at work, given back with `close`. The connection keeps it prepared for the next query of the same text.
pub const Statement := struct {
    state: *mut State;
    handle: *mut sqlite.sqlite3_stmt;
    /// Its place among the connection's prepared ones, `.none` where it is closed for good.
    place: ?u64;
    work: Work;
    changes_before: s64;
    /// `State.cursors_ended` when its first row was asked for.
    begun_at: ?u64 = .none;
    is_done: b8 = false;
    is_open: b8 = true;
    /// SQLite's message about a statement with values may quote one, a secret too, so it is not repeated.
    has_values: b8 = false;
    problem: ?failure.Error = .none;
};

const invalid := fn(message: String) -> failure.Error {
    return failure.create(sqlite.SQLITE_MISUSE, message);
};

const State.prepare := fn(
    state: *mut State,
    source: String,
    key: u64,
) -> Result((*mut sqlite.sqlite3_stmt, ?u64), failure.Error) {
    if let .some(problem) := state.refusal() {
        return .error(problem);
    }
    // `key` is the hash of `source` that `std/sql` gives, which a literal made while compiling: the text is read only to
    // tell two statements of one hash apart. It stays on this connection, so no value of it is promised to anyone.
    state.uses += 1;
    for index in 0 .. state.prepared.count {
        let kept := &mut state.prepared[index];
        let is_same := kept.key == key and kept.bytes == source.count and text.starts_with(source, kept.source);
        if is_same and kept.is_internal == state.is_internal and not kept.is_running {
            kept.is_running = true;
            kept.used = state.uses;
            state.statistics.prepared_hits += 1;
            if live.IS_MEASURING {
                context.live.add(state.object, CONNECTION_FOUND);
            }
            return (kept.handle, .some(index));
        }
    }
    state.statistics.prepared_misses += 1;

    let handle := state.compile(source, sqlite.SQLITE_PREPARE_PERSISTENT)!;
    let place := state.place_free() else {
        return (handle, .none);
    };
    let .some(copy) := sqlite.sqlite3_sql(handle) else {
        return (handle, .none);
    };
    let kept: Prepared = .{
        handle,
        source = failure.text_of(.some(copy)),
        key,
        bytes = source.count,
        used = state.uses,
        is_internal = state.is_internal,
        is_running = true,
    };
    if place == state.prepared.count {
        let .value(_) := state.prepared.push(kept) else {
            return (handle, .none);
        };
        context.live.set(state.object, CONNECTION_PREPARED, state.prepared.count);
    } else {
        _ = sqlite.sqlite3_finalize(state.prepared[place].handle);
        state.prepared[place] = kept;
        state.statistics.prepared_evictions += 1;
    }
    return (handle, .some(place));
};

/// Why nothing runs on the connection now.
const State.refusal := fn(state: *State) -> ?failure.Error {
    if let .some(reason) := state.unusable {
        return .some(failure.create(sqlite.SQLITE_AUTH, f"{reason}; close this connection"));
    }
    return state.ended_reason();
};

/// Where the next prepared statement goes; `.none` when every one kept is at work.
const State.place_free := fn(state: *State) -> ?u64 {
    if state.prepared.count < STATEMENTS_KEPT {
        return state.prepared.count;
    }
    let mut oldest: ?u64 = .none;
    let mut used := u64.maximum;
    for index in 0 .. state.prepared.count {
        let kept := &state.prepared[index];
        if not kept.is_running and kept.used < used {
            oldest = .some(index);
            used = kept.used;
        }
    }
    return oldest;
};

/// Compiles exactly one statement. SQLite ignores what follows the first, so `insert ...; drop ...` would seem to run.
const State.compile := fn(
    state: *mut State,
    source: String,
    flags: c_int,
) -> Result(*mut sqlite.sqlite3_stmt, failure.Error) {
    let mut compiled: ?*mut sqlite.sqlite3_stmt = .none;
    let .some(size) := convert.checked(c_int, source.count) else {
        return .error(invalid("the statement is longer than SQLite takes"));
    };
    let answer := @trace("db.prepare") {
        sqlite.sqlite3_prepare_v3(
            state.handle,
            source.bytes().start,
            size,
            convert.exact(u32, flags),
            &mut compiled,
            .none,
        )
    };
    state.check(answer)!;
    let .some(handle) := compiled else {
        return .error(invalid("there is no statement in this text"));
    };
    let read := failure.text_of(sqlite.sqlite3_sql(handle)).count;
    let rest := queries.syntax.token_next(source, read);
    if let .value(token) := rest and token.kind == .end {
        return handle;
    }
    _ = sqlite.sqlite3_finalize(handle);
    return .error(invalid("a query is one statement, and more follows this one"));
};

/// SQLite takes a missing pointer for null, and an empty text is not null.
const NO_BYTES: u8[1] = .{ 0 };

const start_of := fn(bytes: Slice(*u8)) -> *u8 {
    return if bytes.count == 0 { &NO_BYTES[0] } else { bytes.start };
};

const bind := fn(handle: *mut sqlite.sqlite3_stmt, place: c_int, value: queries.Value) -> c_int {
    // Nothing is copied: the values outlive the statement, which forgets them when it closes.
    return switch value {
        case .null: { sqlite.sqlite3_bind_null(handle, place) };
        case .integer(number): { sqlite.sqlite3_bind_int64(handle, place, number) };
        case .real(number): { sqlite.sqlite3_bind_double(handle, place, number) };
        case .text(words): {
            let bytes := words.bytes();
            sqlite.sqlite3_bind_text64(handle, place, start_of(bytes), bytes.count, .none, sqlite.SQLITE_UTF8)
        };
        case .blob(bytes): { sqlite.sqlite3_bind_blob64(handle, place, start_of(bytes), bytes.count, .none) };
        case .too_large(_): { unreachable("a value SQLite cannot hold was refused before") };
    };
};

/// Prepares the query and binds its values, which must live until `close`. The first `next` runs it.
pub const Connection.statement := fn(
    connection: Connection,
    query: queries.Query,
    site: meta.Location = meta.caller(),
) -> Result(Statement, failure.Error) {
    let state := connection.state;
    meta.check(state.is_open, .assert, "a query on a closed connection");
    let source := query.source();
    // Reading the schema takes a lock too.
    state.work_begin(.{ source, site, started = context.clock.elapsed() });
    let prepared := state.prepare(source, query.text_hash());
    let mut work := state.work_end();
    let .value((handle, place)) := prepared else {
        let .error(problem) := prepared else { unreachable("it was no value") };
        work.hide();
        let mut kept := work.record();
        state.record_end(&mut kept, source, .some(&problem), true);
        return .error(problem);
    };
    let mut statement: Statement = .{
        state,
        handle,
        place,
        work,
        changes_before = sqlite.sqlite3_total_changes64(state.handle),
    };
    state.open_count += 1;
    context.live.set(state.object, CONNECTION_OPEN, state.open_count);
    let is_ready := if state.is_reading and sqlite.sqlite3_stmt_readonly(handle) == 0 { .error(
        snapshot_refused(),
    ) } else {
        statement.bind_all(query.bound())
    };
    if let .error(problem) := is_ready {
        statement.problem = .some(problem);
        statement.close();
        return .error(problem);
    }
    return statement;
};

const Statement.bind_all := fn(
    statement: *mut Statement,
    values: Slice(*queries.Parameter),
) -> Result(void, failure.Error) {
    let wanted := convert.exact(u64, sqlite.sqlite3_bind_parameter_count(statement.handle));
    if wanted != values.count {
        return .error(invalid(f"the statement takes {wanted} values and {values.count} are bound"));
    }
    statement.has_values = values.count > 0;
    for index in 0 .. values.count {
        let value := values[index].value;
        if let .some(reason) := value.refusal() {
            return .error(invalid(f"value {index + 1} {reason}"));
        }
        statement.state.check(bind(statement.handle, convert.exact(c_int, index + 1), value))!;
    }
};

const problem_code := fn(problem: *failure.Error) -> s32 {
    return if let .some(found) := problem.failure() { found.code } else { convert.exact(s32, sqlite.SQLITE_NOMEM) };
};

const Work.record := fn(work: *Work) -> record.Record {
    return .{
        site = work.site,
        thread = context.thread.index,
        started = work.started,
        duration = context.clock.elapsed() - work.started,
        worked = work.worked,
        waited = work.waited,
        flushed = work.flushed,
        rows = work.rows,
    };
};

/// The next row, `.none` after the last. It ends the row before, whose text and blobs are gone.
///
/// A stop ends this statement too when another one or a transaction beside it was what it hit: then this is `stopped`,
/// never an early `.none`. A write with `returning` outside of a transaction may be on the disk all the same.
pub const Statement.next := fn(statement: *mut Statement) -> Result(?Row, failure.Error) {
    if statement.is_done {
        return .value(.none);
    }
    let state := statement.state;
    // Prepared inside a transaction that is over, it would now commit by itself. One that was reset would begin again.
    let has_ended := statement.begun_at.or(state.cursors_ended) != state.cursors_ended;
    let refused := if state.refusal() is .none and has_ended { state.cursors_problem } else { state.refusal() };
    if let .some(problem) := refused {
        statement.is_done = true;
        statement.problem = .some(problem);
        return .error(problem);
    }
    statement.begun_at = .some(state.cursors_ended);
    state.work_begin(statement.work);
    context.live.state_set(state.object, RUNNING);
    let answer := @trace("db.step") { sqlite.sqlite3_step(statement.handle) };
    statement.work = state.work_end();
    context.live.state_set(state.object, if state.depth > 0 { IN_TRANSACTION } else { IDLE });

    if answer == sqlite.SQLITE_ROW {
        statement.work.rows += 1;
        return .value(.some(.{ handle = statement.handle }));
    }
    statement.is_done = true;
    if answer != sqlite.SQLITE_DONE {
        let problem := state.problem_of(answer, statement.has_values);
        statement.problem = .some(problem);
        // A statement that failed has undone itself, and with a full disk SQLite may have undone the transaction.
        state.ended_look(&problem);
        state.committed_look(false);
        return .error(problem);
    }
    state.committed_look(true);
    return .value(.none);
};

/// Outside a transaction a statement commits by itself: tells its changes, or drops them when it failed.
const State.committed_look := fn(state: *mut State, is_done: b8) {
    if sqlite.sqlite3_get_autocommit(state.handle) == 0 {
        return;
    }
    if is_done and state.depth == 0 {
        state.changes_publish();
    } else {
        state.changes_forget();
    }
};

const State.changes_publish := fn(state: *mut State) {
    state.database.notices.publish(state.changes[..state.change_count], state.changes_lost);
    state.changes_forget();
};

const State.changes_forget := fn(state: *mut State) {
    state.change_count = 0;
    state.changes_lost = 0;
};

/// Gives the statement back, records it, and forgets its values. A statement not read to its end stops here. A write
/// with `returning` commits only at its end, so read it until `.none` to hear whether it did: here a failure is logged
/// and recorded, and nobody is told.
#resource.Release
pub const Statement.close := fn(statement: *mut Statement) {
    if not statement.is_open {
        return;
    }
    statement.is_open = false;
    let state := statement.state;
    let handle := statement.handle;
    if statement.is_done {
        _ = sqlite.sqlite3_reset(handle);
    } else {
        statement.end_early();
    }
    let mut kept := statement.work.record();
    if kept.rows == 0 {
        kept.rows = statement.changed();
    }
    kept.scanned = status_take(handle, sqlite.SQLITE_STMTSTATUS_FULLSCAN_STEP);
    kept.sorts = status_take(handle, sqlite.SQLITE_STMTSTATUS_SORT);
    _ = sqlite.sqlite3_clear_bindings(handle);
    if let .some(place) := statement.place {
        state.prepared[place].is_running = false;
    } else {
        _ = sqlite.sqlite3_finalize(handle);
    }
    state.open_count -= 1;
    context.live.set(state.object, CONNECTION_OPEN, state.open_count);
    statement.work.hide();
    let problem: ?*failure.Error = if let .some(found) := &statement.problem { .some(found) } else { .none };
    state.record_end(&mut kept, statement.work.source, problem, true);
};

/// Resets a statement that still stands on a row, which commits what it wrote.
const Statement.end_early := fn(statement: *mut Statement) {
    let state := statement.state;
    let was_autocommit := sqlite.sqlite3_get_autocommit(state.handle) != 0;
    state.work_begin(statement.work);
    let answer := sqlite.sqlite3_reset(statement.handle);
    statement.work = state.work_end();
    if answer != sqlite.SQLITE_OK {
        let problem := state.problem_of(answer, statement.has_values);
        statement.problem = .some(problem);
        state.ended_look(&problem);
    }
    if was_autocommit and state.depth == 0 {
        if answer == sqlite.SQLITE_OK { state.changes_publish(); } else { state.changes_forget(); }
    }
};

const status_take := fn(handle: *mut sqlite.sqlite3_stmt, number: c_int) -> u64 {
    return convert.exact(u64, sqlite.sqlite3_stmt_status(handle, number, 1));
};

/// Rows this statement changed. SQLite keeps the count of the last write, so one that moved no total changed none.
const Statement.changed := fn(statement: *Statement) -> u64 {
    let handle := statement.state.handle;
    if sqlite.sqlite3_total_changes64(handle) == statement.changes_before {
        return 0;
    }
    return convert.exact(u64, sqlite.sqlite3_changes64(handle));
};

/// Keeps and logs what ran. A command of a transaction, no `is_statement`, is counted among no statements.
const State.record_end := fn(
    state: *mut State,
    kept: *mut record.Record,
    source: String,
    problem: ?*failure.Error,
    is_statement: b8,
) {
    kept.source_set(source);
    // What the caller did between two rows makes no statement slow.
    kept.is_slow = kept.worked > state.database.records.slow_limit();
    if let .some(found) := problem {
        kept.code = problem_code(found);
    }
    state.database.records.push(kept);

    if is_statement {
        state.statistics.statements += 1;
        log.count("db.statements", 1);
        log.histogram("db.statement_nanoseconds", kept.worked.nanoseconds());
        context.live.add(state.object, CONNECTION_STATEMENTS);
        context.live.add(state.database.object, database.STATEMENTS);
        context.live.add(state.transaction_object, TRANSACTION_STATEMENTS);
    }
    if live.IS_MEASURING {
        state.cache_measure();
    }

    if let .some(found) := problem {
        state.statistics.failed += 1;
        log.count("db.statements_failed", 1);
        context.live.add(state.object, CONNECTION_FAILED);
        context.live.add(state.database.object, database.FAILED);
        context.live.failed(state.object, found.reason());
        log.warn(
            "a statement failed",
            .{
                sql = kept.source(),
                from = f"{kept.site.file}:{kept.site.line}",
                reason = found.reason(),
                code = kept.code,
                duration = kept.duration,
                path = state.database.path,
            },
        );
    }
    if kept.is_slow {
        state.statistics.slow += 1;
        log.count("db.statements_slow", 1);
        context.live.add(state.database.object, database.SLOW);
        log.warn(
            "a statement was slow",
            .{
                sql = kept.source(),
                from = f"{kept.site.file}:{kept.site.line}",
                plan = if is_statement { state.plan_describe(source) } else { "" },
                worked = kept.worked,
                waited = kept.waited,
                flushed = kept.flushed,
                open_for = kept.duration,
                rows = kept.rows,
                scanned = kept.scanned,
                sorts = kept.sorts,
                path = state.database.path,
            },
        );
    }
};

/// The plan in one line, for the log.
const State.plan_describe := fn(state: *mut State, source: String) -> String {
    let .value(steps) := state.plan_read(context.temporary, source) else {
        return "unknown";
    };
    let mut described := text.Buffer.create(context.temporary);
    for index in 0 .. steps.count {
        let separator := if index == 0 { "" } else { ", " };
        if described.write(f"{separator}{steps[index].detail}") is .error(_) {
            break;
        }
    }
    return described.view();
};

const State.cache_measure := fn(state: *State) {
    let mut current: c_int = 0;
    let mut highest: c_int = 0;
    let answer := sqlite.sqlite3_db_status(
        state.handle,
        sqlite.SQLITE_DBSTATUS_CACHE_USED,
        &mut current,
        &mut highest,
        0,
    );
    if answer == sqlite.SQLITE_OK {
        context.live.set(state.object, CONNECTION_CACHE, convert.exact(u64, current));
    }
};

// Reading.

/// The row a statement stands on, a view that the next `next` ends. A stop of what runs beside it ends it too, and then
/// each value is `.null` and `read` a mismatch.
pub const Row := struct {
    handle: *mut sqlite.sqlite3_stmt;
};

pub const Statement.column_count := fn(statement: *Statement) -> u64 {
    return convert.exact(u64, sqlite.sqlite3_column_count(statement.handle));
};

pub const Statement.column_name := fn(statement: *Statement, index: u64) -> String
requires index < statement.column_count()
{
    return failure.text_of(sqlite.sqlite3_column_name(statement.handle, convert.exact(c_int, index)));
};

/// The column as SQLite stores it. Text that is no UTF-8, which SQLite does not refuse, is a blob.
pub const Row.value := fn(row: Row, index: u64) -> queries.Value
requires index < convert.exact(u64, sqlite.sqlite3_column_count(row.handle))
{
    let column := convert.exact(c_int, index);
    let kind := sqlite.sqlite3_column_type(row.handle, column);
    if kind == sqlite.SQLITE_INTEGER {
        return .integer(sqlite.sqlite3_column_int64(row.handle, column));
    }
    if kind == sqlite.SQLITE_FLOAT {
        return .real(sqlite.sqlite3_column_double(row.handle, column));
    }
    if kind == sqlite.SQLITE_NULL {
        return .null;
    }
    // The pointer is asked for before the size, which belongs to the form the first call gave it.
    let start := if kind == sqlite.SQLITE_TEXT { sqlite.sqlite3_column_text(row.handle, column) } else {
        sqlite.sqlite3_column_blob(row.handle, column)
    };
    let count := convert.exact(u64, sqlite.sqlite3_column_bytes(row.handle, column));
    let bytes: Slice(*u8) = if let .some(held) := start { .{ start = held, count } } else { .{} };
    if kind == sqlite.SQLITE_TEXT and let .value(words) := text.from_utf8(bytes) {
        return .text(words);
    }
    return .blob(bytes);
};

/// The column as a `T`: `row.read(s64, 0)!`.
pub const Row.read := fn(row: Row, T: type, index: u64) -> Result(T, queries.Mismatch)
requires T: queries.Bindable
{
    if sqlite.sqlite3_data_count(row.handle) == 0 {
        return .error(.mismatch);
    }
    return T.from_sql(row.value(index));
};

pub const Changed := struct {
    /// Rows inserted, updated or deleted, those of triggers and foreign keys left out.
    rows: u64;
    /// The rowid of the last row this connection inserted, 0 before the first.
    last_insert_id: s64;
};

/// Runs a statement to its end. Rows it gives are dropped.
pub const Connection.execute := fn(
    connection: Connection,
    query: queries.Query,
    site: meta.Location = meta.caller(),
) -> Result(Changed, failure.Error) {
    let mut statement := connection.statement(query, site)!;
    defer statement.close();
    while statement.next()! is .some(_) limit none {}
    return .{ rows = statement.changed(), last_insert_id = sqlite.sqlite3_last_insert_rowid(connection.state.handle) };
};

/// A whole answer, copied.
pub const Rows := struct {
    columns: Slice(*String);
    /// Row by row.
    values: Slice(*queries.Value);
    count: u64;
};

pub const Rows.row := fn(rows: *Rows, index: u64) -> Slice(*queries.Value)
requires index < rows.count
{
    let width := rows.columns.count;
    return rows.values[index * width .. (index + 1) * width];
};

/// The place of the column called `name`, the first of several.
pub const Rows.column := fn(rows: *Rows, name: String) -> ?u64 {
    for index in 0 .. rows.columns.count {
        if text.equal_ignore_ascii_case(rows.columns[index], name) {
            return index;
        }
    }
    return .none;
};

pub const QueryOptions := struct {
    /// One more row makes the query fail, so an answer is never cut unseen.
    rows_max: u64 = 100000;
};

/// Every row, copied into `memory`.
pub const Connection.query := fn(
    connection: Connection,
    memory: *mut arena.Arena,
    query: queries.Query,
    options: QueryOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Rows, failure.Error) {
    let mut statement := connection.statement(query, site)!;
    defer statement.close();
    let columns := memory.push_slice(String, statement.column_count())!;
    for index in 0 .. columns.count {
        columns[index] = statement.column_name(index).copy(memory)!;
    }
    let mut values: list.DynamicArray(queries.Value) = list.DynamicArray.create(memory);
    let mut count: u64 = 0;
    while let .some(row) := statement.next()! limit none {
        if count == options.rows_max {
            return .error(invalid(f"the query gives more than {options.rows_max} rows"));
        }
        for index in 0 .. columns.count {
            _ = values.push(value_copy(row.value(index), memory)!)!;
        }
        count += 1;
    }
    return .{ columns, values = values.items, count };
};

const value_copy := fn(value: queries.Value, memory: *mut arena.Arena) -> Result(queries.Value, arena.OutOfMemory) {
    return .value(
        switch value {
            case .text(words): { .text(words.copy(memory)!) };
            case .blob(bytes): { .blob(memory.copy(bytes)!) };
            case .null, .integer(_), .real(_), .too_large(_): { value };
        },
    );
};

// Transactions.

/// A statement of this module, which the authorizer lets pass. `is_recorded` keeps it among the database's records.
pub const State.command := fn(
    state: *mut State,
    source: String,
    site: meta.Location = meta.caller(),
    is_recorded: b8 = false,
) -> Result(void, failure.Error) {
    let was_internal := state.is_internal;
    state.is_internal = true;
    defer state.is_internal = was_internal;
    state.work_begin(.{ source, site, started = context.clock.elapsed() });
    let ran := state.command_run(source);
    let mut work := state.work_end();
    work.hide();
    let problem: ?*failure.Error = if let .error(found) := &ran { .some(found) } else { .none };
    if let .some(found) := problem {
        state.ended_look(found);
    }
    if is_recorded {
        let mut kept := work.record();
        state.record_end(&mut kept, source, problem, false);
    }
    return ran;
};

const State.command_run := fn(state: *mut State, source: String) -> Result(void, failure.Error) {
    let (handle, place) := state.prepare(source, hash.wyhash(source.bytes()))!;
    let answer := sqlite.sqlite3_step(handle);
    let failed := if answer == sqlite.SQLITE_DONE or answer == sqlite.SQLITE_ROW { .none } else {
        .some(state.problem_of(answer, false))
    };
    _ = sqlite.sqlite3_reset(handle);
    if let .some(kept) := place {
        state.prepared[kept].is_running = false;
    } else {
        _ = sqlite.sqlite3_finalize(handle);
    }
    if let .some(problem) := failed {
        return .error(problem);
    }
};

pub const State.is_in_transaction := fn(state: *State) -> b8 {
    return sqlite.sqlite3_get_autocommit(state.handle) == 0;
};

/// A full disk, a failed read or somebody who stopped a write makes SQLite undo and end the transaction while the
/// program is still in it. What came next would each commit by itself, so all of it fails with what ended it. So it does
/// in one that can only be rolled back, since what a nested one did could not be undone.
const State.ended_reason := fn(state: *State) -> ?failure.Error {
    if state.depth == 0 {
        return .none;
    }
    if state.ended is .none and not state.is_in_transaction() {
        return .some(failure.create(sqlite.SQLITE_ABORT_ROLLBACK, "SQLite ended the transaction"));
    }
    return state.ended;
};

/// Resets every statement at work, whose next `next` then fails with `stopped`. SQLite forgets a stop only once none is
/// at work, and refuses everything until then, a rollback too.
pub const State.cursors_end := fn(state: *mut State, cause: *failure.Error) {
    let mut count: u64 = 0;
    let mut next := sqlite.sqlite3_next_stmt(state.handle, .none);
    while let .some(handle) := next limit none {
        if sqlite.sqlite3_stmt_busy(handle) == 0 {
            next = sqlite.sqlite3_next_stmt(state.handle, .some(handle));
            continue;
        }
        _ = sqlite.sqlite3_reset(handle);
        count += 1;
        // It may have finalized others, which a virtual table ran for it, so the walk begins again.
        next = sqlite.sqlite3_next_stmt(state.handle, .none);
    }
    if count == 0 {
        return;
    }
    state.cursors_ended += 1;
    let is_stop := *cause is .stopped(_);
    state.cursors_problem = .some(
        if is_stop { failure.create(
            sqlite.SQLITE_INTERRUPT,
            "stopped by hand, with what ran beside it on the connection",
        ) } else {
            failure.create(
                sqlite.SQLITE_INTERRUPT,
                f"ended, since a transaction could not end beside it: {cause.reason()}",
            )
        },
    );
    log.warn(
        "open statements were ended",
        .{ path = state.database.path, statements = count, reason = cause.reason() },
    );
};

/// Runs a command that must not be left out, as a rollback. A stop that is still pending, or that comes before SQLite
/// has begun, would refuse it, so the statements beside it end first or then, and it runs once more.
pub const State.insist := fn(
    state: *mut State,
    source: String,
    site: meta.Location,
    is_recorded: b8 = false,
) -> Result(void, failure.Error) {
    state.stop_settle();
    let first := state.command(source, site, is_recorded);
    let .error(problem) := first else {
        return .value;
    };
    state.cursors_end(&problem);
    // `Database.statement_stop` waits for this guard, so no other stop comes in between.
    state.database.guard.acquire();
    defer state.database.guard.release();
    return state.command(source, site, is_recorded);
};

/// Runs a `commit` or a `release`. One that a stop kept from beginning runs once more, since what it ends has run whole.
/// Every other failure is the caller's to undo and ends no statement.
const State.commit_run := fn(
    state: *mut State,
    source: String,
    site: meta.Location,
    is_recorded: b8 = false,
) -> Result(void, failure.Error) {
    state.stop_settle();
    let first := state.command(source, site, is_recorded);
    if let .error(problem) := first and problem is .stopped(_) and state.is_in_transaction() {
        state.cursors_end(&problem);
        return state.command(source, site, is_recorded);
    }
    return first;
};

const State.stop_settle := fn(state: *mut State) {
    if sqlite.sqlite3_is_interrupted(state.handle) != 0 {
        let cause := stopped();
        state.cursors_end(&cause);
    }
};

/// Refuses everything from now on, for `reason`. A transaction that could not be left stays listed under the place that
/// began it, since it keeps its lock until the connection is closed.
pub const State.give_up := fn(state: *mut State, reason: String, cause: *failure.Error) {
    state.unusable = .some(reason);
    context.live.state_set(state.object, UNUSABLE);
    context.live.failed(state.object, reason);
    let site := state.transaction_site;
    let is_stuck := state.is_in_transaction();
    if is_stuck {
        let is_writing := state.is_writing();
        context.live.state_set(state.transaction_object, TRANSACTION_STUCK);
        context.live.failed(
            state.transaction_object,
            if is_writing { "keeps the write lock until its connection closes" } else {
                "keeps its state until its connection closes"
            },
        );
    }
    log.error(
        "a database connection runs nothing more",
        .{
            path = state.database.path,
            reason,
            cause = cause.reason(),
            transaction = if is_stuck { f"{site.file}:{site.line}" } else { "none" },
            holds_write_lock = is_stuck and state.is_writing(),
        },
    );
};

const State.is_writing := fn(state: *State) -> b8 {
    return sqlite.sqlite3_txn_state(state.handle, "main") == sqlite.SQLITE_TXN_WRITE;
};

/// Whether what ran since the transaction began left a row without its parent, which a commit now would refuse.
pub const State.has_orphans := fn(state: *State) -> b8 {
    let mut now: c_int = 0;
    let mut highest: c_int = 0;
    let answer := sqlite.sqlite3_db_status(
        state.handle,
        sqlite.SQLITE_DBSTATUS_DEFERRED_FKS,
        &mut now,
        &mut highest,
        0,
    );
    return answer == sqlite.SQLITE_OK and now != 0;
};

const State.ended_look := fn(state: *mut State, problem: *failure.Error) {
    if state.depth == 0 or state.is_in_transaction() or state.ended is .some(_) {
        return;
    }
    state.ended = .some(*problem);
    log.warn(
        "SQLite ended a transaction and undid all of it",
        .{ path = state.database.path, reason = problem.reason() },
    );
};

pub const Connection.is_in_transaction := fn(connection: Connection) -> b8 {
    return connection.state.is_in_transaction();
};

/// Runs `body` as one: all it did is on the disk when this returns, or none of it when `body` or the commit fails. It
/// takes the lock for writing at once, so two that read and then write cannot block each other for good.
///
/// A stop that comes once `body` has returned no longer keeps it from the disk.
///
/// Inside another it is a savepoint: its failure undoes what `body` did and leaves the rest to the outer one. Only a
/// failure that made SQLite undo everything, a full disk for one, ends both: whatever `body` made of it, all that runs
/// after it fails with it, and so does this.
///
/// To read alone, use `snapshot`, which keeps no writer waiting.
///
/// ```nya
/// connection.transaction(fn[connection, from, to, amount]() {
///     connection.execute(sql"update accounts set balance = balance - {amount} where id = {from}")!;
///     connection.execute(sql"update accounts set balance = balance + {amount} where id = {to}")!;
/// })!;
/// ```
pub const Connection.transaction := fn(
    connection: Connection,
    $body: fn() -> Result($T, $E),
    site: meta.Location = meta.caller(),
) -> Result(T, E)
requires types.converts(failure.Error, E)
{
    let state := connection.state;
    state.begin(site)!;
    let result := @trace("db.transaction") { body() };
    if let .some(problem) := state.ended_reason() {
        state.undo(problem.reason());
        return .error(problem);
    }
    if let .error(problem) := result {
        state.undo("its body failed");
        return .error(problem);
    }
    if let .error(problem) := state.commit() {
        state.undo(problem.reason());
        return .error(problem);
    }
    return result;
};

const snapshot_refused := fn() -> failure.Error {
    return failure.create(sqlite.SQLITE_READONLY, "nothing is written inside a snapshot");
};

/// Runs `body` over one state of the database: every read in it, the first that comes and all after it, sees what was
/// committed when that first one began, whatever others commit meanwhile. A write in it is `refused`.
///
/// No writer waits for it where there is a write-ahead log, which cannot start over while this lasts. In a rollback
/// journal's file a commit waits until it is over. Inside a transaction or another snapshot `body` just runs, since
/// that one already holds the state.
pub const Connection.snapshot := fn(
    connection: Connection,
    $body: fn() -> Result($T, $E),
    site: meta.Location = meta.caller(),
) -> Result(T, E)
requires types.converts(failure.Error, E)
{
    let state := connection.state;
    if state.depth > 0 {
        return body();
    }
    state.snapshot_begin(site)!;
    let result := @trace("db.snapshot") { body() };
    state.snapshot_end()!;
    return result;
};

/// Only outside of any transaction.
pub const State.snapshot_begin := fn(state: *mut State, site: meta.Location) -> Result(void, failure.Error) {
    state.command("begin deferred", site)!;
    state.transaction_opened(site);
    context.live.state_set(state.transaction_object, TRANSACTION_READING);
    state.is_reading = true;
    state.depth = 1;
};

/// It fails with what made SQLite end the snapshot before its time, or kept it from ending, which leaves the connection
/// unusable.
pub const State.snapshot_end := fn(state: *mut State) -> Result(void, failure.Error) {
    let ended := state.ended_reason();
    if ended is .none and let .error(problem) := state.insist("commit", state.transaction_site) {
        if state.is_in_transaction() {
            state.give_up("a snapshot could not be ended", &problem);
            return .error(problem);
        }
    }
    state.is_reading = false;
    state.depth = 0;
    state.transaction_end();
    if let .some(problem) := ended {
        return .error(problem);
    }
};

const State.transaction_opened := fn(state: *mut State, site: meta.Location) {
    state.transaction_site = site;
    state.transaction_object = context.live.open(&TRANSACTION, state.database.path, site);
    context.live.link_set(state.transaction_object, 0, state.object);
    context.live.state_set(state.object, IN_TRANSACTION);
};

pub const State.begin := fn(state: *mut State, site: meta.Location) -> Result(void, failure.Error) {
    if state.is_reading {
        return .error(snapshot_refused());
    }
    if state.depth == NESTED_MAX {
        return .error(invalid(f"transactions nest at most {NESTED_MAX} deep"));
    }
    if state.depth == 0 {
        state.command("begin immediate", site, true)!;
        state.transaction_opened(site);
    } else {
        // SQLite lets savepoints share a name, and each command takes the innermost.
        state.command("savepoint nya", site)!;
        context.live.add(state.transaction_object, TRANSACTION_NESTED);
    }
    state.changes_before[state.depth] = state.change_count;
    state.depth += 1;
};

/// Ends the innermost of `begin`. When it fails, `undo` must follow.
pub const State.commit := fn(state: *mut State) -> Result(void, failure.Error) {
    if let .some(problem) := state.ended_reason() {
        return .error(problem);
    }
    if state.depth > 1 {
        state.commit_run("release nya", state.transaction_site)!;
        state.depth -= 1;
        return .value;
    }
    state.commit_run("commit", state.transaction_site, true)!;
    state.depth = 0;
    state.changes_publish();
    log.count("db.commits", 1);
    context.live.add(state.database.object, database.COMMITS);
    state.transaction_end();
};

const State.transaction_end := fn(state: *mut State) {
    context.live.close(state.transaction_object);
    state.transaction_object = .{};
    state.ended = .none;
    context.live.state_set(state.object, IDLE);
};

/// Takes back the innermost of `begin`. Where SQLite cannot, the transaction stays the connection's, which runs nothing
/// more.
pub const State.undo := fn(state: *mut State, reason: String) {
    let is_outermost := state.depth == 1;
    if is_outermost and state.is_in_transaction() {
        // What could not be undone in a nested one goes with the whole.
        state.ended = .none;
        let undone := state.insist("rollback", state.transaction_site, true);
        if state.is_in_transaction() and let .error(problem) := undone {
            state.give_up("a transaction could not be rolled back", &problem);
            state.changes_forget();
            return;
        }
    } else if state.is_in_transaction() and state.ended is .none and let .error(problem) := state.savepoint_undo() {
        state.ended = .some(problem);
        log.error(
            "a nested transaction could not be undone, so the whole one will be",
            .{ path = state.database.path, reason = problem.reason() },
        );
    }
    state.depth -= 1;
    // How many of the lost ones a savepoint takes back is not known, so they stay counted.
    state.change_count = math.min(state.change_count, state.changes_before[state.depth]);
    if is_outermost {
        state.changes_forget();
        log.count("db.rollbacks", 1);
        context.live.add(state.database.object, database.ROLLBACKS);
        log.debug("a transaction was rolled back", .{ path = state.database.path, reason });
        state.transaction_end();
    }
};

const State.savepoint_undo := fn(state: *mut State) -> Result(void, failure.Error) {
    state.insist("rollback to nya", state.transaction_site)!;
    state.insist("release nya", state.transaction_site)!;
};

/// Begins a transaction that `commit` or `rollback` ends, for one that no single function spans. Inside another it is a
/// savepoint. Where one function does, use `transaction`, which cannot forget the end.
pub const Connection.begin := fn(
    connection: Connection,
    site: meta.Location = meta.caller(),
) -> Result(void, failure.Error) {
    connection.state.begin(site)!;
};

/// Ends the innermost `begin`; a commit that fails is rolled back.
pub const Connection.commit := fn(connection: Connection) -> Result(void, failure.Error)
requires connection.state.depth > 0 and not connection.state.is_reading
{
    let state := connection.state;
    if let .error(problem) := state.commit() {
        state.undo(problem.reason());
        return .error(problem);
    }
};

/// Undoes all since the innermost `begin`.
pub const Connection.rollback := fn(connection: Connection)
requires connection.state.depth > 0 and not connection.state.is_reading
{
    connection.state.undo("the program asked for it");
};

/// What a checkpoint answered, the pages in the log and those copied from it, -1 where there is no log. What it waited
/// for is `caller.blocker` until the next statement.
pub const CheckpointAnswer := struct {
    code: c_int;
    logged: c_int = -1;
    copied: c_int = -1;
};

pub const State.checkpoint := fn(state: *mut State, mode: c_int, site: meta.Location) -> CheckpointAnswer {
    if sqlite.sqlite3_is_interrupted(state.handle) != 0 {
        // SQLite forgets a stop that hit nothing only with the next statement, and this is none.
        _ = state.run("select 1");
    }
    let mut answer: CheckpointAnswer = .{ code = sqlite.SQLITE_OK };
    state.work_begin(.{ source = "checkpoint", site, started = context.clock.elapsed() });
    @trace("db.checkpoint") {
        answer.code = sqlite.sqlite3_wal_checkpoint_v2(
            state.handle,
            "main",
            mode,
            .some(&mut answer.logged),
            .some(&mut answer.copied),
        );
    }
    let mut work := state.work_end();
    work.hide();
    return answer;
};

// Reading a cell in pieces.

/// One cell that holds bytes, open for reading in pieces, so that a value too big to hold twice is hashed and copied as
/// it comes. It keeps the connection's read transaction until `close`, so it is closed before anything else is run.
pub const CellReader := struct {
    state: *mut State;
    handle: *mut sqlite.sqlite3_blob;
    /// The cell's bytes.
    size: u64;
};

/// The cell of `column` in the row `row` of `table`, which is its rowid.
pub const Connection.cell_open := fn(
    connection: Connection,
    table: queries.Name,
    column: queries.Name,
    row: s64,
    site: meta.Location = meta.caller(),
) -> Result(CellReader, failure.Error) {
    let state := connection.state;
    if let .some(problem) := state.refusal() {
        return .error(problem);
    }
    let table_text := text.c_string(context.temporary, table.view())!;
    let column_text := text.c_string(context.temporary, column.view())!;
    let mut opened: ?*mut sqlite.sqlite3_blob = .none;
    state.work_begin(.{ source = "blob open", site, started = context.clock.elapsed() });
    let answer := sqlite.sqlite3_blob_open(state.handle, "main", table_text, column_text, row, 0, &mut opened);
    let mut work := state.work_end();
    work.hide();
    state.check(answer)!;
    let .some(handle) := opened else {
        return .error(invalid("SQLite opened no cell"));
    };
    state.open_count += 1;
    context.live.set(state.object, CONNECTION_OPEN, state.open_count);
    return CellReader.{ state, handle, size = convert.exact(u64, sqlite.sqlite3_blob_bytes(handle)) };
};

/// Fills `into` with the bytes from `at` on.
pub const CellReader.read := fn(reader: *CellReader, into: Slice(*mut u8), at: u64) -> Result(void, failure.Error) {
    let .some(count) := convert.checked(c_int, into.count) else {
        return .error(invalid("a piece of a cell is longer than SQLite reads"));
    };
    let .some(offset) := convert.checked(c_int, at) else {
        return .error(invalid("a cell is longer than SQLite reads"));
    };
    reader.state.check(sqlite.sqlite3_blob_read(reader.handle, into.start, count, offset))!;
};

pub const CellReader.close := fn(reader: *CellReader) {
    _ = sqlite.sqlite3_blob_close(reader.handle);
    reader.state.open_count -= 1;
    context.live.set(reader.state.object, CONNECTION_OPEN, reader.state.open_count);
};

// Looking.

pub const PlanStep := struct {
    id: s32;
    /// The step this one serves, 0 for none.
    parent: s32;
    /// `SCAN todos` or `SEARCH todos USING INDEX todos_due (due<?)`.
    detail: String;
};

/// How SQLite would run the query. Nothing runs, and no value is looked at.
pub const Connection.plan := fn(
    connection: Connection,
    memory: *mut arena.Arena,
    query: queries.Query,
) -> Result(Slice(*PlanStep), failure.Error) {
    return connection.state.plan_read(memory, query.source())!;
};

const State.plan_read := fn(
    state: *mut State,
    memory: *mut arena.Arena,
    source: String,
) -> Result(Slice(*PlanStep), failure.Error) {
    let handle := state.compile(f"explain query plan {source}", 0)!;
    defer _ = sqlite.sqlite3_finalize(handle);
    let mut steps: list.DynamicArray(PlanStep) = list.DynamicArray.create(memory);
    loop limit none {
        let answer := sqlite.sqlite3_step(handle);
        if answer == sqlite.SQLITE_DONE {
            return steps.items;
        }
        if answer != sqlite.SQLITE_ROW {
            return .error(failure.of_handle(state.handle, answer));
        }
        let detail := failure.text_of(sqlite.sqlite3_column_text(handle, 3)).copy(memory)!;
        _ = steps.push(
            .{
                id = convert.exact(s32, sqlite.sqlite3_column_int64(handle, 0)),
                parent = convert.exact(s32, sqlite.sqlite3_column_int64(handle, 1)),
                detail,
            },
        )!;
    }
};

/// Whether the database answers and its file is still there to be read, and still the one that was opened. SQLite alone
/// would answer from its cache.
pub const Connection.ping := fn(connection: Connection) -> Result(void, failure.Error) {
    let state := connection.state;
    state.command("pragma schema_version")!;
    if state.database.path == database.IN_MEMORY {
        return .value;
    }
    let unreadable := failure.create(sqlite.SQLITE_IOERR_READ, "the database's file cannot be read");
    let .value(opened) := file.File.open(state.database.path) else {
        return .error(unreadable);
    };
    let mut held := opened;
    defer held.close();
    let mut header: u8[database.HEADER_BYTES] = .{};
    if held.read(header[..]) is .error(_) {
        return .error(unreadable);
    }
    let .value(status) := held.information() else {
        return .error(unreadable);
    };
    if status.identity != state.database.store.identity {
        return .error(failure.create(sqlite.SQLITE_CANTOPEN, "another file was put in the place of the database"));
    }
};

// What the other parts do with a connection. An attachment travels only with the scope that declares its type, R-222.

pub const Connection.migrate := migrate.run;
pub const Connection.backup := backup.create;
pub const Connection.compact := backup.compact;
pub const Connection.compact_into := backup.compact_into;
pub const Connection.checkpoint := backup.checkpoint;
pub const Connection.prune := retention.prune;
