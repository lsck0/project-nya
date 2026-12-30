//! Accounts themselves: making, finding, closing and deleting them, their passwords, and the invites to make one.
//!
//! ```nya
//! let made := account.create(&accounts, .none, .{ name = "ada", password = .some(typed) }, memory)!;
//! ```
scope account;

const arena := scope "std/arena";
const base := scope "std/accounts/base";
const convert := scope "std/convert";
const error := scope "std/error";
const log := scope "std/log";
const model := scope "std/accounts/model";
const one_time := scope "std/accounts/one_time";
const orm := scope "std/orm";
const password := scope "std/accounts/password";
const proof := scope "std/accounts/internal/proof";
const queries := scope "std/sql";
const secrets := scope "std/crypto/secret";
const sessions := scope "std/accounts/internal/sessions";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const time := scope "std/time";

const sql := base.sql;
const Accounts := base.Accounts;
const Account := model.Account;
const Invite := model.Invite;

pub const NAME_BYTES_MAX: u64 = 63;
pub const HANDLE_BYTES: u64 = 16;
pub const PAGE_COUNT_MAX: u64 = 100;
const REASON_BYTES_MAX: u64 = 199;
const INVITE_LIFE: time.Duration = time.hours(7 * 24);
const INVITES_OPEN_MAX: u64 = 20;

pub const New := struct {
    name: String;
    /// `.none` for one that will sign in by a passkey or a provider.
    password: ?password.Typed = .none;
    invite: ?one_time.Code = .none;
};

/// Why there is no new account. Whoever registers hears it all: that a name is taken shows in the refusal either way.
pub const Refusal := enum u8 {
    closed;
    name_malformed;
    /// `Options.is_name_allowed` keeps it for the service.
    name_reserved;
    name_taken;
    password_too_short;
    password_too_long;
    password_common;
    /// Unknown, used, or too old.
    invite_refused;
    /// Every slot to hash a password in is taken. Later it may go.
    busy;
};

pub const Made := union {
    account: Account;
    refused: Refusal;
};

/// The form a name is compared in, lower case. A name is 1 to `NAME_BYTES_MAX` ASCII letters, digits, `.`, `_` and `-`,
/// so none can be written that looks like another's in a different alphabet.
pub const name_fold := fn(
    name: String,
    memory: *mut arena.Arena,
) -> Result(String, union { name_malformed; out_of_memory; }) {
    if name.count == 0 or name.count > NAME_BYTES_MAX {
        return .error(.name_malformed);
    }
    for byte in name.bytes() {
        if not (text.is_letter_or_digit(*byte) or *byte == '.' or *byte == '_' or *byte == '-') {
            return .error(.name_malformed);
        }
    }
    return text.to_ascii_lower(memory, name)!;
};

/// Makes an account by the program's own word, whatever `Options.registration` says and without an invite.
pub const create := fn(
    accounts: *Accounts,
    actor: base.Actor,
    new: New,
    memory: *mut arena.Arena,
) -> Result(Made, error.Error) {
    return make(accounts, actor, new, false, false, .none, memory)!;
};

/// Makes an account for a stranger, as far as `Options.registration` allows. `handle` is `.none` but for a passkey,
/// which was told one before there was an account.
pub const register := fn(
    accounts: *Accounts,
    new: New,
    handle: ?Slice(*u8),
    memory: *mut arena.Arena,
) -> Result(Made, error.Error) {
    return switch accounts.shared.options.registration {
        case .closed: { .value(.refused(.closed)) };
        case .invited: { make(accounts, .none, new, true, true, handle, memory)! };
        case .open: { make(accounts, .none, new, true, false, handle, memory)! };
    };
};

