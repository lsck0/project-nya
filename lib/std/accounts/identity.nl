//! Signing in on someone else's word: an OpenID provider, a game platform, a company's directory. Whoever calls this
//! has checked that word; here it finds or makes the account.
//!
//! ```nya
//! switch identity.sign_in(&accounts, .{ provider = "steam", subject = "76561197960287930" }, .none, from, memory)! {
//!     case .answer(answer): { };
//!     case .unknown: { };          // nobody has it, and strangers may not register
//!     case .account_refused(why): { };
//! }
//! ```
//!
//! An address the provider reports is never used to find an account: whoever holds it there may not be who holds it
//! here. Only the account's owner links one, signed in.
scope identity;

const account := scope "std/accounts/account";
const arena := scope "std/arena";
const base := scope "std/accounts/base";
const encoding := scope "std/crypto/encoding";
const error := scope "std/error";
const logins := scope "std/accounts/internal/logins";
const model := scope "std/accounts/model";
const one_time := scope "std/accounts/one_time";
const orm := scope "std/orm";
const proof := scope "std/accounts/internal/proof";
const secrets := scope "std/crypto/secret";
const sessions := scope "std/accounts/internal/sessions";
const text := scope "std/text";

const Accounts := base.Accounts;
const Account := model.Account;
const Identity := model.Identity;

pub const PROVIDER_BYTES_MAX: u64 = 39;
pub const SUBJECT_BYTES_MAX: u64 = 127;
pub const IDENTITIES_MAX: u64 = 8;

/// Who the provider says it is. `subject` is its own unchanging number for the person, never a name or an address.
pub const Claim := struct {
    provider: String;
    subject: String;
};

/// A provider is lower case letters, digits, `.`, `-` and `_`. A subject with an `@` is an address someone else may get
/// one day, so it is refused.
pub const Claim.is_valid := fn(claim: *Claim) -> b8 {
    if claim.provider.count == 0 or claim.provider.count > PROVIDER_BYTES_MAX {
        return false;
    }
    for byte in claim.provider.bytes() {
        let is_lower := *byte >= 'a' and *byte <= 'z';
        if not (is_lower or text.is_digit(*byte) or *byte == '.' or *byte == '-' or *byte == '_') {
            return false;
        }
    }
    if claim.subject.count == 0 or claim.subject.count > SUBJECT_BYTES_MAX {
        return false;
    }
    for byte in claim.subject.bytes() {
        if *byte == '@' or text.is_control(*byte) {
            return false;
        }
    }
    return true;
};

pub const Answer := union {
    answer: logins.Answer;
    unknown;
    account_refused: account.Refusal;
    claim_malformed;
};

const Joined := union {
    owner: Account;
    unknown;
    account_refused: account.Refusal;
};

/// Signs the account in that has the identity. A stranger gets a new account where `Options.registration` is `open`, or
/// `invited` with an `invite`. A second factor the account has is still owed.
pub const sign_in := fn(
    accounts: *Accounts,
    claim: Claim,
    invite: ?one_time.Code,
    from: logins.From,
    memory: *mut arena.Arena,
) -> Result(Answer, error.Error) {
    if not claim.is_valid() {
        return .value(.claim_malformed);
    }
    // One transaction from looking to making, so two first sign ins at once make one account.
    let joined := accounts.connection.transaction(
        fn[accounts, claim, invite, memory]() -> Result(Joined, error.Error) {
            if let .some(held) := find(accounts, &claim, memory)! {
                let .some(owner) := accounts.store.accounts.find(memory, held.account)! else {
                    return .value(.unknown);
                };
                return .value(.owner(owner));
            }
            let registration := accounts.shared.options.registration;
            if registration == .closed or (registration == .invited and invite is .none) {
                return .value(.unknown);
            }
            let name := name_draw(&claim, memory)!;
            return switch account.register(accounts, .{ name, invite }, .none, memory)! {
                case .refused(why): { .value(.account_refused(why)) };
                case .account(owner): {
                    store(accounts, owner.id, &claim)!;
                    .value(.owner(owner))
                };
            };
        },
    )!;
    return switch joined {
        case .unknown: { .value(.unknown) };
        case .account_refused(why): { .value(.account_refused(why)) };
        case .owner(owner): {
            .value(.answer(logins.with_proof(accounts, &owner, .{ proof = .provider }, from, memory)!))
        };
    };
};

