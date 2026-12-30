//! What every part of `std/accounts` stands on: the secrets, the limits and the counts that all threads share, and one
//! thread's connection with its store.
scope base;

const aead := scope "std/crypto/aead";
const arena := scope "std/arena";
const atomic := scope "std/atomic";
const db := scope "std/db";
const error := scope "std/error";
const hash := scope "std/crypto/hash";
const log := scope "std/log";
const meta := scope "std/meta";
const model := scope "std/accounts/model";
const orm := scope "std/orm";
const passkey := scope "std/accounts/passkey";
const password := scope "std/accounts/password";
const proof := scope "std/accounts/internal/proof";
const queries := scope "std/sql";
const risk := scope "std/accounts/risk";
const seal := scope "std/crypto/seal";
const secrets := scope "std/crypto/secret";
const throttle := scope "std/accounts/throttle";
const thread := scope "std/thread";
const time := scope "std/time";

pub const .{ sql, Store, Query } := scope "std/orm/schema"(.{ models = model.MODELS });

pub const SECRET_BYTES_MIN: u64 = seal.SECRET_BYTES_MIN;

pub const Registration := enum u8 {
    /// Only the program makes accounts.
    closed;
    invited;
    open;
};

pub const SessionOptions := struct {
    /// Without use for this long a session ends.
    idle: time.Duration = time.hours(14 * 24);
    /// However much it is used.
    longest: time.Duration = time.hours(90 * 24);
    /// Of one account. One more ends the one used longest ago.
    count_max: u64 = 16;
};

pub const Options := struct {
    /// One secret of at least `SECRET_BYTES_MIN` random bytes, kept outside the database, and the one before it while
    /// rows and tokens made with that are about. Everything that needs a key derives its own from it. It outlives the
    /// value `create` gives.
    secrets: seal.Secrets;
    registration: Registration = .invited;
    /// What an authenticator application calls the service.
    issuer: String;
    /// Without it there are no passkeys.
    party: ?passkey.Party = .none;
    session: SessionOptions = .{};
    policy: risk.Policy = .{};
    throttle: throttle.Options = .{};
    /// Hashes at one time, each 64 MiB.
    hashes: u32 = 4;
    /// Whether a password is on a list of common ones. One that is cannot be chosen, and weighs against a login.
    is_password_common: fn(typed: String) -> b8 = nothing_is_common;
    /// Whether a stranger may take a name, given in lower case: `admin` and what else speaks for the service may not.
    is_name_allowed: fn(folded: String) -> b8 = every_name_is_allowed;
    /// Sends a notice on, `mailer.notice` of `std/http/auth/mail` for one. It only queues, since a login waits for it,
    /// and is false where it could not. Without one a login that looks like someone else's is recorded and let in.
    notice: ?fn(notice: *Notice) -> b8 = .none;
    /// Called inside the transaction that deletes an account, before its row goes, for what no table's own rule takes
    /// along: `fn(id) { this_thread_files().forget(id) }`. Its error keeps the account.
    is_deleting: ?fn(id: proof.AccountId) -> Result(void, error.Error) = .none;
    /// How long what was done to accounts stays on record, `.none` for good.
    records_kept: ?time.Duration = .none;
};

const every_name_is_allowed := fn(_: String) -> b8 {
    return true;
};

const nothing_is_common := fn(_: String) -> b8 {
    return false;
};

pub const NoticeKind := enum u8 {
    /// `code` finishes a login. Whoever is told nothing cannot finish it.
    login_code;
    /// Someone types wrong codes of the second factor, and so has the password.
    second_factor_failed;
    second_factor_reset;
    /// An administrator drew codes that set a new password.
    recovery_drawn;
    /// Very many logins failed at the name within a day.
    password_guessed;
};

/// What an account's owner should hear of, at the address they proved. Its texts last as long as the call.
#secret
@not(Formattable)
pub const Notice := struct {
    kind: NoticeKind;
    to: String;
    name: String;
    code: String = "";
    life: time.Duration = .{};
};

