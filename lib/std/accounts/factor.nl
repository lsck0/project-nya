//! An account's second factor, an authenticator application, and the codes that stand in for a lost one.
//!
//! ```nya
//! let begun := factor.begin(&accounts, id, name, memory)!;         // show `begun.link` as a QR code
//! if factor.confirm(&accounts, id, session, typed, memory)! == .accepted {  // only now is it asked for
//!     let codes := factor.recovery_create(&accounts, .some(id), id, .factor, memory)!; // show them, once
//! }
//! ```
//!
//! Turning a factor on, changing it or taking it away is for a caller who proved who they are a moment ago, which a
//! route demands with `#auth.Confirmed.{}`: whoever only stole a session could otherwise lock its owner
//! out.
scope factor;

const arena := scope "std/arena";
const base := scope "std/accounts/base";
const error := scope "std/error";
const log := scope "std/log";
const meta := scope "std/meta";
const model := scope "std/accounts/model";
const one_time := scope "std/accounts/one_time";
const orm := scope "std/orm";
const proof := scope "std/accounts/internal/proof";
const queries := scope "std/sql";
const second_factor := scope "std/accounts/second_factor";
const secrets := scope "std/crypto/secret";
const sessions := scope "std/accounts/internal/sessions";
const text := scope "std/text";
const totp := scope "std/crypto/totp";

const sql := base.sql;
const Accounts := base.Accounts;
const Authenticator := model.Authenticator;
const RecoveryCode := model.RecoveryCode;

const PURPOSE := "accounts-totp";
pub const RECOVERY_CODES: u64 = 10;
/// The owner hears of this many wrong codes in a day, once.
const FAILURES_TOLD: u32 = 5;

pub const Verdict := second_factor.Verdict;
pub const Typed := second_factor.Typed;

pub const Checked := enum u8 {
    accepted;
    /// By a recovery code. It passes the factor and says nothing of the password.
    accepted_recovery;
    refused;
    limited;
};

pub const Begun := struct {
    link: second_factor.Link;
    /// The same secret for whoever types it.
    key: secrets.Text;
};

/// Once both were sent.
pub const Begun.wipe := fn(begun: Begun) {
    second_factor.text_wipe(begun.link.reveal());
    second_factor.text_wipe(begun.key.reveal());
};

/// Draws a new secret and keeps it beside the one in use, which stays good until `confirm`. `.none` where the issuer or
/// the name cannot stand in the link.
pub const begin := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    name: String,
    memory: *mut arena.Arena,
) -> Result(?Begun, error.Error) {
    let mut shared: totp.Shared = .{};
    shared.draw()!;
    defer shared.destroy();
    let link := switch second_factor.link(&shared, accounts.shared.options.issuer, name, memory) {
        case .value(made): { made };
        case .error(.label_malformed): {
            return .value(.none);
        };
        case .error(.out_of_memory): {
            return .error(error.create(.out_of_memory, "no memory is left"));
        };
    };
    let account := base.key_of(id);
    let sealed := base.row_seal(accounts, PURPOSE, account, shared.view(), memory)!;
    _ = accounts.store.execute(
        sql"insert into account_authenticators (account, sealed_next, last_step, attempts, window_started, failures,
            day_started) values ({account}, {queries.hidden(sealed)}, 0, 0, 0, 0, 0)
            on conflict (account) do update set sealed_next = excluded.sealed_next",
    )!;
    return .value(.some(.{ link, key = shared.base32(memory)! }));
};

/// Takes the new secret into use once its first code came back, so nobody is locked out by a link that was never
/// scanned. Every session but `kept` ends, since none of them has shown it, and `kept` just did.
pub const confirm := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    kept: ?proof.SessionId,
    typed: Typed,
    memory: *mut arena.Arena,
) -> Result(Verdict, error.Error) {
    let account := base.key_of(id);
    return accounts.connection.transaction(
        fn[accounts, id, account, kept, typed, memory]() -> Result(Verdict, error.Error) {
            let .some(found) := accounts.store.account_authenticators.find(memory, account)! else {
                return .value(.refused);
            };
            let .some(next) := found.sealed_next else {
                return .value(.refused);
            };
            let mut row := found;
            // The new secret has no last code of its own.
            row.last_step = 0;
            let verdict := code_check(accounts, &mut row, next, typed, second_factor.FAILURES_KNOWN_MAX, memory)!;
            if verdict != .accepted {
                row.last_step = found.last_step;
                accounts.store.account_authenticators.update(&mut row, GUARD_FIELDS)!;
                return .value(verdict);
            }
            let action: model.Action = if found.sealed is .some(
                _,
            ) { .second_factor_changed } else { .second_factor_on };
            row.sealed = .some(next);
            row.sealed_next = .none;
            accounts.store.account_authenticators.update(
                &mut row,
                .{ .sealed, .sealed_next, .last_step, .attempts, .window_started, .failures, .day_started },
            )!;
            _ = sessions.end_all(accounts, id, kept)!;
            if let .some(session) := kept {
                _ = accounts.store.execute(
                    sql"update account_sessions set factor_proven = {context.clock.now()}
                        where id = {base.key_of(session)} and account = {account} and revoked is null",
                )!;
            }
            base.record(accounts, .some(id), account, action)!;
            return .value(.accepted);
        },
    )!;
};