pub const Linked := enum u8 {
    done;
    /// It opens an account already.
    taken;
    /// The account has one of this provider, or `IDENTITIES_MAX`.
    full;
    malformed;
};

/// For a caller who proved who they are a moment ago: it is another way into their account.
pub const link := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    claim: Claim,
    memory: *mut arena.Arena,
) -> Result(Linked, error.Error) {
    if not claim.is_valid() {
        return .value(.malformed);
    }
    let key := base.key_of(id);
    return accounts.connection.transaction(
        fn[accounts, key, claim, memory]() -> Result(Linked, error.Error) {
            if find(accounts, &claim, memory)! is .some(_) {
                return .value(.taken);
            }
            let held := orm.where(Identity, .account, .equal, key);
            let same := held.where(.provider, .equal, claim.provider);
            let identities := &accounts.store.account_identities;
            if identities.count(same)! > 0 or identities.count(held)! >= IDENTITIES_MAX {
                return .value(.full);
            }
            store(accounts, key, &claim)!;
            return .value(.done);
        },
    )!;
};

pub const Unlinked := enum u8 {
    done;
    missing;
    /// It is the only way into the account.
    last;
};

/// Ends every session but `kept` too, since one of them may have come in by this identity.
pub const unlink := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    provider: String,
    kept: ?proof.SessionId,
) -> Result(Unlinked, error.Error) {
    let key := base.key_of(id);
    return accounts.connection.transaction(
        fn[accounts, id, key, provider, kept]() -> Result(Unlinked, error.Error) {
            let same := orm.where(Identity, .account, .equal, key).where(.provider, .equal, provider);
            if accounts.store.account_identities.count(same)! == 0 {
                return .value(.missing);
            }
            if account.ways_in_count(accounts, key)! <= 1 {
                return .value(.last);
            }
            _ = accounts.store.account_identities.delete_where(same)!;
            _ = sessions.end_all(accounts, id, kept)!;
            base.record(accounts, .some(id), key, .identity_unlinked, provider)!;
            return .value(.done);
        },
    )!;
};

pub const list := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    memory: *mut arena.Arena,
) -> Result(Slice(*Identity), error.Error) {
    let filter := orm.where(Identity, .account, .equal, base.key_of(id)).order_by(.id);
    return accounts.store.account_identities.select(memory, filter)!;
};

const find := fn(accounts: *Accounts, claim: *Claim, memory: *mut arena.Arena) -> Result(?Identity, error.Error) {
    let same := orm.where(Identity, .provider, .equal, claim.provider).where(.subject, .equal, claim.subject);
    return accounts.store.account_identities.first(memory, same)!;
};

const store := fn(accounts: *Accounts, owner: orm.Id(Account), claim: *Claim) -> Result(void, error.Error) {
    let mut row := Identity.{ id = .{}, account = owner, provider = claim.provider, subject = claim.subject };
    accounts.store.account_identities.insert(&mut row)!;
    base.record(accounts, .some(base.id_of(owner)), owner, .identity_linked, claim.provider)!;
};

/// `steam_k7q2m4xa`, for its owner to change. Drawn, since the subject in it would tell everyone who they are there.
const name_draw := fn(claim: *Claim, memory: *mut arena.Arena) -> Result(String, error.Error) {
    let mut drawn: u8[5] = .{};
    secrets.entropy_fill(drawn[..])!;
    let suffix := text.to_ascii_lower(memory, encoding.base32_encode(drawn[..], memory)!)!;
    return arena.print(memory, f"{claim.provider}_{suffix}")!;
};
