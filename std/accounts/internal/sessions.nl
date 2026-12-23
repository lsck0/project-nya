//! `std/accounts/session` with the two functions that ask for no proof, which only modules below `std/accounts` can
//! reach, R-228. Sessions: what a browser or a player's client shows after signing in, and the only way from there to a
//! `Caller`.
//!
//! A token has two halves. The first stays the same for the session's life and finds its row; the second changes each
//! time the token is replaced. A right first half with a wrong second one is a token that was replaced already, so
//! someone kept a copy, and the session ends for whoever holds either.
scope sessions;

const arena := scope "std/arena";
const base := scope "std/accounts/base";
const credential := scope "std/accounts/credential";
const encoding := scope "std/crypto/encoding";
const error := scope "std/error";
const hash := scope "std/crypto/hash";
const log := scope "std/log";
const math := scope "std/math";
const model := scope "std/accounts/model";
const moment := scope "std/accounts/internal/moment";
const orm := scope "std/orm";
const proof := scope "std/accounts/internal/proof";
const seal := scope "std/crypto/seal";
const secrets := scope "std/crypto/secret";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const time := scope "std/time";

const sql := base.sql;
const Accounts := base.Accounts;
const Account := model.Account;
const Session := model.Session;

const FAMILY_BYTES: u64 = 12;
const FAMILY_CHARACTERS: u64 = 16;
const OWN_BYTES: u64 = 33;
const OWN_CHARACTERS: u64 = 44;
const TOKEN_CHARACTERS: u64 = FAMILY_CHARACTERS + OWN_CHARACTERS;

/// Wrong proofs in a row that end a session.
const PROOFS_FAILED_MAX: u32 = 10;
/// A session used again within this long is not written again.
const TOUCH_AFTER: time.Duration = time.minutes(1);

const ACCESS_LABEL := "accounts-access";
/// A token for a program's calls, so the session's own is sent only to renew it.
pub const ACCESS_LIFE: time.Duration = time.minutes(5);

const ADDRESS_BYTES_MAX: u64 = 63;
const AGENT_BYTES_MAX: u64 = 127;

#secret
@not(Formattable)
pub const Token := struct {
    text: String;
};

/// The text itself, to send it to whom it belongs.
pub const Token.reveal := fn(token: Token) -> String {
    return token.text;
};

/// Where a session is used from, for its owner to recognise it by.
pub const Place := struct {
    address: String = "";
    agent: String = "";
};

pub const How := struct {
    proof: proof.Proof;
    has_second_factor: b8 = false;
};

pub const Opened := struct {
    caller: proof.Caller;
    token: Token;
};

/// Why a token opens nothing. The log hears it and the client does not.
pub const Reason := enum u8 {
    malformed;
    unknown;
    ended;
    expired;
    reused;
    account_disabled;
};

pub const Verdict := union {
    caller: proof.Caller;
    refused: Reason;
};

const Drawn := struct {
    text: String;
    family: hash.Digest(hash.SHA256_BYTES);
    own: hash.Digest(hash.SHA256_BYTES);
};

/// `family` is the first half to keep, or `.none` for a new session.
const draw := fn(
    family: ?String,
    memory: *mut arena.Arena,
) -> Result(Drawn, union { entropy_unavailable; out_of_memory; }) {
    let mut own_bytes: secrets.Scratch(OWN_BYTES) = .{};
    defer secrets.wipe(own_bytes.bytes[..]);
    secrets.entropy_fill(own_bytes.bytes[..])!;
    let own := encoding.base64url_encode(own_bytes.bytes[..], memory)!;
    let mut first := family.or("");
    if family is .none {
        let mut family_bytes: secrets.Scratch(FAMILY_BYTES) = .{};
        defer secrets.wipe(family_bytes.bytes[..]);
        secrets.entropy_fill(family_bytes.bytes[..])!;
        first = encoding.base64url_encode(family_bytes.bytes[..], memory)!;
    }
    return Drawn.{
        text = text.join_array(memory, .{ first, own })!,
        family = hash.sha256(first.bytes()),
        own = hash.sha256(own.bytes()),
    };
};

/// The hashes of a token's two halves, `.none` for what is no token.
const hashes_of := fn(received: String) -> ?(hash.Digest(hash.SHA256_BYTES), hash.Digest(hash.SHA256_BYTES)) {
    let parts := credential.halves(received, FAMILY_CHARACTERS, TOKEN_CHARACTERS)?;
    return .some((hash.sha256(parts.first.bytes()), hash.sha256(parts.second.bytes())));
};

