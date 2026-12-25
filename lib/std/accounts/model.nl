//! The tables of `std/accounts`. A program that refers to an account names `orm.Id(model.Account)`, and lists `MODELS`
//! beside its own where it opens one store for both.
//!
//! No row holds what opens an account: a password is Argon2id under a secret kept elsewhere, an authenticator's secret
//! is sealed under that secret, and everything else is a hash of what was drawn at random.
scope model;

const orm := scope "std/orm";
const passkey := scope "std/accounts/passkey";
const proof := scope "std/accounts/internal/proof";
const risk := scope "std/accounts/risk";
const time := scope "std/time";
const .{ secret } := scope "std/text";

pub const MODELS: Slice(*type) = .{
    Account,
    Session,
    Authenticator,
    RecoveryCode,
    Passkey,
    Challenge,
    Link,
    Identity,
    Invite,
    Spent,
    Record,
    Attempt,
};

#orm.Model.{ table = "accounts" }
pub const Account := struct {
    id: orm.Id(Self);
    /// As the person writes it. Two names that differ in case are one.
    name: String;
    #orm.Unique
    name_folded: String;
    /// Random, what a passkey calls the account. An authenticator shows it to anyone who holds it, so it says nothing.
    #orm.Unique
    handle: Slice(*u8);
    /// `.none` for an account that signs in with a passkey or a provider alone.
    #secret
    password: ?String = .none;
    /// Only an address its owner proved. The table keeps it unique, so two people proving one at once cannot both have
    /// it.
    #orm.Unique
    email: ?String = .none;
    /// Why nobody may sign in, for the record. `.none` while the account is open.
    disabled: ?String = .none;
    /// When its owner was last told that many fail at its name.
    guesses_told: ?time.Instant = .none;
    /// Climbs whenever every session ends. What was begun under an older one, a login that waits for its code or a
    /// proof that is being checked, opens nothing any more.
    epoch: u64 = 0;
    #orm.CreatedAt
    created: time.Instant = .{};
};

#orm.Model.{ table = "account_sessions" }
pub const Session := struct {
    id: orm.Id(Self);
    #orm.Index
    #orm.References.{ on_delete = .cascade }
    account: orm.Id(Account);
    /// Hashes of the token's two halves: the first finds the row for the session's whole life, the second changes with
    /// every rotation.
    #secret
    #orm.Unique
    family: Slice(*u8);
    #secret
    token: Slice(*u8);
    proof: proof.Proof;
    /// When the second factor was last shown, apart from `proven`: a password shown later does not renew it.
    factor_proven: ?time.Instant = .none;
    /// When the person last proved who they are, not when the session was last used.
    proven: time.Instant;
    used: time.Instant;
    /// Slides with use, up to `ends`. Indexed, so that `sweep` finds the old ones without reading the table.
    #orm.Index
    expires: time.Instant;
    ends: time.Instant;
    address: String = "";
    agent: String = "";
    /// Indexed for `sweep`, as `expires` is.
    #orm.Index
    revoked: ?time.Instant = .none;
    /// Wrong proofs in a row. Too many end it.
    proofs_failed: u32 = 0;
    #orm.CreatedAt
    created: time.Instant = .{};
};

/// The shared secret of an authenticator application, one for an account. It needs no `#orm.Version`: whoever writes
/// what they read does both in one transaction, which holds the database's one lock for writing from its start.
#orm.Model.{ table = "account_authenticators" }
pub const Authenticator := struct {
    #orm.Key
    #orm.References.{ on_delete = .cascade }
    account: orm.Id(Account);
    /// Sealed, bound to the account. `.none` until the first code was typed back.
    #secret
    sealed: ?String = .none;
    /// The next one, asked for and not yet confirmed. The one in use goes on until then.
    #secret
    sealed_next: ?String = .none;
    last_step: u64 = 0;
    attempts: u32 = 0;
    window_started: u64 = 0;
    failures: u32 = 0;
    day_started: u64 = 0;
};

/// What a recovery code stands in for. None does both, so a list that is found is never the whole account.
pub const RecoveryKind := enum u8 {
    /// Sets a new password. The second factor is still asked for.
    password;
    /// Passes the second factor, once the password was right.
    factor;
};

#orm.Model.{ table = "account_recovery_codes" }
pub const RecoveryCode := struct {
    id: orm.Id(Self);
    #orm.Index
    #orm.References.{ on_delete = .cascade }
    account: orm.Id(Account);
    kind: RecoveryKind;
    #secret
    #orm.Unique
    hash: Slice(*u8);
};

#orm.Model.{ table = "account_passkeys" }
pub const Passkey := struct {
    id: orm.Id(Self);
    #orm.Index
    #orm.References.{ on_delete = .cascade }
    account: orm.Id(Account);
    #orm.Unique
    credential: Slice(*u8);
    algorithm: passkey.Algorithm;
    key: Slice(*u8);
    counter: u32;
    model: Slice(*u8);
    name: String = "";
    used: time.Instant;
    #orm.CreatedAt
    created: time.Instant = .{};
};