const make := fn(
    accounts: *Accounts,
    actor: base.Actor,
    new: New,
    is_stranger: b8,
    needs_invite: b8,
    handle: ?Slice(*u8),
    memory: *mut arena.Arena,
) -> Result(Made, error.Error) {
    let folded := switch name_fold(new.name, memory) {
        case .value(name): { name };
        case .error(.name_malformed): {
            return .value(.refused(.name_malformed));
        };
        case .error(.out_of_memory): {
            return .error(error.create(.out_of_memory, "no memory is left"));
        };
    };
    if is_stranger and not accounts.shared.options.is_name_allowed(folded) {
        return .value(.refused(.name_reserved));
    }
    let mut invite: ?one_time.Hash = .none;
    if needs_invite {
        invite = if let .some(code) := new.invite { one_time.hash_of(code.reveal()) } else { .none };
        // Before the hash, so that nobody spends this machine's time without one that is open.
        if not invite_is_open(accounts, invite)! {
            return .value(.refused(.invite_refused));
        }
    }
    let mut stored: ?String = .none;
    if let .some(typed) := new.password {
        switch password_prepare(accounts, typed, .stranger(accounts.shared.watch.name_key(new.name)), memory)! {
            case .stored(made): { stored = .some(made); };
            case .refused(why): {
                return .value(.refused(why));
            };
        }
    }
    let mut drawn: u8[HANDLE_BYTES] = .{};
    secrets.entropy_fill(drawn[..])!;
    let mut row := Account.{
        id = .{},
        name = new.name,
        name_folded = folded,
        handle = memory.copy(handle.or(drawn[..]))!,
        password = stored,
    };
    let refusal := accounts.connection.transaction(
        fn[accounts, actor, invite, mut row]() -> Result(?Refusal, error.Error) {
            // The transaction writes from its start, so what is free here is free when the row goes in.
            let same := orm.where(Account, .name_folded, .equal, row.name_folded);
            if accounts.store.accounts.count(same)! > 0 {
                return .value(.some(.name_taken));
            }
            let now := context.clock.now();
            if let .some(hash) := invite {
                let spent := accounts.store.execute(
                    sql"update account_invites set used = {now} where hash = {hash.bytes[..]} and used is null
                        and expires > {now}",
                )!;
                if spent == 0 {
                    return .value(.some(.invite_refused));
                }
            }
            accounts.store.accounts.insert(&mut row)!;
            if let .some(hash) := invite {
                _ = accounts.store.execute(
                    sql"update account_invites set used_by = {row.id} where hash = {hash.bytes[..]}",
                )!;
            }
            base.record(accounts, actor, row.id, .created)!;
            return .value(.none);
        },
    )!;
    if let .some(why) := refusal {
        log.info("no account was made", .{ why });
        return .value(.refused(why));
    }
    log.count("accounts.created", 1);
    return .value(.account(row));
};

/// A password ready for a row, hashed before a transaction so that the database waits for no hash.
pub const Prepared := union {
    #secret
    stored: String;
    refused: Refusal;
};

pub const password_prepare := fn(
    accounts: *Accounts,
    typed: password.Typed,
    asker: password.Asker,
    memory: *mut arena.Arena,
) -> Result(Prepared, error.Error) {
    if accounts.shared.options.is_password_common(String.(typed)) {
        return .value(.refused(.password_common));
    }
    return switch accounts.shared.keeper.store(typed, asker, memory) {
        case .value(stored): { .value(.stored(String.(stored))) };
        case .error(.too_short): { .value(.refused(.password_too_short)) };
        case .error(.too_long): { .value(.refused(.password_too_long)) };
        case .error(.busy): { .value(.refused(.busy)) };
        case .error(.entropy_unavailable): { .error(.entropy_unavailable) };
        case .error(.out_of_memory): { .error(.out_of_memory) };
    };
};

pub const find := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    memory: *mut arena.Arena,
) -> Result(?Account, error.Error) {
    return accounts.store.accounts.find(memory, base.key_of(id))!;
};

/// `.none` for a name nobody has and for one nobody could have.
pub const find_by_name := fn(
    accounts: *Accounts,
    name: String,
    memory: *mut arena.Arena,
) -> Result(?Account, error.Error) {
    let folded := switch name_fold(name, memory) {
        case .value(found): { found };
        case .error(.name_malformed): {
            return .value(.none);
        };
        case .error(.out_of_memory): {
            return .error(error.create(.out_of_memory, "no memory is left"));
        };
    };
    return accounts.store.accounts.first(memory, orm.where(Account, .name_folded, .equal, folded))!;
};