/// Opens a session for an account something has just proven. It asks for no proof itself, and the caller read `account`
/// in the transaction this is called in, `current`.
pub const open_unchecked := fn(
    accounts: *Accounts,
    account: *Account,
    how: How,
    place: Place,
    memory: *mut arena.Arena,
) -> Result(Opened, error.Error) {
    let now := context.clock.now();
    let limits := &accounts.shared.options.session;
    let drawn := draw(.none, memory)!;
    let mut row := Session.{
        id = .{},
        account = account.id,
        family = drawn.family.bytes[..],
        token = drawn.own.bytes[..],
        proof = how.proof,
        factor_proven = if how.has_second_factor { .some(now) } else { .none },
        proven = now,
        used = now,
        expires = now + limits.idle,
        ends = now + limits.longest,
        address = text.truncate(place.address, ADDRESS_BYTES_MAX),
        agent = text.truncate(place.agent, AGENT_BYTES_MAX),
    };
    accounts.connection.transaction(
        fn[accounts, account, now, limits, mut row]() -> Result(void, error.Error) {
            let kept := limits.count_max - 1;
            let ended := accounts.store.execute(
                sql"update account_sessions set revoked = {now} where account = {account.id} and revoked is null
                and id not in (select id from account_sessions where account = {account.id} and revoked is null
                    and expires > {now} order by used desc limit {kept})",
            )!;
            if ended > 0 {
                log.info("old sessions made room", .{ account = s64.(account.id), ended });
            }
            accounts.store.account_sessions.insert(&mut row)!;
        },
    )!;
    log.count("accounts.session.open", 1);
    log.info("a session opened", .{ account = s64.(account.id), session = s64.(row.id), proof = how.proof });
    return Opened.{ caller = caller_of(accounts, &row, .none, memory)!, token = .{ text = drawn.text } };
};

/// The account as it is now, for the transaction that opens a session on what was checked against `read`. `.none` where
/// it was deleted or disabled since, or all its sessions ended, as a new password does.
pub const current := fn(
    accounts: *Accounts,
    read: *Account,
    memory: *mut arena.Arena,
) -> Result(?Account, error.Error) {
    let found := accounts.store.accounts.find(memory, read.id)!;
    if let .some(row) := &found and row.disabled is .none and row.epoch == read.epoch {
        return found;
    }
    log.count("accounts.login.overtaken", 1);
    log.info("an account changed while someone signed in", .{ account = s64.(read.id) });
    return .value(.none);
};

/// When a token that stands for a session was made, what had been proven by then. The session may prove more later, and
/// the token does not rise with it.
const Sealed := struct {
    proven: time.Instant;
    factor_proven: ?time.Instant;
};

/// `sealed` is `.none` for the session's own token.
const caller_of := fn(
    accounts: *Accounts,
    row: *Session,
    sealed: ?Sealed,
    memory: *mut arena.Arena,
) -> Result(proof.Caller, error.Error) {
    return proof.caller_of(
        .{
            subject = arena.print(memory, f"{s64.(row.account)}")!,
            account = .some(base.id_of(row.account)),
            session = .some(proof.SessionId.(s64.(row.id))),
            proof = row.proof,
            factor_proven = if let .some(then) := &sealed { then.factor_proven } else { row.factor_proven },
            is_factor_on = base.has_authenticator(accounts, row.account)!,
            is_access = sealed is .some(_),
            proven = if let .some(then) := &sealed { math.min(then.proven, row.proven) } else { row.proven },
            expires = row.expires,
        },
    );
};

/// Whose session `received` is. Row and account are read anew each time, so an ended session or a disabled account
/// counts from the next request.
pub const check := fn(accounts: *Accounts, received: String, memory: *mut arena.Arena) -> Result(Verdict, error.Error) {
    // The hash is what is looked up, so the time the table takes says nothing about how much of a guess was right.
    let .some((family, own)) := hashes_of(received) else {
        return refused(.malformed, .none);
    };
    let found := accounts.store.account_sessions.first(memory, orm.where(Session, .family, .equal, family.bytes[..]))!;
    let .some(row) := found else {
        return refused(.unknown, .none);
    };
    if row.revoked is .some(_) {
        return refused(.ended, .some(row.id));
    }
    if not secrets.equal(own.bytes[..], row.token) {
        return reused(accounts, &row);
    }
    return row_check(accounts, row, .none, memory)!;
};