/// One for the program, made before its threads.
@synchronizes
pub const Shared := struct {
    options: Options;
    keeper: password.Keeper;
    throttle: throttle.Throttle;
    watch: risk.Watch;
    /// Seals what a row has to give back, as an authenticator's secret.
    row_key: *mut aead.Key;
    row_key_previous: ?*mut aead.Key;
    /// Sessions used again, whose times wait to be written with those of others, `touch_note`.
    touches: thread.Mutex(Touches);
    /// The id of the last attempt whose address `sweep` emptied, so that it reads only the attempts after it.
    addresses_scrubbed: atomic.Atomic(s64) = .{};
};

pub const Shared.create := fn(options: Options, site: meta.Location = meta.caller()) -> Result(Shared, error.Error)
requires
    options.policy.is_valid() and
    options.session.count_max > 0 and options.session.idle > time.minutes(1) and
    options.session.longest >= options.session.idle
{
    let mut keeper := password.Keeper.create(
        .{ secret = options.secrets.current(), previous = options.secrets.previous(), concurrent = options.hashes },
        site,
    )!;
    defer(.error) keeper.destroy();
    let mut slowed := throttle.Throttle.create(options.throttle, site)!;
    defer(.error) slowed.destroy();
    let mut watch := risk.Watch.create(site)!;
    defer(.error) watch.destroy();
    let row_key := row_key_create(options.secrets.current(), site)!;
    defer(.error) row_key.destroy();
    let row_key_previous := if let .some(previous) := options.secrets.previous() {
        .some(row_key_create(previous, site)!)
    } else {
        .none
    };
    let touches := thread.Mutex.create(Touches, .{}, .{ name = "account touches" }, site)!;
    return Shared.{ options, keeper, throttle = slowed, watch, row_key, row_key_previous, touches };
};

#resource.Release
pub const Shared.destroy := fn(shared: *mut Shared) {
    shared.keeper.destroy();
    shared.throttle.destroy();
    shared.watch.destroy();
    shared.touches.destroy();
    shared.row_key.destroy();
    if let .some(previous) := shared.row_key_previous {
        previous.destroy();
    }
};

const row_key_create := fn(source: secrets.Sensitive, site: meta.Location) -> Result(*mut aead.Key, arena.OutOfMemory) {
    let row_key := context.allocator.push(aead.Key, site)!;
    let mut key: secrets.Scratch(hash.BLAKE2B_KEY_BYTES_MAX) = .{};
    defer secrets.wipe(key.bytes[..]);
    let count := hash.blake2b_key(source, &mut key);
    let mut derived: secrets.Scratch(aead.KEY_BYTES) = .{};
    defer secrets.wipe(derived.bytes[..]);
    hash.blake2b_fill(derived.bytes[..], key.bytes[0 .. count], "nya-accounts-row-v1".bytes());
    row_key.set(derived.bytes[..], site);
    return row_key;
};

/// One thread's hold on the accounts. Every function that takes it does its writes in one transaction, or in a
/// savepoint of the caller's, so a crash leaves either all of an operation or none.
///
/// An `error.Error` always means that the question could not be answered, a database away or no memory left, and is
/// never a verdict: a refusal is a value. So no fault can read as "not enrolled" or "not found".
pub const Accounts := struct {
    shared: *Shared;
    connection: db.Connection;
    store: Store;
};

pub const Accounts.open := fn(
    shared: *Shared,
    connection: db.Connection,
    site: meta.Location = meta.caller(),
) -> Result(Accounts, error.Error) {
    spent_set_aside(connection)!;
    let store := Store.open(connection, .{}, site)!;
    defer(.error) store.close();
    spent_carry_over(connection)!;
    return Accounts.{ shared, connection, store };
};