/// Up to `PAGE_COUNT_MAX` accounts by age. The next page starts after the last id of this one.
pub const list := fn(
    accounts: *Accounts,
    after: ?proof.AccountId,
    memory: *mut arena.Arena,
) -> Result(Slice(*Account), error.Error) {
    let start := if let .some(last) := after { base.key_of(last) } else { orm.Id(Account).(0) };
    let filter := orm.where(Account, .id, .greater, start).order_by(.id).take(PAGE_COUNT_MAX);
    return accounts.store.accounts.select(memory, filter)!;
};

pub const count := fn(accounts: *Accounts) -> Result(u64, error.Error) {
    return accounts.store.accounts.count(orm.every(Account))!;
};

/// How many ways into the account there are: its password, its passkeys and its identities. Whoever takes one away asks
/// inside the transaction that does, and leaves the last.
pub const ways_in_count := fn(accounts: *Accounts, id: orm.Id(Account)) -> Result(u64, error.Error) {
    let passkeys := accounts.store.account_passkeys.count(orm.where(model.Passkey, .account, .equal, id))!;
    let identities := accounts.store.account_identities.count(orm.where(model.Identity, .account, .equal, id))!;
    let with_password := orm.where(Account, .id, .equal, id).where_none(.password, false);
    return passkeys + identities + accounts.store.accounts.count(with_password)!;
};

pub const PasswordSet := union {
    done;
    refused: Refusal;
    /// No such account, or `kept` ended meanwhile.
    missing;
};

/// Sets the password and ends every session but `kept`. Whether whoever asks may is the caller's to have checked: by
/// the old password, a fresh proof, or a link.
pub const password_set := fn(
    accounts: *Accounts,
    actor: base.Actor,
    id: proof.AccountId,
    typed: password.Typed,
    kept: ?proof.SessionId,
    memory: *mut arena.Arena,
) -> Result(PasswordSet, error.Error) {
    let stored := switch password_prepare(accounts, typed, .known(convert.exact(u64, s64.(id))), memory)! {
        case .stored(made): { made };
        case .refused(why): {
            return .value(.refused(why));
        };
    };
    let is_done := password_put(accounts, actor, id, stored, kept)!;
    return .value(if is_done { .done } else { .missing });
};

/// The row's part of `password_set`. False where there is no such account, and where `kept`, the session that asks, has
/// ended by now: another password may have been set while this one was hashed.
pub const password_put := fn(
    accounts: *Accounts,
    actor: base.Actor,
    id: proof.AccountId,
    stored: String,
    kept: ?proof.SessionId,
) -> Result(b8, error.Error) {
    let key := base.key_of(id);
    return accounts.connection.transaction(
        fn[accounts, actor, id, key, stored, kept]() -> Result(b8, error.Error) {
            if let .some(session) := kept and not sessions.is_live(accounts, id, session)! {
                return false;
            }
            let changed := accounts.store.execute(
                sql"update accounts set password = {queries.hidden(stored)} where id = {key}",
            )!;
            if changed == 0 {
                return false;
            }
            _ = sessions.end_all(accounts, id, kept)!;
            base.record(accounts, actor, key, .password_changed)!;
            return true;
        },
    )!;
};

/// Keeps everyone out of the account and ends its sessions. `reason` is for the record and for whoever asks later.
/// False where there is no such account.
pub const disable := fn(
    accounts: *Accounts,
    actor: base.Actor,
    id: proof.AccountId,
    reason: String,
) -> Result(b8, error.Error)
requires reason.count > 0
{
    let key := base.key_of(id);
    let why := text.truncate(reason, REASON_BYTES_MAX);
    return accounts.connection.transaction(
        fn[accounts, actor, id, key, why]() -> Result(b8, error.Error) {
            if accounts.store.execute(sql"update accounts set disabled = {why} where id = {key}")! == 0 {
                return false;
            }
            _ = sessions.end_all(accounts, id)!;
            invites_close(accounts, key)!;
            base.record(accounts, actor, key, .disabled, why)!;
            return true;
        },
    )!;
};