const row_check := fn(
    accounts: *Accounts,
    found: Session,
    sealed: ?Sealed,
    memory: *mut arena.Arena,
) -> Result(Verdict, error.Error) {
    let mut row := found;
    let now := context.clock.now();
    if now >= row.expires or now >= row.ends {
        return refused(.expired, .some(row.id));
    }
    let account := accounts.store.accounts.find(memory, row.account)!;
    let is_open := if let .some(owner) := account { owner.disabled is .none } else { false };
    if not is_open {
        return refused(.account_disabled, .some(row.id));
    }
    if now - row.used >= TOUCH_AFTER {
        row.used = now;
        row.expires = math.min(now + accounts.shared.options.session.idle, row.ends);
        // Only its times, and only while it is live, so a session ended meanwhile stays ended.
        _ = accounts.store.execute(
            sql"update account_sessions set used = {now}, expires = {row.expires} where id = {row.id}
                and revoked is null",
        )!;
    }
    return .value(.caller(caller_of(accounts, &row, sealed, memory)!));
};

const refused := fn(reason: Reason, session: ?orm.Id(Session)) -> Result(Verdict, error.Error) {
    log.count("accounts.session.refused", 1);
    log.info("a session was refused", .{ reason, session = if let .some(id) := session { s64.(id) } else { 0 } });
    return .value(.refused(reason));
};

const reused := fn(accounts: *Accounts, row: *Session) -> Result(Verdict, error.Error) {
    log.warn("a replaced token came back: the session ends", .{ account = s64.(row.account), session = s64.(row.id) });
    let now := context.clock.now();
    accounts.connection.transaction(
        fn[accounts, row, now]() -> Result(void, error.Error) {
            _ = accounts.store.execute(sql"update account_sessions set revoked = {now} where id = {row.id}")!;
            base.record(accounts, .none, row.account, .token_reused, "a replaced token came back")!;
        },
    )!;
    return refused(.reused, .some(row.id));
};

/// Gives a session another token and forgets the one before it. After anything that raised what the session may do, so
/// that a token taken earlier did not rise with it. `.none` where the session has ended.
pub const rotate := fn(
    accounts: *Accounts,
    received: String,
    memory: *mut arena.Arena,
) -> Result(?Opened, error.Error) {
    return replace(accounts, received, .none, memory)!;
};

/// What the holder of a session showed again.
pub const Shown := struct {
    /// `.none` for what renews the second factor alone.
    proof: ?proof.Proof = .none;
    has_second_factor: b8 = false;
    /// The account's when it was read to check this. Another one by now refuses.
    epoch: u64;
};

/// `rotate`, and what was just proven counts from now on.
pub const replace := fn(
    accounts: *Accounts,
    received: String,
    shown: ?Shown,
    memory: *mut arena.Arena,
) -> Result(?Opened, error.Error) {
    if check(accounts, received, memory)! is .refused(_) {
        return .value(.none);
    }
    let .some(parts) := credential.halves(received, FAMILY_CHARACTERS, TOKEN_CHARACTERS) else {
        return .value(.none);
    };
    let family := hash.sha256(parts.first.bytes());
    let before := hash.sha256(parts.second.bytes());
    let drawn := draw(.some(parts.first), memory)!;
    let now := context.clock.now();
    let mut how: ?proof.Proof = .none;
    let mut factor_at: ?time.Instant = .none;
    let mut epoch: ?u64 = .none;
    let proofs_failed: ?u32 = if shown is .some(_) { .some(0) } else { .none };
    if let .some(proven) := shown {
        how = proven.proof;
        factor_at = if proven.has_second_factor { .some(now) } else { .none };
        epoch = .some(proven.epoch);
    }
    let proven_at: ?time.Instant = if how is .some(_) { .some(now) } else { .none };
    // One statement, so of two that hold the same token one replaces it and the other then holds an old one, and a
    // session or an account that ends at this moment stays ended.
    let changed := accounts.store.execute(
        sql"update account_sessions set token = {drawn.own.bytes[..]}, proof = coalesce({how}, proof),
            proven = coalesce({proven_at}, proven), factor_proven = coalesce({factor_at}, factor_proven),
            proofs_failed = coalesce({proofs_failed}, proofs_failed)
            where family = {family.bytes[..]} and token = {before.bytes[..]} and revoked is null
            and exists (select 1 from accounts where accounts.id = account_sessions.account
                and accounts.disabled is null and accounts.epoch = coalesce({epoch}, accounts.epoch))",
    )!;
    if changed == 0 {
        return .value(.none);
    }
    let live := orm.where(Session, .family, .equal, family.bytes[..]).where_none(.revoked);
    let .some(row) := accounts.store.account_sessions.first(memory, live)! else {
        return .value(.none);
    };
    log.count("accounts.session.rotate", 1);
    return .value(.some(.{ caller = caller_of(accounts, &row, .none, memory)!, token = .{ text = drawn.text } }));
};