// The table of spent tokens kept the digest of a token as hexadecimal text and its key was that text. It has an integer
// key now, and the digest's own 32 bytes in a column of its own, and SQLite changes no key of a table: `orm` refuses to
// open such a database. So the old table is set aside before the store's migration makes the new one, and its rows,
// where they are a digest, are carried over after it. A token spent before the upgrade stays spent.

const raw_sql := queries.sql;

/// Whether the database has the table as the version before this one made it, and whether it has the table set aside
/// of a start that was cut short.
const SpentState := struct {
    is_old: b8;
    is_set_aside: b8;
};

const spent_state := fn(connection: db.Connection) -> Result(SpentState, error.Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let found := connection.query(
        context.temporary,
        raw_sql"select exists(select 1 from pragma_table_info('account_spent') where name = 'hash' and lower(type) = 'text'), exists(select 1 from sqlite_schema where type = 'table' and name = 'account_spent_old')",
    )!;
    let row := found.row(0);
    return .value(.{ is_old = flag_of(row[0]), is_set_aside = flag_of(row[1]) });
};

const flag_of := fn(value: queries.Value) -> b8 {
    return switch value {
        case .integer(number): { number != 0 };
        case _: { false };
    };
};

/// Before the store opens: renames the old table, and drops its index, which the new table's would meet by name.
const spent_set_aside := fn(connection: db.Connection) -> Result(void, error.Error) {
    if not spent_state(connection)!.is_old {
        return;
    }
    connection.migrate(
        fn[connection]() {
            // Planned inside the transaction, where a thread that began at the same time has finished.
            if not spent_state(connection)!.is_old {
                return .value(.{});
            }
            let steps := context.temporary.push_uninitialized(db.Step, 2)!;
            steps[0] = .{
                name = "account_spent: drop the index of the old table",
                query = raw_sql"drop index if exists account_spent_expires_index",
            };
            steps[1] = .{
                name = "account_spent: set the old table aside",
                query = raw_sql"alter table account_spent rename to account_spent_old",
            };
            return .value(.{ steps });
        },
    )!;
};

/// After the store opened: moves the digests of the old table into the new one, and drops the old one. A text that is
/// not 64 hexadecimal digits was no digest of a token and is left behind.
const spent_carry_over := fn(connection: db.Connection) -> Result(void, error.Error) {
    if not spent_state(connection)!.is_set_aside {
        return;
    }
    connection.migrate(
        fn[connection]() {
            if not spent_state(connection)!.is_set_aside {
                return .value(.{});
            }
            let steps := context.temporary.push_uninitialized(db.Step, 2)!;
            steps[0] = .{
                name = "account_spent: carry the spent tokens over",
                query = raw_sql"insert into account_spent (hash, expires) select unhex(hash), expires from account_spent_old where length(hash) = 64 and unhex(hash) is not null on conflict do nothing",
            };
            steps[1] = .{ name = "account_spent: drop the old table", query = raw_sql"drop table account_spent_old" };
            return .value(.{ steps });
        },
    )!;
};

/// The connection stays open.
#resource.Release
pub const Accounts.close := fn(accounts: *mut Accounts) {
    accounts.store.close();
};

pub const id_of := fn(account: orm.Id(model.Account)) -> proof.AccountId {
    return proof.AccountId.(s64.(account));
};

pub const key_of := fn(account: proof.AccountId) -> orm.Id(model.Account) {
    return orm.Id(model.Account).(s64.(account));
};

pub const key_of := fn(session: proof.SessionId) -> orm.Id(model.Session) {
    return orm.Id(model.Session).(s64.(session));
};

/// Whether the account has an authenticator in use.
pub const has_authenticator := fn(accounts: *Accounts, account: orm.Id(model.Account)) -> Result(b8, error.Error) {
    let on := orm.where(model.Authenticator, .account, .equal, account).where_none(.sealed, false);
    return accounts.store.account_authenticators.count(on)! > 0;
};

