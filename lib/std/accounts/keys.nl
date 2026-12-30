//! An account's passkeys: enrolling one, signing in with one, and making an account that has nothing else.
//!
//! ```nya
//! let asked := keys.sign_in_begin(&accounts, memory)!;             // its challenge goes to the browser
//! switch keys.sign_in(&accounts, answer, from, memory)! {
//!     case .opened(opened): { };
//!     case _: { };
//! }
//! ```
//!
//! A sign in never names an account: the browser is asked for any passkey of the site and the authenticator says whose
//! it is, so there is nothing to ask about who has an account.
scope keys;

const account := scope "std/accounts/account";
const arena := scope "std/arena";
const base := scope "std/accounts/base";
const encoding := scope "std/crypto/encoding";
const error := scope "std/error";
const hash := scope "std/crypto/hash";
const log := scope "std/log";
const logins := scope "std/accounts/internal/logins";
const model := scope "std/accounts/model";
const one_time := scope "std/accounts/one_time";
const orm := scope "std/orm";
const passkey := scope "std/accounts/passkey";
const proof := scope "std/accounts/internal/proof";
const seal := scope "std/crypto/seal";
const secrets := scope "std/crypto/secret";
const sessions := scope "std/accounts/internal/sessions";
const slice := scope "std/slice";
const text := scope "std/text";

const sql := base.sql;
const Accounts := base.Accounts;
const Account := model.Account;
const Passkey := model.Passkey;

const DRAFT_LABEL := "accounts-passkey-draft";
const SIGN_IN_LABEL := "accounts-passkey-sign-in";
const REGISTER_LABEL := "accounts-passkey-register";
const NONCE_BYTES: u64 = 16;
pub const PASSKEYS_MAX: u64 = 16;
const NAME_BYTES_MAX: u64 = 63;

pub const Asked := struct {
    challenge: String;
    /// What the authenticator is to call the account, base64url.
    handle: String = "";
    /// Credentials the account has, which a browser then does not offer to enrol twice, base64url.
    known: Slice(*String) = .{};
    /// For an account yet to be made: its name and handle, sealed, to send back with the answer.
    draft: String = "";
};

pub const BeginRefusal := enum u8 {
    /// The program set no `Options.party`.
    unsupported;
    /// `PASSKEYS_MAX`, or too many challenges out.
    full;
    name_malformed;
    name_reserved;
    closed;
};

pub const Begun := union {
    asked: Asked;
    refused: BeginRefusal;
};

pub const Enrolled := union {
    done: orm.Id(Passkey);
    /// The credential belongs to an account already.
    known;
    full;
    refused;
};

pub const Registered := union {
    opened: sessions.Opened;
    account_refused: account.Refusal;
    refused;
};

/// What the browser answers a sign in with.
pub const Answer := struct {
    credential: Slice(*u8);
    /// The account's handle as the authenticator keeps it.
    handle: Slice(*u8);
    assertion: passkey.Assertion;
};

/// For a caller who proved who they are a moment ago: a passkey is a way in that outlives the session.
pub const enrol_begin := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    memory: *mut arena.Arena,
) -> Result(Begun, error.Error) {
    if accounts.shared.options.party is .none {
        return .value(.refused(.unsupported));
    }
    let key := base.key_of(id);
    let .some(owner) := accounts.store.accounts.find(memory, key)! else {
        return .error(error.create(.account_missing, "the account is gone"));
    };
    let held := accounts.store.account_passkeys.select(memory, orm.where(Passkey, .account, .equal, key))!;
    if held.count >= PASSKEYS_MAX {
        return .value(.refused(.full));
    }
    let known := memory.push_uninitialized(String, held.count)!;
    for index in 0 .. held.count {
        known[index] = encoding.base64url_encode(held[index].credential, memory)!;
    }
    let challenge := challenge_store(accounts, key, memory)!;
    return .value(.asked(.{ challenge, handle = encoding.base64url_encode(owner.handle, memory)!, known }));
};

