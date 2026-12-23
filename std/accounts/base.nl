//! What every part of `std/accounts` stands on: the secrets, the limits and the counts that all threads share, and one
//! thread's connection with its store.
scope base;

const aead := scope "std/crypto/aead";
const arena := scope "std/arena";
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
const risk := scope "std/accounts/risk";
const seal := scope "std/crypto/seal";
const secrets := scope "std/crypto/secret";
const throttle := scope "std/accounts/throttle";
const time := scope "std/time";

pub const .{ sql, Store } := scope "std/orm/schema"(.{ models = model.MODELS });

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
    return Shared.{ options, keeper, throttle = slowed, watch, row_key, row_key_previous };
};

#resource.Release
pub const Shared.destroy := fn(shared: *mut Shared) {
    shared.keeper.destroy();
    shared.throttle.destroy();
    shared.watch.destroy();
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
    return Accounts.{ shared, connection, store = Store.open(connection, .{}, site)! };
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

/// Marks a sealed token as used. False for one that was, however many threads ask at once, since the table takes a key
/// one time.
pub const spend := fn(accounts: *Accounts, sealed: String, expires: time.Instant) -> Result(b8, error.Error) {
    let key := f"{hash.sha256(sealed.bytes())}";
    let changed := accounts.store.execute(
        sql"insert into account_spent (hash, expires) values ({key}, {expires}) on conflict do nothing",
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
        case .constraint(broken) { broken.kind == .unique or broken.kind == .primary_key }
        case _ { false }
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

/// Deletes what has no more use. Nothing it deletes would still be accepted, so a program that forgets to call it, once
/// an hour, loses room and no safety.
pub const sweep := fn(accounts: *Accounts) -> Result(Swept, error.Error) {
    let now := context.clock.now();
    let store := &accounts.store;
    let ended := now - SESSIONS_KEPT;
    let old := now - ATTEMPTS_KEPT;
    let shown := now - ADDRESSES_KEPT;
    // Read by itself, so that the statement compares the bare key and reads the old rows alone.
    let counted := store.first(context.temporary, sql"select max(id) as newest from account_attempts")!;
    let newest := if let .some(row) := counted and let .some(id) := row.newest { s64.(id) } else { 0 };
    let failed_until := orm.Id(model.Attempt).(newest - ATTEMPTS_FAILED_MAX);
    let swept := Swept.{
        sessions = store.execute(sql"delete from account_sessions where expires < {ended} or revoked < {ended}")!,
        challenges = store.execute(sql"delete from account_challenges where expires < {now}")!,
        links = store.execute(sql"delete from account_links where expires < {now}")!,
        spent = store.execute(sql"delete from account_spent where expires < {now}")!,
        attempts = store.execute(
            sql"delete from account_attempts where at < {old} or (has_opened = false
                and id <= {failed_until})",
        )!,
        invites = store.execute(sql"delete from account_invites where expires < {ended}")!,
        records = if let .some(kept) := accounts.shared.options.records_kept {
            store.execute(sql"delete from account_records where at < {now - kept}")!
        } else {
            0
        },
        addresses = store.execute(sql"update account_attempts set address = '' where at < {shown} and address <> ''")!,
    };
    accounts.shared.watch.sweep(now);
    log.debug("the accounts were swept", .{ swept });
    return swept;
};