const TOUCHES_MAX: u64 = 256;
/// Touches wait this long at most for others, so that the sessions used within it are written in one transaction.
const TOUCHES_WAIT: time.Duration = time.seconds(1);

/// A session that was used again, with the times it is to be given.
pub const Touch := struct {
    session: orm.Id(model.Session) = .{};
    used: time.Instant = .{};
    expires: time.Instant = .{};
};

/// Touches that wait for others, and when the last were written.
const Touches := struct {
    rows: Touch[TOUCHES_MAX] = .{};
    count: u64 = 0;
    written: time.Instant = .{};
};

/// Notes that a session was used again. A touch that comes a second after the last were written is written at once,
/// with those that wait; one that comes sooner waits for the next to come after that second, or for `sweep`, or until
/// 256 wait. So the sessions of a busy second are written in one transaction instead of one each. A touch that is lost
/// with the process costs its session a slide of its expiry, and nothing else.
pub const touch_note := fn(accounts: *Accounts, touch: Touch) -> Result(void, error.Error) {
    let mut batch := Touches.{};
    accounts.shared.touches.locked(
        fn[touch, mut batch](held) {
            if held.count == TOUCHES_MAX {
                batch = *held;
                held.count = 0;
            }
            held.rows[held.count] = touch;
            held.count += 1;
            if batch.count > 0 or touch.used - held.written < TOUCHES_WAIT {
                return;
            }
            batch = *held;
            held.count = 0;
            held.written = touch.used;
        },
    );
    touches_write(accounts, &batch)!;
};

/// Writes the touches that wait. `sweep` does it, so none waits longer than between two sweeps.
pub const touch_flush := fn(accounts: *Accounts) -> Result(void, error.Error) {
    let mut batch := Touches.{};
    accounts.shared.touches.locked(
        fn[mut batch](held) {
            batch = *held;
            held.count = 0;
        },
    );
    touches_write(accounts, &batch)!;
};

const touches_write := fn(accounts: *Accounts, batch: *Touches) -> Result(void, error.Error) {
    if batch.count == 0 {
        return .value(.{});
    }
    let touched := batch.rows[0 .. batch.count];
    accounts.connection.transaction(
        fn[accounts, touched]() -> Result(void, error.Error) {
            for each in touched {
                // Only its times, and only while it is live, so a session ended meanwhile stays ended.
                _ = accounts.store.execute(
                    sql"update account_sessions set used = {each.used}, expires = {each.expires}
                        where id = {each.session} and revoked is null",
                )!;
            }
        },
    )!;
    return .value(.{});
};

/// Whoever does something to an account: a person, or `.none` for the program.
pub const Actor := ?proof.AccountId;

/// Whether `account`'s owner can be told anything.
pub const can_notify := fn(accounts: *Accounts, account: *model.Account) -> b8 {
    return accounts.shared.options.notice is .some(_) and account.email is .some(_);
};

/// Tells the owner, after the transaction that did it. False where nobody can be told or the notice was not taken.
pub const notify := fn(
    accounts: *Accounts,
    account: *model.Account,
    kind: NoticeKind,
    code: String = "",
    life: time.Duration = .{},
) -> b8 {
    let .some(send) := accounts.shared.options.notice else {
        return false;
    };
    let .some(address) := account.email else {
        return false;
    };
    let was_queued := send(&.{ kind, to = address, name = account.name, code, life });
    log.info("an owner was told", .{ kind, account = s64.(account.id), was_queued });
    return was_queued;
};

/// Writes down what was done, in the transaction that does it, so nothing happens unrecorded.
pub const record := fn(
    accounts: *Accounts,
    actor: Actor,
    account: orm.Id(model.Account),
    action: model.Action,
    reason: String = "",
) -> Result(void, error.Error) {
    let by: ?s64 = if let .some(person) := actor { .some(s64.(person)) } else { .none };
    let mut row := model.Record.{ id = .{}, actor = by, account = s64.(account), action, reason };
    accounts.store.account_records.insert(&mut row)!;
    log.count("accounts.records", 1);
    log.info("an account changed", .{ action, account = s64.(account), actor = by });
};

