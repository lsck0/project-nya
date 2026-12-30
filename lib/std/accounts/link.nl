//! What goes out by mail: a link that proves an address, and one that sets a new password. This makes and redeems their
//! tokens and sends nothing.
//!
//! ```nya
//! if let .some(letter) := link.reset_begin(&accounts, typed_address, memory)! { post(letter); }
//! // Whatever came of it, the answer is the same: "if the address is known, a mail is on its way".
//! ```
scope link;

const account := scope "std/accounts/account";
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
const text := scope "std/text";
const time := scope "std/time";

const sql := base.sql;
const Accounts := base.Accounts;
const Account := model.Account;
const Link := model.Link;

pub const EMAIL_BYTES_MAX: u64 = 254;
/// Time to change to the mail program, and an old mail is dead.
pub const CONFIRM_LIFE: time.Duration = time.hours(1);
/// Shorter: whoever reads this mail gets into the account.
pub const RESET_LIFE: time.Duration = time.minutes(15);

pub const Letter := struct {
    to: String;
    purpose: model.LinkPurpose;
    /// The account's name, to greet its owner by.
    name: String;
    token: one_time.Token;
    life: time.Duration;
};

/// The form an address is compared in, lower case. One `@` with something before it and a domain with a dot after it,
/// and none of the bytes that would end a header or an attribute.
pub const email_fold := fn(address: String, memory: *mut arena.Arena) -> Result(?String, arena.OutOfMemory) {
    if address.count == 0 or address.count > EMAIL_BYTES_MAX {
        return .value(.none);
    }
    for byte in address.bytes() {
        let is_wrong := *byte <= ' ' or *byte >= 0x7F or *byte == '<' or *byte == '>' or *byte == '"' or *byte == ',' or
            *byte == ';' or *byte == '\\';
        if is_wrong {
            return .value(.none);
        }
    }
    let .some((local, domain)) := text.cut(address, '@') else {
        return .value(.none);
    };
    let has_ends := text.starts_with(domain, ".") or text.ends_with(domain, ".") or text.contains(domain, "..");
    if local.count == 0 or text.contains(domain, "@") or not text.contains(domain, ".") or has_ends {
        return .value(.none);
    }
    return .value(.some(text.to_ascii_lower(memory, address)!));
};

pub const Confirming := union {
    letter: Letter;
    malformed;
    /// Too many mails went out for this account.
    wait: time.Duration;
};

/// A letter to `address` whose link makes it the account's. Until then the account keeps the one it has. Whether
/// another account has it shows only to whoever reads that mail.
pub const confirm_begin := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    address: String,
    memory: *mut arena.Arena,
) -> Result(Confirming, error.Error) {
    let .some(folded) := email_fold(address, memory)! else {
        return .value(.malformed);
    };
    let .some(owner) := account.find(accounts, id, memory)! else {
        return .error(error.create(.account_missing, "the account is gone"));
    };
    // Or one account could fill a stranger's mailbox.
    if let .error(.wait(left)) := accounts.shared.throttle.admit(.mail, f"confirm {s64.(owner.id)}") {
        return .value(.wait(left));
    }
    return .value(.letter(letter_make(accounts, &owner, .email_confirm, folded, CONFIRM_LIFE, memory)!));
};

/// A letter to the account that proved `address` as its own, `.none` where there is none. The caller answers the same
/// for both, and as fast.
pub const reset_begin := fn(
    accounts: *Accounts,
    address: String,
    memory: *mut arena.Arena,
) -> Result(?Letter, error.Error) {
    let .some(folded) := email_fold(address, memory)! else {
        return .value(.none);
    };
    let found := accounts.store.accounts.first(memory, orm.where(Account, .email, .equal, folded))!;
    let .some(owner) := found else {
        log.info("a reset was asked for an address nobody has");
        return .value(.none);
    };
    if owner.disabled is .some(_) {
        log.info("a reset was asked for a disabled account", .{ account = s64.(owner.id) });
        return .value(.none);
    }
    if accounts.shared.throttle.admit(.mail, f"reset {s64.(owner.id)}") is .error(_) {
        // Whoever asks on and on for a name they know holds up nothing: each link sent before works for `RESET_LIFE`,
        // which is longer than the longest wait for the next.
        return .value(.none);
    }
    return .value(.some(letter_make(accounts, &owner, .password_reset, folded, RESET_LIFE, memory)!));
};

const letter_make := fn(
    accounts: *Accounts,
    owner: *Account,
    purpose: model.LinkPurpose,
    email: String,
    life: time.Duration,
    memory: *mut arena.Arena,
) -> Result(Letter, error.Error) {
    let token := one_time.Token.create(memory)!;
    let .some(hash) := one_time.token_hash(token.reveal()) else {
        unreachable("a token this program made has the length of one");
    };
    let mut row := Link.{
        id = .{},
        account = owner.id,
        purpose,
        hash = hash.bytes[..],
        email,
        expires = context.clock.now() + life,
    };
    accounts.connection.transaction(
        fn[accounts, purpose, mut row]() -> Result(void, error.Error) {
            let mut older := orm.where(Link, .account, .equal, row.account).where(.purpose, .equal, purpose);
            if purpose == .password_reset {
                // Anyone may ask for one, so it must not kill the one its owner is about to open.
                older = older.where(.expires, .less, context.clock.now());
            }
            _ = accounts.store.account_links.delete_where(older)!;
            accounts.store.account_links.insert(&mut row)!;
        },
    )!;
    return Letter.{ to = email, purpose, name = owner.name, token, life };
};