pub const enrol := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    response: passkey.Registration,
    name: String,
    memory: *mut arena.Arena,
) -> Result(Enrolled, error.Error) {
    let key := base.key_of(id);
    let .some(credential) := registration_check(accounts, key, response, memory)! else {
        return .value(.refused);
    };
    return passkey_store(accounts, key, &credential, name)!;
};

/// Begins an account that opens by a passkey alone. Nothing is stored of it until the passkey answers, so a name is not
/// taken by someone who only asked. Whether another has it only `register` says, once the invite was good where one is
/// needed.
pub const register_begin := fn(
    accounts: *Accounts,
    name: String,
    memory: *mut arena.Arena,
) -> Result(Begun, error.Error) {
    let options := &accounts.shared.options;
    if options.party is .none {
        return .value(.refused(.unsupported));
    }
    if options.registration == .closed {
        return .value(.refused(.closed));
    }
    switch account.name_fold(name, memory) {
        case .value(folded): {
            if not options.is_name_allowed(folded) {
                return .value(.refused(.name_reserved));
            }
        };
        case .error(.name_malformed): {
            return .value(.refused(.name_malformed));
        };
        case .error(.out_of_memory): {
            return .error(error.create(.out_of_memory, "no memory is left"));
        };
    }
    let challenge := challenge_seal(accounts, REGISTER_LABEL, memory)!;
    let mut handle_bytes: u8[account.HANDLE_BYTES] = .{};
    secrets.entropy_fill(handle_bytes[..])!;
    let handle := encoding.base64url_encode(handle_bytes[..], memory)!;
    // The challenge stands in it and is good once, so a draft cannot be kept and used with another.
    let draft := seal.token_seal(
        &options.secrets,
        DRAFT_LABEL,
        f"{challenge} {handle} {name}",
        passkey.CHALLENGE_LIFE,
        context.clock.now(),
        memory,
    )!;
    return .value(.asked(.{ challenge, handle, draft }));
};

const Joined := union {
    owner: Account;
    account_refused: account.Refusal;
};

/// Makes the account with its passkey, both or neither, and signs it in.
pub const register := fn(
    accounts: *Accounts,
    draft: String,
    response: passkey.Registration,
    invite: ?one_time.Code,
    from: logins.From,
    memory: *mut arena.Arena,
) -> Result(Registered, error.Error) {
    let seal_secrets := &accounts.shared.options.secrets;
    let content := switch seal.token_open(seal_secrets, DRAFT_LABEL, draft, context.clock.now(), memory) {
        case .value(opened): { opened };
        case .error(.refused), .error(.expired): {
            return .value(.refused);
        };
        case .error(.out_of_memory): {
            return .error(error.create(.out_of_memory, "no memory is left"));
        };
    };
    defer content.wipe();
    let (challenge, rest) := text.cut(text.from_utf8(content.reveal())!, ' ').or(("", ""));
    let (handle_text, name_text) := text.cut(rest, ' ').or(("", ""));
    // The new account's row goes on holding it.
    let name := name_text.copy(memory)!;
    let handle := encoding.base64url_decode(handle_text, memory)!;
    let .some(credential) := draft_registration_check(accounts, challenge, response, memory)! else {
        return .value(.refused);
    };
    let made := accounts.connection.transaction(
        fn[accounts, name, invite, handle, credential, memory]() -> Result(Joined, error.Error) {
            let owner := switch account.register(accounts, .{ name, invite }, .some(handle), memory)! {
                case .account(row): { row };
                case .refused(why): {
                    return .value(.account_refused(why));
                };
            };
            return switch passkey_store(accounts, owner.id, &credential, "")! {
                case .done(_): { .value(.owner(owner)) };
                // An error, so that the account goes with it.
                case .known, .full, .refused: {
                    .error(error.create(.passkey_known, "the new account's passkey belongs to another"))
                };
            };
        },
    )!;
    return switch made {
        case .account_refused(why): { .value(.account_refused(why)) };
        case .owner(owner): {
            switch logins.with_proof(accounts, &owner, PASSKEY_PROOF, from, memory)! {
                case .opened(opened): { .value(.opened(opened)) };
                case _: { .value(.refused) };
            }
        };
    };
};