/// Marks a sealed token as used. False for one that was, however many threads ask at once, since the table takes a digest
/// one time.
pub const spend := fn(accounts: *Accounts, sealed: String, expires: time.Instant) -> Result(b8, error.Error) {
    let digest := hash.sha256(sealed.bytes());
    let changed := accounts.store.execute(
        sql"insert into account_spent (hash, expires) values ({digest.bytes[..]}, {expires}) on conflict do nothing",
    )!;
    return changed == 1;
};

/// Seals what only `account`'s row may give back: moved to another row it does not open.
pub const row_seal := fn(
    accounts: *Accounts,
    purpose: String,
    account: orm.Id(model.Account),
    plaintext: secrets.Sensitive,
    memory: *mut arena.Arena,
) -> Result(String, error.Error) {
    return seal.seal(accounts.shared.row_key, f"{purpose}:{s64.(account)}", plaintext, memory)!;
};

/// The caller wipes it.
pub const row_open := fn(
    accounts: *Accounts,
    purpose: String,
    account: orm.Id(model.Account),
    sealed: String,
    memory: *mut arena.Arena,
) -> Result(secrets.Opened, error.Error) {
    let bound := f"{purpose}:{s64.(account)}";
    if let .some(previous) := accounts.shared.row_key_previous {
        if let .value(opened) := seal.open(accounts.shared.row_key, bound, sealed, memory) {
            return opened;
        }
        return seal.open(previous, bound, sealed, memory)!;
    }
    return seal.open(accounts.shared.row_key, bound, sealed, memory)!;
};

/// Whether a write failed because the value is another row's already.
pub const is_taken := fn(failure: *orm.Error) -> b8 {
    return switch failure {
        case .constraint(broken): { broken.kind == .unique or broken.kind == .primary_key };
        case _: { false };
    };
};

pub const Swept := struct {
    sessions: u64 = 0;
    challenges: u64 = 0;
    links: u64 = 0;
    spent: u64 = 0;
    attempts: u64 = 0;
    invites: u64 = 0;
    records: u64 = 0;
    addresses: u64 = 0;
};

const ATTEMPTS_KEPT: time.Duration = time.hours(90 * 24);
const ADDRESSES_KEPT: time.Duration = time.hours(7 * 24);
/// Failed attempts kept, the latest: a flood costs this much room and no more. Those that opened a session stay, since
/// they are what makes a device known.
const ATTEMPTS_FAILED_MAX: s64 = 1000000;
/// Ended sessions stay this long, so that a token stolen from one still trips the wire.
const SESSIONS_KEPT: time.Duration = time.hours(30 * 24);

/// Rows one statement of `sweep` changes, so that the database's one writer is let go every few milliseconds, and the
/// ids one scrub of addresses looks at.
const SWEEP_ROWS: u64 = 5000;
/// Statements `sweep` runs for one table at most. What is left goes on at the next.
const SWEEP_ROUNDS: u64 = 1000;