/// Counts a wrong proof against the session, and ends it at `PROOFS_FAILED_MAX` in a row. Whoever holds an old session
/// of someone else has these few guesses, and cannot use up the owner's codes of a day or keep them waiting with it.
pub const proof_failed := fn(accounts: *Accounts, session: proof.SessionId) -> Result(void, error.Error) {
    let now := context.clock.now();
    _ = accounts.store.execute(
        sql"update account_sessions set proofs_failed = cast(proofs_failed + 1 as integer),
            revoked = case when proofs_failed + 1 >= {PROOFS_FAILED_MAX} then {now} else revoked end
            where id = {base.key_of(session)} and revoked is null",
    )!;
    log.info("a proof for a session was wrong", .{ session = s64.(session) });
};

/// Ends the session a token belongs to, if it is one, for signing out. It says nothing about whether it was.
pub const end_by_token := fn(accounts: *Accounts, received: String) -> Result(void, error.Error) {
    let .some((family, own)) := hashes_of(received) else {
        return;
    };
    let now := context.clock.now();
    _ = accounts.store.execute(
        sql"update account_sessions set revoked = {now} where family = {family.bytes[..]} and token = {own.bytes[..]}
            and revoked is null",
    )!;
};

/// Which live session a received token is, for whoever must remember it without holding the token.
pub const id_by_token := fn(
    accounts: *Accounts,
    received: String,
    memory: *mut arena.Arena,
) -> Result(?(proof.AccountId, proof.SessionId), error.Error) {
    let .some((family, own)) := hashes_of(received) else {
        return .value(.none);
    };
    let same := orm.where(Session, .family, .equal, family.bytes[..]).where(.token, .equal, own.bytes[..]);
    let .some(row) := accounts.store.account_sessions.first(memory, same.where_none(.revoked))! else {
        return .value(.none);
    };
    return .value(.some((base.id_of(row.account), proof.SessionId.(s64.(row.id)))));
};

/// False where `account` has no such live session, another account's included.
pub const end := fn(
    accounts: *Accounts,
    actor: base.Actor,
    account: proof.AccountId,
    session: proof.SessionId,
) -> Result(b8, error.Error) {
    let now := context.clock.now();
    let owner := base.key_of(account);
    let id := base.key_of(session);
    return accounts.connection.transaction(
        fn[accounts, actor, owner, id, now]() -> Result(b8, error.Error) {
            let ended := accounts.store.execute(
                sql"update account_sessions set revoked = {now} where id = {id} and account = {owner}
                    and revoked is null",
            )!;
            if ended == 0 {
                return false;
            }
            base.record(accounts, actor, owner, .session_ended)!;
            return true;
        },
    )!;
};

/// Ends every session of an account but `kept`, says how many, and stops what is halfway into the account: a login that
/// waits for its code, a proof being checked, a mailed link. Whoever changes how an account is opened calls it in the
/// same transaction.
pub const end_all := fn(
    accounts: *Accounts,
    account: proof.AccountId,
    kept: ?proof.SessionId = .none,
) -> Result(u64, error.Error) {
    let now := context.clock.now();
    let owner := base.key_of(account);
    let but := if let .some(session) := kept { s64.(session) } else { 0 };
    return accounts.connection.transaction(
        fn[accounts, owner, but, now]() -> Result(u64, error.Error) {
            _ = accounts.store.execute(sql"update accounts set epoch = cast(epoch + 1 as integer) where id = {owner}")!;
            // What stays known is the device of the one that stays.
            _ = accounts.store.execute(
                sql"update account_attempts set epoch = coalesce((select epoch from accounts where id = {owner}), epoch)
                    where account = {owner} and has_opened = true and session = {but}",
            )!;
            // One that would make a thief's address the account's outlives a new password otherwise.
            _ = accounts.store.account_links.delete_where(orm.where(model.Link, .account, .equal, owner))!;
            return accounts.store.execute(
                sql"update account_sessions set revoked = {now} where account = {owner}
                    and id <> {orm.Id(Session).(but)} and revoked is null",
            )!;
        },
    )!;
};