pub const is_on := fn(accounts: *Accounts, id: proof.AccountId) -> Result(b8, error.Error) {
    return base.has_authenticator(accounts, base.key_of(id))!;
};

/// Reads a code from the application or, where it has another form, a recovery code, and spends it. The attempt is
/// counted in the same transaction, so of a hundred guesses sent at once five are looked at. `is_known` says that it
/// comes from a device the account knows, or from a session of it.
pub const check := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    typed: Typed,
    is_known: b8,
    memory: *mut arena.Arena,
) -> Result(Checked, error.Error) {
    // What has neither form is no guess, and counts as none: whoever sends it takes nothing from the owner.
    if not is_code(String.(typed)) and one_time.hash_of(String.(typed)) is .none {
        return .value(.refused);
    }
    let account := base.key_of(id);
    let (checked, is_told) := accounts.connection.transaction(
        fn[accounts, id, account, typed, is_known, memory]() -> Result((Checked, b8), error.Error) {
            let .some(found) := accounts.store.account_authenticators.find(memory, account)! else {
                return .value((.refused, false));
            };
            let .some(sealed) := found.sealed else {
                return .value((.refused, false));
            };
            let mut row := found;
            let mut checked: Checked = .refused;
            if is_code(String.(typed)) {
                let failures_max := if is_known {
                    second_factor.FAILURES_KNOWN_MAX
                } else {
                    second_factor.FAILURES_MAX
                };
                checked = switch code_check(accounts, &mut row, sealed, typed, failures_max, memory)! {
                    case .accepted: { .accepted };
                    case .refused: { .refused };
                    case .limited: { .limited };
                };
            } else {
                // Its 80 bits need no limit on guesses, so it stays out of the count of the six digits.
                let is_spent := recovery_spend(accounts, id, .factor, String.(typed))!;
                return .value((if is_spent { .accepted_recovery } else { .refused }, false));
            }
            accounts.store.account_authenticators.update(&mut row, GUARD_FIELDS)!;
            let is_told := row.failures == FAILURES_TOLD and found.failures != row.failures;
            if is_told {
                base.record(accounts, .none, account, .second_factor_failed)!;
            }
            return .value((checked, is_told));
        },
    )!;
    if is_told and let .some(owner) := accounts.store.accounts.find(memory, account)! {
        _ = base.notify(accounts, &owner, .second_factor_failed);
    }
    return checked;
};

const is_code := fn(typed: String) -> b8 {
    if typed.count != totp.DIGITS {
        return false;
    }
    for byte in typed.bytes() {
        if not text.is_digit(*byte) {
            return false;
        }
    }
    return true;
};

const code_check := fn(
    accounts: *Accounts,
    row: *mut Authenticator,
    sealed: String,
    typed: Typed,
    failures_max: u32,
    memory: *mut arena.Arena,
) -> Result(Verdict, error.Error) {
    let opened := base.row_open(accounts, PURPOSE, row.account, sealed, memory)!;
    defer opened.wipe();
    let mut shared: totp.Shared = .{};
    shared.set(opened);
    defer shared.destroy();
    let mut guard := row_guard(row);
    let verdict := second_factor.check(&mut guard, &shared, typed, context.clock.now(), failures_max);
    row_guard_set(row, &guard);
    return .value(verdict);
};

/// What `row_guard_set` writes.
const GUARD_FIELDS: Slice(*meta.Field(Authenticator)) = .{
    .last_step,
    .attempts,
    .window_started,
    .failures,
    .day_started,
};

const row_guard := fn(row: *Authenticator) -> second_factor.Guard {
    return .{
        last_step = row.last_step,
        attempts = row.attempts,
        window_started = row.window_started,
        failures = row.failures,
        day_started = row.day_started,
    };
};

const row_guard_set := fn(row: *mut Authenticator, guard: *second_factor.Guard) {
    row.last_step = guard.last_step;
    row.attempts = guard.attempts;
    row.window_started = guard.window_started;
    row.failures = guard.failures;
    row.day_started = guard.day_started;
};

/// Takes the factor and the recovery codes that stand in for it away. False where there was none.
pub const remove := fn(accounts: *Accounts, actor: base.Actor, id: proof.AccountId) -> Result(b8, error.Error) {
    return taken_away(accounts, actor, id, .second_factor_off)!;
};

