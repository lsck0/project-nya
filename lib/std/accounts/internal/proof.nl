//! Who a request is from, once something proved it. Only modules below `std/accounts` can import this file, R-228, so
//! `caller_of` is out of a program's reach and a `Caller` is always the end of a check.
scope proof;

const flags := scope "std/flags";
const time := scope "std/time";

/// The number of the account's row, `orm.Id(accounts.Account)` without the table.
pub const AccountId := distinct s64;
pub const SessionId := distinct s64;

/// What a credential may be used for, whatever its holder's permissions are. It narrows them and never widens them.
pub const Scope := enum {
    read;
    write;
    admin;
};

pub const Scopes := flags.flags(Scope);

/// How the caller proved who it is.
pub const Proof := enum u8 {
    token;
    password;
    passkey;
    provider;
    recovery;
};

pub const Facts := struct {
    /// An account's id as text, or a token's own subject.
    subject: String;
    /// `.none` for a token that names no account.
    account: ?AccountId = .none;
    session: ?SessionId = .none;
    scopes: Scopes = Scopes.all;
    proof: Proof;
    /// When a second factor was last checked beside `proof`, `.none` for never. A passkey counts, since the device
    /// checks its holder itself.
    factor_proven: ?time.Instant = .none;
    /// Whether the account has an authenticator, so that `factor_proven` is owed for what changes the ways into it.
    is_factor_on: b8 = false;
    /// The credential was an access token, which programs hand around, and not the session itself.
    is_access: b8 = false;
    /// When the proof was given, not when the session was last used.
    proven: time.Instant;
    expires: time.Instant;
};

pub const Facts.has_second_factor := fn(facts: *Facts) -> b8 {
    return facts.factor_proven is .some(_);
};

/// Whoever made a request, proven. It lives as long as the exchange it came with.
@opaque
pub const Caller := struct {
    known: Facts;
};

pub const Caller.facts := fn(caller: *Caller) -> *Facts {
    return &caller.known;
};

pub const caller_of := fn(known: Facts) -> Caller
requires known.subject.count > 0
{
    return .{ known };
};