/// For the transaction that finishes what a session began.
pub const is_live := fn(
    accounts: *Accounts,
    account: proof.AccountId,
    session: proof.SessionId,
) -> Result(b8, error.Error) {
    let same := orm.where(Session, .id, .equal, orm.Id(Session).(s64.(session)));
    let own := same.where(.account, .equal, base.key_of(account)).where_none(.revoked);
    return accounts.store.account_sessions.count(own.where(.expires, .greater, context.clock.now()))! > 0;
};

/// Why a session holds no more, `.none` while it does. For whoever keeps something open that a session opened, and it
/// does not count as a use of the session.
pub const over := fn(
    accounts: *Accounts,
    session: proof.SessionId,
    memory: *mut arena.Arena,
) -> Result(?Reason, error.Error) {
    let .some(row) := accounts.store.account_sessions.find(memory, orm.Id(Session).(s64.(session)))! else {
        return .value(.some(.unknown));
    };
    if row.revoked is .some(_) {
        return .value(.some(.ended));
    }
    let now := context.clock.now();
    if now >= row.expires or now >= row.ends {
        return .value(.some(.expired));
    }
    let .some(owner) := accounts.store.accounts.find(memory, row.account)! else {
        return .value(.some(.unknown));
    };
    return .value(if owner.disabled is .some(_) { .some(.account_disabled) } else { .none });
};

/// Live ones, the one used last first. Their hashes are left out.
pub const list := fn(
    accounts: *Accounts,
    account: proof.AccountId,
    memory: *mut arena.Arena,
) -> Result(Slice(*Session), error.Error) {
    let live := orm.where(Session, .account, .equal, base.key_of(account)).where_none(.revoked);
    let unexpired := live.where(.expires, .greater, context.clock.now()).order_by(.used, .descending);
    return accounts.store.account_sessions.select(memory, unexpired)!;
};

/// What a program sends with each call in place of the session's own token.
pub const access_create := fn(
    accounts: *Accounts,
    caller: *proof.Caller,
    memory: *mut arena.Arena,
) -> Result(Token, error.Error) {
    let facts := caller.facts();
    let .some(session) := facts.session else {
        return .error(error.create(.session_missing, "a token without a session has no access token"));
    };
    let factor_seconds := if let .some(at) := facts.factor_proven { moment.seconds(at) } else { 0 };
    let sealed := seal.token_seal(
        &accounts.shared.options.secrets,
        ACCESS_LABEL,
        f"{s64.(session)} {moment.seconds(facts.proven)} {factor_seconds}",
        ACCESS_LIFE,
        context.clock.now(),
        memory,
    )!;
    return Token.{ text = sealed };
};

/// It stands for its session and falls with it. What the session proved after it was made does not count for it.
pub const access_check := fn(
    accounts: *Accounts,
    received: String,
    memory: *mut arena.Arena,
) -> Result(Verdict, error.Error) {
    let seal_secrets := &accounts.shared.options.secrets;
    let content := switch seal.token_open(seal_secrets, ACCESS_LABEL, received, context.clock.now(), memory) {
        case .value(opened) { opened }
        case .error(.refused) {
            return refused(.malformed, .none);
        }
        case .error(.expired) {
            return refused(.expired, .none);
        }
        case .error(.out_of_memory) {
            return .error(error.create(.out_of_memory, "no memory is left"));
        }
    };
    defer content.wipe();
    let (id_text, times) := text.cut(text.from_utf8(content.reveal())!, ' ').or(("", ""));
    let (proven_text, factor_text) := text.cut(times, ' ').or(("", ""));
    let id := s64.parse(id_text)!;
    let factor_seconds := u64.parse(factor_text)!;
    let sealed := Sealed.{
        proven = moment.instant(u64.parse(proven_text)!).or(time.EPOCH),
        factor_proven = if factor_seconds == 0 { .none } else { moment.instant(factor_seconds) },
    };
    let .some(row) := accounts.store.account_sessions.find(memory, orm.Id(Session).(id))! else {
        return refused(.unknown, .none);
    };
    if row.revoked is .some(_) {
        return refused(.ended, .some(row.id));
    }
    return row_check(accounts, row, .some(sealed), memory)!;
};