pub const enable := fn(accounts: *Accounts, actor: base.Actor, id: proof.AccountId) -> Result(b8, error.Error) {
    let key := base.key_of(id);
    return accounts.connection.transaction(
        fn[accounts, actor, key]() -> Result(b8, error.Error) {
            if accounts.store.execute(sql"update accounts set disabled = null where id = {key}")! == 0 {
                return false;
            }
            base.record(accounts, actor, key, .enabled)!;
            return true;
        },
    )!;
};

/// Deletes the account and, by the tables' own rule, everything of `std/accounts` that refers to it, its passkeys and
/// codes included. The records of what was done to it stay. A program's rows that refer to it follow their own rule.
pub const delete := fn(accounts: *Accounts, actor: base.Actor, id: proof.AccountId) -> Result(b8, error.Error) {
    let key := base.key_of(id);
    return accounts.connection.transaction(
        fn[accounts, actor, id, key]() -> Result(b8, error.Error) {
            invites_close(accounts, key)!;
            // Before their rows go, so that a websocket one of them is opening hears of it.
            _ = sessions.end_all(accounts, id)!;
            if let .some(is_deleting) := accounts.shared.options.is_deleting {
                is_deleting(id)!;
            }
            if accounts.store.accounts.delete_where(orm.where(Account, .id, .equal, key))! == 0 {
                return false;
            }
            base.record(accounts, actor, key, .deleted)!;
            return true;
        },
    )!;
};

/// Whoever may not come in any more brings nobody else in either.
const invites_close := fn(accounts: *Accounts, maker: orm.Id(Account)) -> Result(void, error.Error) {
    let open := orm.where(Invite, .maker, .equal, maker).where_none(.used);
    _ = accounts.store.account_invites.delete_where(open)!;
};

/// What was done to an account, the latest first.
pub const records := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    count_max: u64,
    memory: *mut arena.Arena,
) -> Result(Slice(*model.Record), error.Error) {
    let filter := orm.where(model.Record, .account, .equal, s64.(id)).order_by(.id, .descending).take(count_max);
    return accounts.store.account_records.select(memory, filter)!;
};

/// A record as the account's owner sees it.
pub const RecordExport := struct {
    at: time.Instant;
    action: model.Action;
    /// They did it themselves. Who else it was, and what an administrator wrote down, is for administrators.
    is_own: b8;
    reason: String;
};

pub const records_own := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    count_max: u64,
    memory: *mut arena.Arena,
) -> Result(Slice(*RecordExport), error.Error) {
    let rows := records(accounts, id, count_max, memory)!;
    let shown := memory.push_uninitialized(RecordExport, rows.count)!;
    for index in 0 .. rows.count {
        let row := &rows[index];
        let is_own := row.actor == .some(s64.(id));
        let is_open := is_own or (row.actor is .none and row.action != .disabled);
        shown[index] = .{ at = row.at, action = row.action, is_own, reason = if is_open { row.reason } else { "" } };
    }
    return shown;
};

/// Everything stored about a person, for them to take along. Nothing in it opens the account.
pub const Export := struct {
    id: s64;
    name: String;
    email: ?String;
    created: time.Instant;
    has_password: b8;
    has_authenticator: b8;
    recovery_codes_left: u64;
    sessions: Slice(*SessionExport);
    passkeys: Slice(*PasskeyExport);
    identities: Slice(*model.Identity);
    records: Slice(*RecordExport);
};

pub const SessionExport := struct {
    created: time.Instant;
    used: time.Instant;
    address: String;
    agent: String;
};

pub const PasskeyExport := struct {
    id: s64;
    name: String;
    created: time.Instant;
    used: time.Instant;
};