/// Deletes what has no more use, a bounded batch at a time. Nothing it deletes would still be accepted, so a program
/// that forgets to call it, once an hour, loses room and no safety.
pub const sweep := fn(accounts: *Accounts) -> Result(Swept, error.Error) {
    let now := context.clock.now();
    let store := &accounts.store;
    let ended := now - SESSIONS_KEPT;
    let old := now - ATTEMPTS_KEPT;
    let shown := now - ADDRESSES_KEPT;
    touch_flush(accounts)!;
    // Read by itself, so that the statement compares the bare key and reads the old rows alone.
    let counted := store.first(context.temporary, sql"select max(id) as newest from account_attempts")!;
    let newest := if let .some(row) := counted and let .some(id) := row.newest { s64.(id) } else { 0 };
    let failed_until := orm.Id(model.Attempt).(newest - ATTEMPTS_FAILED_MAX);
    let swept := Swept.{
        sessions = sweep_batches(
            store,
            sql"delete from account_sessions where id in (select id from account_sessions
                where expires < {ended} or revoked < {ended} limit {SWEEP_ROWS})",
        )!,
        challenges = sweep_batches(
            store,
            sql"delete from account_challenges where id in (select id from account_challenges
                where expires < {now} limit {SWEEP_ROWS})",
        )!,
        links = sweep_batches(
            store,
            sql"delete from account_links where id in (select id from account_links
                where expires < {now} limit {SWEEP_ROWS})",
        )!,
        spent = sweep_batches(
            store,
            sql"delete from account_spent where id in (select id from account_spent
                where expires < {now} limit {SWEEP_ROWS})",
        )!,
        attempts = sweep_batches(
            store,
            sql"delete from account_attempts where id in (select id from account_attempts
                where at < {old} or (has_opened = false and id <= {failed_until}) limit {SWEEP_ROWS})",
        )!,
        invites = sweep_batches(
            store,
            sql"delete from account_invites where id in (select id from account_invites
                where expires < {ended} limit {SWEEP_ROWS})",
        )!,
        records = if let .some(kept) := accounts.shared.options.records_kept {
            sweep_batches(
                store,
                sql"delete from account_records where id in (select id from account_records
                    where at < {now - kept} limit {SWEEP_ROWS})",
            )!
        } else {
            0
        },
        addresses = addresses_scrub(accounts, shown)!,
    };
    accounts.shared.watch.sweep(now);
    log.debug("the accounts were swept", .{ swept });
    return swept;
};

/// Runs a statement that changes at most `SWEEP_ROWS` rows until one changes fewer, and says how many it changed in all.
/// Each statement is a transaction of its own, so a login that waits for the writer gets its turn between two.
const sweep_batches := fn(store: *Store, query: Query(void)) -> Result(u64, error.Error) {
    let mut swept: u64 = 0;
    for _ in 0 .. SWEEP_ROUNDS {
        let rows := store.execute(query)!;
        swept += rows;
        if rows < SWEEP_ROWS {
            return swept;
        }
        thread.yield();
    }
    return swept;
};

/// Empties the addresses of attempts a week old. Ids grow with time, so every attempt up to the newest one that is a
/// week old is due, and what an earlier sweep emptied is skipped by remembering its last id: a sweep reads the attempts
/// that grew old since the one before, not all that are left until the 90 days. A restart goes over them once more.
const addresses_scrub := fn(accounts: *Accounts, shown: time.Instant) -> Result(u64, error.Error) {
    let store := &accounts.store;
    let due := store.first(
        context.temporary,
        sql"select id from account_attempts where at < {shown} order by at desc limit 1",
    )!;
    let .some(newest) := due else {
        return 0;
    };
    let last := s64.(newest.id);
    let scrubbed := &accounts.shared.addresses_scrubbed;
    let mut cursor := scrubbed.load(.relaxed);
    if cursor == 0 {
        let first := store.first(context.temporary, sql"select min(id) as oldest from account_attempts")!;
        cursor = if let .some(row) := first and let .some(id) := row.oldest { s64.(id) - 1 } else { 0 };
    }
    let mut changed: u64 = 0;
    for _ in 0 .. SWEEP_ROUNDS {
        if cursor >= last {
            break;
        }
        let window_end := if last - cursor > s64.(SWEEP_ROWS) { cursor + s64.(SWEEP_ROWS) } else { last };
        let from := orm.Id(model.Attempt).(cursor);
        let to := orm.Id(model.Attempt).(window_end);
        changed += store.execute(
            sql"update account_attempts set address = '' where id > {from} and id <= {to} and address <> ''",
        )!;
        cursor = window_end;
        thread.yield();
    }
    scrubbed.store(cursor, .relaxed);
    return changed;
};