/// It counts as a second factor too, since the authenticator had to check its holder.
const PASSKEY_PROOF: sessions.How = .{ proof = .passkey, has_second_factor = true };

pub const sign_in_begin := fn(accounts: *Accounts, memory: *mut arena.Arena) -> Result(Begun, error.Error) {
    if accounts.shared.options.party is .none {
        return .value(.refused(.unsupported));
    }
    let challenge := challenge_seal(accounts, SIGN_IN_LABEL, memory)!;
    return .value(.asked(.{ challenge }));
};

pub const sign_in := fn(
    accounts: *Accounts,
    answer: Answer,
    from: logins.From,
    memory: *mut arena.Arena,
) -> Result(logins.Answer, error.Error) {
    let .some(owner) := assertion_check(accounts, .none, &answer, memory)! else {
        return .value(.refused);
    };
    return logins.with_proof(accounts, &owner, PASSKEY_PROOF, from, memory)!;
};

/// `login.prove_again` with a passkey: `sign_in_begin` first, and the passkey must be of the session's own account.
pub const prove_again := fn(
    accounts: *Accounts,
    received: String,
    answer: Answer,
    memory: *mut arena.Arena,
) -> Result(logins.Answer, error.Error) {
    let caller := switch sessions.check(accounts, received, memory)! {
        case .caller(known): { known };
        case .refused(_): {
            return .value(.refused);
        };
    };
    let .some(id) := caller.facts().account else {
        return .value(.refused);
    };
    let .some(session) := caller.facts().session else {
        return .value(.refused);
    };
    let .some(owner) := assertion_check(accounts, .some(base.key_of(id)), &answer, memory)! else {
        sessions.proof_failed(accounts, session)!;
        return .value(.refused);
    };
    let shown := sessions.Shown.{ proof = .some(.passkey), has_second_factor = true, epoch = owner.epoch };
    let .some(opened) := sessions.replace(accounts, received, .some(shown), memory)! else {
        return .value(.refused);
    };
    return .value(.opened(opened));
};

pub const list := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    memory: *mut arena.Arena,
) -> Result(Slice(*Passkey), error.Error) {
    let filter := orm.where(Passkey, .account, .equal, base.key_of(id)).order_by(.id);
    return accounts.store.account_passkeys.select(memory, filter)!;
};

pub const Removed := enum u8 {
    done;
    missing;
    /// It is the only way into the account.
    last;
};

/// Ends every session but `kept` too, since one of them may have come in by this passkey.
pub const remove := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    held: orm.Id(Passkey),
    kept: ?proof.SessionId,
) -> Result(Removed, error.Error) {
    let key := base.key_of(id);
    return accounts.connection.transaction(
        fn[accounts, id, key, held, kept]() -> Result(Removed, error.Error) {
            let same := orm.where(Passkey, .id, .equal, held).where(.account, .equal, key);
            if accounts.store.account_passkeys.count(same)! == 0 {
                return .value(.missing);
            }
            if account.ways_in_count(accounts, key)! <= 1 {
                return .value(.last);
            }
            _ = accounts.store.account_passkeys.delete_where(same)!;
            _ = sessions.end_all(accounts, id, kept)!;
            base.record(accounts, .some(id), key, .passkey_removed)!;
            return .value(.done);
        },
    )!;
};