pub const export := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    memory: *mut arena.Arena,
) -> Result(?Export, error.Error) {
    let key := base.key_of(id);
    let store := &accounts.store;
    let .some(row) := store.accounts.find(memory, key)! else {
        return .value(.none);
    };
    let live := sessions.list(accounts, id, memory)!;
    let seen := memory.push_uninitialized(SessionExport, live.count)!;
    for index in 0 .. live.count {
        let session := &live[index];
        seen[index] = .{
            created = session.created,
            used = session.used,
            address = session.address,
            agent = session.agent,
        };
    }
    let keys := store.account_passkeys.select(memory, orm.where(model.Passkey, .account, .equal, key))!;
    let passkeys := memory.push_uninitialized(PasskeyExport, keys.count)!;
    for index in 0 .. keys.count {
        let held := &keys[index];
        passkeys[index] = .{ id = s64.(held.id), name = held.name, created = held.created, used = held.used };
    }
    let authenticator := store.account_authenticators.find(memory, key)!;
    return .value(
        .some(
            .{
                id = s64.(row.id),
                name = row.name,
                email = row.email,
                created = row.created,
                has_password = row.password is .some(_),
                has_authenticator = if let .some(held) := authenticator { held.sealed is .some(_) } else { false },
                recovery_codes_left = store.account_recovery_codes.count(
                    orm.where(model.RecoveryCode, .account, .equal, key),
                )!,
                sessions = seen,
                passkeys,
                identities = store.account_identities.select(memory, orm.where(model.Identity, .account, .equal, key))!,
                records = records_own(accounts, id, PAGE_COUNT_MAX, memory)!,
            },
        ),
    );
};

const invite_is_open := fn(accounts: *Accounts, hash: ?one_time.Hash) -> Result(b8, error.Error) {
    let .some(looked_for) := hash else {
        return false;
    };
    let same := orm.where(Invite, .hash, .equal, looked_for.bytes[..]).where_none(.used);
    return accounts.store.account_invites.count(same.where(.expires, .greater, context.clock.now()))! > 0;
};

pub const InviteOptions := struct {
    life: time.Duration = INVITE_LIFE;
    note: String = "";
};

/// A code good for one new account, shown once. `.none` where `maker` has `INVITES_OPEN_MAX` open already.
pub const invite_create := fn(
    accounts: *Accounts,
    maker: base.Actor,
    options: InviteOptions,
    memory: *mut arena.Arena,
) -> Result(?one_time.Code, error.Error)
requires options.life > time.seconds(0)
{
    let code := one_time.Code.create(memory)!;
    let .some(hash) := one_time.hash_of(code.reveal()) else {
        unreachable("a code this program made has the form of one");
    };
    let now := context.clock.now();
    let by: ?orm.Id(Account) = if let .some(person) := maker { .some(base.key_of(person)) } else { .none };
    let mut row := Invite.{
        id = .{},
        hash = hash.bytes[..],
        maker = by,
        note = text.truncate(options.note, REASON_BYTES_MAX),
        expires = now + options.life,
    };
    let is_made := accounts.connection.transaction(
        fn[accounts, by, now, mut row]() -> Result(b8, error.Error) {
            if let .some(person) := by {
                let open := orm.where(Invite, .maker, .equal, person).where_none(.used).where(.expires, .greater, now);
                if accounts.store.account_invites.count(open)! >= INVITES_OPEN_MAX {
                    return false;
                }
            }
            accounts.store.account_invites.insert(&mut row)!;
            return true;
        },
    )!;
    return .value(if is_made { .some(code) } else { .none });
};

pub const invites := fn(
    accounts: *Accounts,
    maker: proof.AccountId,
    memory: *mut arena.Arena,
) -> Result(Slice(*Invite), error.Error) {
    let filter := orm.where(Invite, .maker, .equal, base.key_of(maker)).order_by(.id, .descending).take(PAGE_COUNT_MAX);
    return accounts.store.account_invites.select(memory, filter)!;
};

/// False where `maker` has no such invite that is still open.
pub const invite_withdraw := fn(
    accounts: *Accounts,
    maker: proof.AccountId,
    invite: orm.Id(Invite),
) -> Result(b8, error.Error) {
    return accounts.store.execute(
        sql"delete from account_invites where id = {invite} and maker = {base.key_of(maker)} and used is null",
    )! > 0;
};