/// What a signed in browser was given to enrol a passkey and has not answered. Whoever deletes the row has spent it.
#orm.Model.{ table = "account_challenges" }
pub const Challenge := struct {
    id: orm.Id(Self);
    #orm.Unique
    hash: Slice(*u8);
    /// One for an account.
    #orm.Unique
    #orm.References.{ on_delete = .cascade }
    account: orm.Id(Account);
    #orm.Index
    expires: time.Instant;
};

pub const LinkPurpose := enum u8 {
    email_confirm;
    password_reset;
    /// The code a login owes that looks like someone else's.
    login_code;
};

/// A link or a code that went out by mail.
#orm.Model.{ table = "account_links" }
pub const Link := struct {
    id: orm.Id(Self);
    #orm.Index
    #orm.References.{ on_delete = .cascade }
    account: orm.Id(Account);
    purpose: LinkPurpose;
    #secret
    #orm.Unique
    hash: Slice(*u8);
    /// Where it was sent, and for `email_confirm` the address it proves.
    email: String;
    #orm.Index
    expires: time.Instant;
};

/// Someone else's word for who the person is: a provider and its name for them.
#orm.Model.{ table = "account_identities" }
pub const Identity := struct {
    id: orm.Id(Self);
    #orm.Unique.{ group = "account" }
    #orm.References.{ on_delete = .cascade }
    account: orm.Id(Account);
    #orm.Unique.{ group = "account" }
    #orm.Unique.{ group = "subject" }
    provider: String;
    #orm.Unique.{ group = "subject" }
    subject: String;
    #orm.CreatedAt
    created: time.Instant = .{};
};

#orm.Model.{ table = "account_invites" }
pub const Invite := struct {
    id: orm.Id(Self);
    #secret
    #orm.Unique
    hash: Slice(*u8);
    /// `.none` for one the program made.
    #orm.Index
    #orm.References.{ on_delete = .clear }
    maker: ?orm.Id(Account) = .none;
    note: String = "";
    #orm.Index
    expires: time.Instant;
    used: ?time.Instant = .none;
    #orm.References.{ on_delete = .clear }
    used_by: ?orm.Id(Account) = .none;
};

/// A sealed token that was good for one use and had it. The seal alone would let it in again until it expires.
#orm.Model.{ table = "account_spent" }
pub const Spent := struct {
    id: orm.Id(Self);
    /// The digest of the sealed token, its 32 bytes as they are.
    #orm.Unique
    hash: Slice(*u8);
    #orm.Index
    expires: time.Instant;
};

pub const Action := enum u8 {
    created;
    password_changed;
    disabled;
    enabled;
    deleted;
    session_ended;
    email_confirmed;
    recovery_made;
    recovery_used;
    second_factor_on;
    second_factor_changed;
    second_factor_off;
    /// By an administrator, for someone who lost it with its codes.
    second_factor_reset;
    second_factor_failed;
    passkey_added;
    passkey_removed;
    identity_linked;
    identity_unlinked;
    /// The password was right and much spoke against whoever had it.
    login_unusual;
    token_reused;
    login_cleared;
    /// Very many logins failed at the account's name.
    password_guessed;
};

/// What was done to an account and by whom. It refers to no row, so it outlives the account.
#orm.Model.{ table = "account_records" }
pub const Record := struct {
    id: orm.Id(Self);
    #orm.CreatedAt
    #orm.Index
    at: time.Instant = .{};
    /// `.none` for the program itself.
    actor: ?s64;
    #orm.Index
    account: s64;
    action: Action;
    reason: String = "";
};

pub const PasswordWas := enum u8 {
    unchecked;
    right;
    wrong;
};

/// One attempt to sign in, with how it was judged.
#orm.Model.{ table = "account_attempts" }
pub const Attempt := struct {
    id: orm.Id(Self);
    #orm.Index
    at: time.Instant;
    /// `.none` where the name named nobody. With `has_opened`, `epoch` and `device` it makes the index that finds the
    /// attempts which made a device known: each question a login asks is one seek into it, or into `network`.
    #orm.Index.{ group = "opened" }
    #orm.References.{ on_delete = .cascade }
    account: ?orm.Id(Account);
    /// A session came of it, which is what makes its device and network known.
    #orm.Index.{ group = "opened" }
    has_opened: b8 = false;
    /// The account's when it was made, or later that of the session it opened, when that one outlived the others.
    #orm.Index.{ group = "opened" }
    epoch: u64;
    /// The one it opened. Indexed, so that ending the other sessions finds the attempt of the one that stays.
    #orm.Index
    session: ?s64 = .none;
    proof: proof.Proof;
    password: PasswordWas;
    has_worked: b8;
    /// Emptied after a week. It is about a person, so no log shows it.
    #secret
    address: String;
    /// Hashes of the device's id and of the account with its network, which tell later whether they are new.
    #secret
    #orm.Index.{ group = "opened" }
    device: ?Slice(*u8);
    /// It hashes the account's id with the network, so it is indexed alone and names one account's attempts.
    #secret
    #orm.Index
    network: ?Slice(*u8);
    agent: String;
    verdict: risk.Verdict;
    /// Names, `.new_device .address_hot`.
    reasons: String;
    points: u32;
};