const challenge_store := fn(
    accounts: *Accounts,
    owner: orm.Id(Account),
    memory: *mut arena.Arena,
) -> Result(String, error.Error) {
    let challenge := passkey.challenge_create(memory)!;
    let digest := hash.sha256(challenge.bytes());
    let expires := context.clock.now() + passkey.CHALLENGE_LIFE;
    let mut row := model.Challenge.{ id = .{}, hash = digest.bytes[..], account = owner, expires };
    accounts.connection.transaction(
        fn[accounts, owner, mut row]() -> Result(void, error.Error) {
            // One at a time for an account, so an older page cannot answer any more.
            let older := orm.where(model.Challenge, .account, .equal, owner);
            _ = accounts.store.account_challenges.delete_where(older)!;
            accounts.store.account_challenges.insert(&mut row)!;
        },
    )!;
    return challenge;
};

/// Deleting the row is the check, so a challenge answers once however many ask at one moment.
const challenge_spend := fn(accounts: *Accounts, challenge: String, owner: orm.Id(Account)) -> Result(b8, error.Error) {
    let digest := hash.sha256(challenge.bytes());
    let now := context.clock.now();
    return accounts.store.execute(
        sql"delete from account_challenges where hash = {digest.bytes[..]} and account = {owner} and expires > {now}",
    )! == 1;
};

/// A challenge for someone who has not said who they are. It carries its own seal and expiry and nothing is stored of
/// it, so however many ask, nobody takes a place from another.
const challenge_seal := fn(
    accounts: *Accounts,
    label: String,
    memory: *mut arena.Arena,
) -> Result(String, error.Error) {
    let mut nonce: u8[NONCE_BYTES] = .{};
    secrets.entropy_fill(nonce[..])!;
    let seal_secrets := &accounts.shared.options.secrets;
    return seal.token_seal(seal_secrets, label, nonce[..], passkey.CHALLENGE_LIFE, context.clock.now(), memory)!;
};

/// Whether this program gave the challenge out for `label` a moment ago and nobody answered it yet, which ends it.
const sealed_challenge_spend := fn(
    accounts: *Accounts,
    challenge: String,
    label: String,
    memory: *mut arena.Arena,
) -> Result(b8, error.Error) {
    let now := context.clock.now();
    switch seal.token_open(&accounts.shared.options.secrets, label, challenge, now, memory) {
        case .value(opened): {
            opened.wipe();
            return base.spend(accounts, challenge, now + passkey.CHALLENGE_LIFE)!;
        };
        case .error(.refused), .error(.expired): {
            return false;
        };
        case .error(.out_of_memory): {
            return .error(error.create(.out_of_memory, "no memory is left"));
        };
    }
};

const registration_check := fn(
    accounts: *Accounts,
    owner: orm.Id(Account),
    response: passkey.Registration,
    memory: *mut arena.Arena,
) -> Result(?passkey.Credential, error.Error) {
    let .some(party) := &accounts.shared.options.party else {
        return .value(.none);
    };
    return credential_or_none(
        passkey.register(
            party,
            response,
            .{},
            memory,
            fn[accounts, owner](challenge) {
                challenge_spend(accounts, challenge, owner)
            },
        ),
    )!;
};

/// As `registration_check` for a stranger, whose answer must be to the challenge in their draft.
const draft_registration_check := fn(
    accounts: *Accounts,
    drafted: String,
    response: passkey.Registration,
    memory: *mut arena.Arena,
) -> Result(?passkey.Credential, error.Error) {
    let .some(party) := &accounts.shared.options.party else {
        return .value(.none);
    };
    return credential_or_none(
        passkey.register(
            party,
            response,
            .{},
            memory,
            fn[accounts, drafted, memory](challenge) -> Result(b8, error.Error) {
                return challenge == drafted and sealed_challenge_spend(accounts, challenge, REGISTER_LABEL, memory)!;
            },
        ),
    )!;
};