/// Takes a link out of the table if it is live, which is the check: it opens once, however many come at one moment. One
/// that is not `asker`'s stays.
const spend := fn(
    accounts: *Accounts,
    token: String,
    purpose: model.LinkPurpose,
    asker: ?proof.AccountId,
    memory: *mut arena.Arena,
) -> Result(?Link, error.Error) {
    let .some(hash) := one_time.token_hash(token) else {
        return .value(.none);
    };
    let now := context.clock.now();
    let mut same := orm.where(Link, .hash, .equal, hash.bytes[..]).where(.purpose, .equal, purpose);
    if let .some(id) := asker {
        same = same.where(.account, .equal, base.key_of(id));
    }
    let .some(row) := accounts.store.account_links.first(memory, same.where(.expires, .greater, now))! else {
        log.info("a mailed link was refused", .{ purpose });
        return .value(.none);
    };
    let spent := accounts.store.execute(sql"delete from account_links where id = {row.id}")!;
    return .value(if spent == 1 { .some(row) } else { .none });
};

pub const Confirmed := union {
    /// With the address it had before, whose owner should hear of it.
    done: struct {
        account: proof.AccountId;
        name: String;
        before: ?String;
        email: String;
    };
    /// Another account proved it first.
    taken;
    refused;
};

/// `asker` is the account that is signed in where the link was opened. A link that another account had sent is refused,
/// so nobody gives their address away to a stranger's account by a click.
pub const confirm := fn(
    accounts: *Accounts,
    asker: proof.AccountId,
    token: String,
    memory: *mut arena.Arena,
) -> Result(Confirmed, error.Error) {
    return accounts.connection.transaction(
        fn[accounts, asker, token, memory]() -> Result(Confirmed, error.Error) {
            let .some(row) := spend(accounts, token, .email_confirm, .some(asker), memory)! else {
                return .value(.refused);
            };
            let .some(owner) := accounts.store.accounts.find(memory, row.account)! else {
                return .value(.refused);
            };
            if owner.disabled is .some(_) {
                return .value(.refused);
            }
            let others := orm.where(Account, .email, .equal, row.email).where(.id, .not_equal, owner.id);
            if accounts.store.accounts.count(others)! > 0 {
                return .value(.taken);
            }
            _ = accounts.store.execute(sql"update accounts set email = {row.email} where id = {owner.id}")!;
            // A reset that went to the old address must not outlive it.
            let resets := orm.where(Link, .account, .equal, owner.id).where(.purpose, .equal, .password_reset);
            _ = accounts.store.account_links.delete_where(resets)!;
            let id := base.id_of(owner.id);
            base.record(accounts, .some(id), owner.id, .email_confirmed)!;
            return .value(.done(.{ account = id, name = owner.name, before = owner.email, email = row.email }));
        },
    )!;
};

pub const Reset := union {
    done: proof.AccountId;
    password_refused: account.Refusal;
    refused;
};

/// Sets a new password by the link, ends every session and opens none, so a second factor is asked for as ever.
pub const reset := fn(
    accounts: *Accounts,
    token: String,
    typed: password.Typed,
    memory: *mut arena.Arena,
) -> Result(Reset, error.Error) {
    // Before anything is hashed, or a made up link would cost this machine as much as a login. A live one is spent
    // below.
    let .some(hash) := one_time.token_hash(token) else {
        return .value(.refused);
    };
    let known := orm.where(Link, .hash, .equal, hash.bytes[..]).where(.purpose, .equal, .password_reset);
    let unspent := known.where(.expires, .greater, context.clock.now());
    let .some(live) := accounts.store.account_links.first(memory, unspent)! else {
        return .value(.refused);
    };
    let asker: password.Asker = .known(convert.exact(u64, s64.(live.account)));
    // And before the link is spent, so a password that is refused leaves the link good.
    let stored := switch account.password_prepare(accounts, typed, asker, memory)! {
        case .stored(made): { made };
        case .refused(why): {
            return .value(.password_refused(why));
        };
    };
    return accounts.connection.transaction(
        fn[accounts, token, stored, memory]() -> Result(Reset, error.Error) {
            let .some(row) := spend(accounts, token, .password_reset, .none, memory)! else {
                return .value(.refused);
            };
            let .some(owner) := accounts.store.accounts.find(memory, row.account)! else {
                return .value(.refused);
            };
            if owner.disabled is .some(_) or owner.email.or("") != row.email {
                return .value(.refused);
            }
            let id := base.id_of(owner.id);
            if not account.password_put(accounts, .some(id), id, stored, .none)! {
                return .value(.refused);
            }
            accounts.shared.throttle.cleared(.login_name, owner.name);
            return .value(.done(id));
        },
    )!;
};