/// `remove` for someone who lost the factor with its codes, by an administrator who is sure who they are. It ends every
/// session and the owner hears of it. It opens nothing by itself: the password is still asked for.
pub const reset := fn(
    accounts: *Accounts,
    actor: base.Actor,
    id: proof.AccountId,
    memory: *mut arena.Arena,
) -> Result(b8, error.Error) {
    let is_done := accounts.connection.transaction(
        fn[accounts, actor, id]() -> Result(b8, error.Error) {
            if not taken_away(accounts, actor, id, .second_factor_reset)! {
                return false;
            }
            _ = sessions.end_all(accounts, id)!;
            return true;
        },
    )!;
    if is_done and let .some(owner) := accounts.store.accounts.find(memory, base.key_of(id))! {
        _ = base.notify(accounts, &owner, .second_factor_reset);
    }
    return is_done;
};

const taken_away := fn(
    accounts: *Accounts,
    actor: base.Actor,
    id: proof.AccountId,
    action: model.Action,
) -> Result(b8, error.Error) {
    let account := base.key_of(id);
    return accounts.connection.transaction(
        fn[accounts, actor, account, action]() -> Result(b8, error.Error) {
            let store := &accounts.store;
            let own := orm.where(Authenticator, .account, .equal, account);
            if store.account_authenticators.delete_where(own)! == 0 {
                return false;
            }
            let codes := orm.where(RecoveryCode, .account, .equal, account).where(.kind, .equal, .factor);
            _ = store.account_recovery_codes.delete_where(codes)!;
            base.record(accounts, actor, account, action)!;
            return true;
        },
    )!;
};

/// Draws a new set of `RECOVERY_CODES`, shown once. The old ones of the kind stop working in the same step. Codes of
/// kind `.factor` are for an account that has one, `.none` where it has not. An owner hears of codes another drew.
pub const recovery_create := fn(
    accounts: *Accounts,
    actor: base.Actor,
    id: proof.AccountId,
    kind: model.RecoveryKind,
    memory: *mut arena.Arena,
) -> Result(?Slice(*one_time.Code), error.Error) {
    let account := base.key_of(id);
    let codes := memory.push_uninitialized(one_time.Code, RECOVERY_CODES)!;
    for index in 0 .. codes.count {
        codes[index] = one_time.Code.create(memory)!;
    }
    let is_made := accounts.connection.transaction(
        fn[accounts, actor, account, kind, codes]() -> Result(b8, error.Error) {
            if kind == .factor and not base.has_authenticator(accounts, account)! {
                return false;
            }
            let store := &accounts.store;
            let older := orm.where(RecoveryCode, .account, .equal, account).where(.kind, .equal, kind);
            _ = store.account_recovery_codes.delete_where(older)!;
            for code in codes {
                let .some(hash) := one_time.hash_of(code.reveal()) else {
                    unreachable("a code this program made has the form of one");
                };
                let mut row := RecoveryCode.{ id = .{}, account, kind, hash = hash.bytes[..] };
                store.account_recovery_codes.insert(&mut row)!;
            }
            base.record(accounts, actor, account, .recovery_made, f"{kind}")!;
            return true;
        },
    )!;
    if not is_made {
        return .value(.none);
    }
    let is_own := if let .some(person) := actor { person == id } else { false };
    if not is_own and let .some(owner) := accounts.store.accounts.find(memory, account)! {
        _ = base.notify(accounts, &owner, .recovery_drawn);
    }
    return .value(.some(codes));
};

pub const recovery_left := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    kind: model.RecoveryKind,
) -> Result(u64, error.Error) {
    let own := orm.where(RecoveryCode, .account, .equal, base.key_of(id)).where(.kind, .equal, kind);
    return accounts.store.account_recovery_codes.count(own)!;
};

/// Whether the account has this code for a new password, which is looked at and not spent.
pub const recovery_is_live := fn(accounts: *Accounts, id: proof.AccountId, typed: String) -> Result(b8, error.Error) {
    let .some(hash) := one_time.hash_of(typed) else {
        return false;
    };
    let own := orm.where(RecoveryCode, .account, .equal, base.key_of(id)).where(.kind, .equal, .password);
    return accounts.store.account_recovery_codes.count(own.where(.hash, .equal, hash.bytes[..]))! > 0;
};

/// Spends one of the account's codes. Deleting the row is the check, so of two that send one code at once one is let
/// through. Its 80 bits need no limit on guesses.
pub const recovery_spend := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    kind: model.RecoveryKind,
    typed: String,
) -> Result(b8, error.Error) {
    let .some(hash) := one_time.hash_of(typed) else {
        return false;
    };
    let account := base.key_of(id);
    return accounts.connection.transaction(
        fn[accounts, account, kind, hash]() -> Result(b8, error.Error) {
            let spent := accounts.store.execute(
                sql"delete from account_recovery_codes where account = {account} and kind = {kind}
                    and hash = {hash.bytes[..]}",
            )!;
            if spent == 0 {
                log.count("accounts.recovery.refused", 1);
                return false;
            }
            base.record(accounts, .none, account, .recovery_used, f"{kind}")!;
            return true;
        },
    )!;
};