const credential_or_none := fn(
    checked: Result(passkey.Credential, passkey.Error),
) -> Result(?passkey.Credential, error.Error) {
    return switch checked {
        case .value(credential): { .value(.some(credential)) };
        case .error(.refused(_)): { .value(.none) };
        case .error(.unavailable(failure)): { .error(failure) };
        case .error(.out_of_memory): { .error(.out_of_memory) };
    };
};

/// The passkey's account, once the signature, the handle and the counter are right and the counter is stored. `needed`
/// is the account it has to be, or `.none` for any.
const assertion_check := fn(
    accounts: *Accounts,
    needed: ?orm.Id(Account),
    answer: *Answer,
    memory: *mut arena.Arena,
) -> Result(?Account, error.Error) {
    let .some(party) := &accounts.shared.options.party else {
        return .value(.none);
    };
    if answer.credential.count == 0 or answer.credential.count > passkey.CREDENTIAL_ID_BYTES_MAX {
        return .value(.none);
    }
    let same := orm.where(Passkey, .credential, .equal, answer.credential);
    let .some(held) := accounts.store.account_passkeys.first(memory, same)! else {
        log.info("nobody has the passkey");
        return .value(.none);
    };
    let .some(owner) := accounts.store.accounts.find(memory, held.account)! else {
        return .value(.none);
    };
    let is_needed := if let .some(key) := needed { key == owner.id } else { true };
    if not is_needed or owner.disabled is .some(_) or not slice.equal(answer.handle, owner.handle) {
        log.info("a passkey was refused before its signature", .{ account = s64.(owner.id) });
        return .value(.none);
    }
    let credential := passkey.Credential.{
        id = held.credential,
        algorithm = held.algorithm,
        key = held.key,
        counter = held.counter,
        model = .{},
    };
    let checked := passkey.assert_check(
        party,
        &credential,
        answer.assertion,
        .{},
        memory,
        fn[accounts, memory](challenge) {
            sealed_challenge_spend(accounts, challenge, SIGN_IN_LABEL, memory)
        },
    );
    let proven := switch checked {
        case .value(made): { made };
        case .error(.refused(_)): {
            return .value(.none);
        };
        case .error(.unavailable(failure)): {
            return .error(failure);
        };
        case .error(.out_of_memory): {
            return .error(error.create(.out_of_memory, "no memory is left"));
        };
    };
    // Only over the counter that was read, so of two that show one count at once the second is refused.
    let changed := accounts.store.execute(
        sql"update account_passkeys set counter = {proven.counter_next()}, used = {context.clock.now()}
            where id = {held.id} and counter = {held.counter}",
    )!;
    log.info("a passkey was checked", .{ account = s64.(owner.id), passkey = s64.(held.id) });
    return .value(if changed == 1 { .some(owner) } else { .none });
};

const passkey_store := fn(
    accounts: *Accounts,
    owner: orm.Id(Account),
    credential: *passkey.Credential,
    name: String,
) -> Result(Enrolled, error.Error) {
    let maker := u8[passkey.MODEL_BYTES].(credential.model);
    let mut row := Passkey.{
        id = .{},
        account = owner,
        credential = credential.id,
        algorithm = credential.algorithm,
        key = credential.key,
        counter = credential.counter,
        model = maker[..],
        name = text.truncate(name, NAME_BYTES_MAX),
        used = context.clock.now(),
    };
    return accounts.connection.transaction(
        fn[accounts, owner, mut row]() -> Result(Enrolled, error.Error) {
            let store := &accounts.store;
            if store.account_passkeys.count(orm.where(Passkey, .credential, .equal, row.credential))! > 0 {
                return .value(.known);
            }
            if store.account_passkeys.count(orm.where(Passkey, .account, .equal, owner))! >= PASSKEYS_MAX {
                return .value(.full);
            }
            store.account_passkeys.insert(&mut row)!;
            base.record(accounts, .some(base.id_of(owner)), owner, .passkey_added)!;
            return .value(.done(row.id));
        },
    )!;
};
