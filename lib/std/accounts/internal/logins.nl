//! `std/accounts/login` with the one function that takes a proof on its caller's word, which only modules below
//! `std/accounts` can reach, R-228.
scope logins;

const account := scope "std/accounts/account";
const arena := scope "std/arena";
const base := scope "std/accounts/base";
const convert := scope "std/convert";
const error := scope "std/error";
const factor := scope "std/accounts/factor";
const hash := scope "std/crypto/hash";
const log := scope "std/log";
const math := scope "std/math";
const model := scope "std/accounts/model";
const one_time := scope "std/accounts/one_time";
const orm := scope "std/orm";
const password := scope "std/accounts/password";
const proof := scope "std/accounts/internal/proof";
const queries := scope "std/sql";
const risk := scope "std/accounts/risk";
const seal := scope "std/crypto/seal";
const sessions := scope "std/accounts/internal/sessions";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const throttle := scope "std/accounts/throttle";
const time := scope "std/time";

const sql := base.sql;
const Accounts := base.Accounts;
const Account := model.Account;
const Attempt := model.Attempt;

const PENDING_LABEL := "accounts-second-factor";
pub const PENDING_LIFE: time.Duration = time.minutes(5);
const ATTEMPTS_SHOWN_MAX: u64 = 100;

/// Where an attempt comes from. Every field may be empty; what is empty is never known from before.
pub const From := struct {
    address: String = "";
    /// What counts as one client, the address where this is empty. An IPv6 host has a whole /64 to call from, so there
    /// it is the /64.
    source: String = "";
    /// The address's network, its /24 or /48, which stays when a provider hands out a new address.
    network: String = "";
    agent: String = "";
    /// Random bytes the browser keeps in a cookie of its own. They open nothing.
    #secret
    device: ?Slice(*u8) = .none;
};

pub const From.counted := fn(from: *From) -> String {
    return if from.source.count > 0 { from.source } else { from.address };
};

const From.place := fn(from: *From) -> sessions.Place {
    return .{ address = from.address, agent = from.agent };
};

pub const Request := struct {
    name: String;
    password: password.Typed;
    from: From = .{};
    /// The request came with a solved puzzle, which the caller checked and spent.
    has_worked: b8 = false;
};

/// The right password was given and a code is owed. Good for `PENDING_LIFE` and for opening one session.
#secret
@not(Formattable)
pub const Pending := struct {
    text: String;
};

pub const Pending.reveal := fn(pending: Pending) -> String {
    return pending.text;
};

pub const Answer := union {
    opened: sessions.Opened;
    second_factor: Pending;
    /// A code went to the owner's address, and `with_code` takes it.
    mailed_code: Pending;
    /// Zero bits the puzzle asks for.
    work_needed: u32;
    wait: time.Duration;
    /// Too many passwords are being checked at this moment.
    busy;
    refused;
};

pub const with_password := fn(
    accounts: *Accounts,
    request: Request,
    memory: *mut arena.Arena,
) -> Result(Answer, error.Error) {
    let shared := accounts.shared;
    let now := context.clock.now();
    let found := account.find_by_name(accounts, request.name, memory)!;
    let mut history := history_read(accounts, &found, &request.from)!;
    let source := request.from.counted();
    let (source_before, name_before) := shared.watch.counts(source, request.name, now);
    history.address = source_before;
    history.account = name_before;

    let gate := risk.gate(&shared.options.policy, &history, request.has_worked);
    if gate.verdict == .work {
        // It counts, so an address that never solves one stays busy. No row is written: it would cost whoever floods
        // nothing and this machine its disk.
        _ = shared.watch.count(.{ address = source, name = request.name, has_failed = false }, now);
        return work_needed(accounts, &history, gate.reasons);
    }
    // A known device waits for its own attempts alone. Others pay for what strangers did to the name with work, and
    // wait for what came from their own network.
    let is_known := history.is_device_known;
    if not is_known and not request.has_worked and shared.throttle.admit(.login_name, request.name) is .error(_) {
        return work_needed(accounts, &history, .{ .account_hot });
    }
    let bucket := if let .some(device) := &device_hash(&request.from) and is_known {
        f"{request.name} {device}"
    } else {
        f"{request.name} {source}"
    };
    if let .error(.wait(left)) := shared.throttle.admit(.login, bucket) {
        return .value(.wait(left));
    }
    let asker: password.Asker = if let .some(row) := &found and is_known { asker_of(row) } else { .stranger(
        shared.watch.name_key(request.name),
    ) };

    let stored: ?password.Stored = if let .some(row) := &found and let .some(kept) := row.password {
        .some(password.Stored.(kept))
    } else {
        .none
    };
    let checked := switch shared.keeper.check(request.password, stored, asker, memory) {
        case .value(answer): { answer };
        case .error(.busy): {
            return .value(.busy);
        };
        // Only the log tells: whoever types cannot mend the row.
        case .error(.malformed), .error(.pepper_unknown): { password.Checked.wrong };
        case .error(.out_of_memory): {
            return .error(error.create(.out_of_memory, "no memory is left"));
        };
    };
    let is_disabled := if let .some(row) := &found { row.disabled is .some(_) } else { false };
    let is_right := checked is .right(_) and not is_disabled;

    let (of_address, of_account) := shared.watch.count(
        .{
            address = source,
            name = request.name,
            has_failed = not is_right,
            last_stored = last_attempt(accounts, &found)!,
        },
        now,
    );
    history.address = of_address;
    history.account = of_account;
    if not is_right and risk.is_worth_telling(&shared.options.policy, &of_account) {
        guesses_tell(accounts, &found, of_account.failures, now)!;
    }
    let .some(owner) := found else {
        return refuse(accounts, &found, &request, .wrong, "nobody has the name")!;
    };
    if not is_right {
        let why := if is_disabled { "the account is disabled" } else { "the password is wrong" };
        return refuse(accounts, &found, &request, .wrong, why)!;
    }

    shared.throttle.cleared(.login, bucket);
    // Hashed before the transaction, so that the database waits for no hash.
    let renewed: ?password.Stored = if let .right(proven) := checked and proven.is_outdated() {
        password_renewed(accounts, &owner, request.password, memory)
    } else {
        .none
    };
    let owner_id := base.id_of(owner.id);
    history.has_second_factor = factor.is_on(accounts, owner_id)!;
    history.is_password_common = shared.options.is_password_common(String.(request.password));
    let score := risk.weigh(&shared.options.policy, &history);
    log.info(
        "a login was weighed",
        .{ account = s64.(owner.id), verdict = score.verdict, reasons = score.reasons, points = score.points },
    );
    let owes_mail := score.verdict == .mail and base.can_notify(accounts, &owner);
    let mut code: ?one_time.Code = .none;
    // Where too many went out no other is sent, and the owner uses one of those: a code opens whichever login of the
    // account it is typed into, so whoever has the password cannot keep the owner waiting by asking on and on.
    if owes_mail and shared.throttle.admit(.mail, f"login {s64.(owner.id)}") is .value(_) {
        code = .some(one_time.Code.create(memory)!);
    }
    let owes := history.has_second_factor;
    let answer := accounts.connection.transaction(
        fn[accounts, request, found, owner, renewed, score, owes, owes_mail, code, memory]() -> Result(
            Answer,
            error.Error,
        ) {
            if sessions.current(accounts, &owner, memory)! is .none {
                return .value(.refused);
            }
            if let .some(stored) := renewed {
                password_replace(accounts, &owner, stored)!;
            }
            let from := &request.from;
            let attempt := attempt_store(accounts, &found, from, .password, .right, request.has_worked, &score)!;
            if score.verdict == .mail {
                // The owner and an administrator should see that someone had the right password.
                base.record(accounts, .none, owner.id, .login_unusual, f"{score.reasons}")!;
            }
            if let .some(made) := &code {
                mailed_code_store(accounts, &owner, made)!;
            }
            if owes_mail {
                return .value(.mailed_code(pending_seal(accounts, attempt, &owner, memory)!));
            }
            // Asked for whatever the score says: the score only decides about accounts without one.
            if owes {
                return .value(.second_factor(pending_seal(accounts, attempt, &owner, memory)!));
            }
            return finish(accounts, attempt, &owner, .{ proof = .password }, from, memory)!;
        },
    )!;
    if let .some(made) := &code and answer is .mailed_code(_) {
        // Sent once the row that knows it is safe.
        if not base.notify(accounts, &owner, .login_code, made.reveal(), PENDING_LIFE) {
            // As if none had been made, so the next try sends one and does not ask for a code that nobody has.
            _ = mailed_code_spend(accounts, owner.id, made.reveal())!;
            shared.throttle.cleared(.mail, f"login {s64.(owner.id)}");
            return .value(.busy);
        }
    }
    return .value(answer);
};

/// How much a puzzle for this name from there asks for now, whether or not anybody has the name.
pub const work_bits := fn(accounts: *Accounts, name: String, from: *From) -> u32 {
    let shared := accounts.shared;
    let (of_address, of_account) := shared.watch.counts(from.counted(), name, context.clock.now());
    return risk.work_bits(&shared.options.policy, &.{ address = of_address, account = of_account });
};

const work_needed := fn(
    accounts: *Accounts,
    history: *risk.History,
    reasons: risk.Reasons,
) -> Result(Answer, error.Error) {
    log.count(verdict_metric(.work), 1);
    log.info("a login has to solve a puzzle first", .{ reasons });
    return .value(.work_needed(risk.work_bits(&accounts.shared.options.policy, history)));
};

const mailed_code_store := fn(accounts: *Accounts, owner: *Account, code: *one_time.Code) -> Result(void, error.Error) {
    let .some(digest) := one_time.hash_of(code.reveal()) else {
        unreachable("a code this program made has the form of one");
    };
    let mut row := model.Link.{
        id = .{},
        account = owner.id,
        purpose = .login_code,
        hash = digest.bytes[..],
        email = owner.email.or(""),
        expires = context.clock.now() + PENDING_LIFE,
    };
    accounts.store.account_links.insert(&mut row)!;
};

/// Deleting the row is the check. Its 80 bits need no limit on guesses.
const mailed_code_spend := fn(accounts: *Accounts, owner: orm.Id(Account), typed: String) -> Result(b8, error.Error) {
    let .some(digest) := one_time.hash_of(typed) else {
        return false;
    };
    let purpose := model.LinkPurpose.login_code;
    return accounts.store.execute(
        sql"delete from account_links where account = {owner} and purpose = {purpose} and hash = {digest.bytes[..]}
            and expires > {context.clock.now()}",
    )! == 1;
};

/// The second step. `pending` is what the first gave.
pub const with_code := fn(
    accounts: *Accounts,
    pending: String,
    typed: factor.Typed,
    from: From,
    memory: *mut arena.Arena,
) -> Result(Answer, error.Error) {
    let secrets := &accounts.shared.options.secrets;
    let content := switch seal.token_open(secrets, PENDING_LABEL, pending, context.clock.now(), memory) {
        case .value(opened): { opened };
        case .error(.refused), .error(.expired): {
            log.info("a second step came without a first one");
            return .value(.refused);
        };
        case .error(.out_of_memory): {
            return .error(error.create(.out_of_memory, "no memory is left"));
        };
    };
    defer content.wipe();
    let (id_text, epoch_text) := text.cut(text.from_utf8(content.reveal())!, ' ').or(("", ""));
    let id := orm.Id(Attempt).(s64.parse(id_text)!);
    let epoch := u64.parse(epoch_text)!;
    let .some(attempt) := accounts.store.account_attempts.find(memory, id)! else {
        return .value(.refused);
    };
    let .some(owner_id) := attempt.account else {
        return .value(.refused);
    };
    let .some(owner) := accounts.store.accounts.find(memory, owner_id)! else {
        return .value(.refused);
    };
    let is_half_open := attempt.proof == .provider or (attempt.proof == .password and attempt.password == .right);
    let is_shut := owner.disabled is .some(_) or owner.epoch != epoch;
    if attempt.has_opened or not is_half_open or attempt.verdict == .refuse or is_shut {
        log.info("a second step was refused before its code", .{ account = s64.(owner_id) });
        return .value(.refused);
    }
    if attempt.verdict == .mail {
        if not mailed_code_spend(accounts, owner_id, String.(typed))! {
            log.info("a mailed code was wrong", .{ account = s64.(owner_id) });
            return .value(.refused);
        }
        accounts.shared.throttle.cleared(.mail, f"login {s64.(owner_id)}");
        return finish(accounts, id, &owner, .{ proof = attempt.proof }, &from, memory)!;
    }
    let is_known := history_read(accounts, &.some(owner), &from)!.is_device_known;
    return switch factor.check(accounts, base.id_of(owner_id), typed, is_known, memory)! {
        case .accepted, .accepted_recovery: {
            finish(accounts, id, &owner, .{ proof = attempt.proof, has_second_factor = true }, &from, memory)!
        };
        case .refused: { .value(.refused) };
        case .limited: { .value(.wait(time.minutes(1))) };
    };
};

/// Signs in an account that something other than a password has just proven: a passkey or a provider's word. It is
/// never refused for its history, which the attempt still records, and owes the second factor that `how` does not
/// cover.
pub const with_proof := fn(
    accounts: *Accounts,
    owner: *Account,
    how: sessions.How,
    from: From,
    memory: *mut arena.Arena,
) -> Result(Answer, error.Error) {
    if owner.disabled is .some(_) {
        log.info("a login was refused", .{ account = s64.(owner.id), why = "the account is disabled" });
        return .value(.refused);
    }
    let found := ?Account.some(*owner);
    let mut history := history_read(accounts, &found, &from)!;
    let now := context.clock.now();
    let (of_address, of_account) := accounts.shared.watch.count(
        .{
            address = from.counted(),
            name = owner.name,
            has_failed = false,
            last_stored = last_attempt(accounts, &found)!,
        },
        now,
    );
    history.address = of_address;
    history.account = of_account;
    let mut score := risk.weigh(&accounts.shared.options.policy, &history);
    let owes := not how.has_second_factor and factor.is_on(accounts, base.id_of(owner.id))!;
    score.verdict = if owes { .second_factor } else { .allow };
    return accounts.connection.transaction(
        fn[accounts, found, owner, how, from, score, owes, memory]() -> Result(Answer, error.Error) {
            if sessions.current(accounts, owner, memory)! is .none {
                return .value(.refused);
            }
            let attempt := attempt_store(accounts, &found, &from, how.proof, .unchecked, false, &score)!;
            if owes {
                return .value(.second_factor(pending_seal(accounts, attempt, owner, memory)!));
            }
            return finish(accounts, attempt, owner, how, &from, memory)!;
        },
    )!;
};

/// What a caller shows to prove again who they are.
pub const Given := union {
    password: password.Typed;
    code: factor.Typed;
};

/// Checks `given` for the holder of the session `received` belongs to, and gives the session a new token whose proof is
/// of now, as `#auth.SignedIn.{ within = ... }` asks for.
pub const prove_again := fn(
    accounts: *Accounts,
    received: String,
    given: Given,
    memory: *mut arena.Arena,
) -> Result(Answer, error.Error) {
    let caller := switch sessions.check(accounts, received, memory)! {
        case .caller(known): { known };
        case .refused(_): {
            return .value(.refused);
        };
    };
    let facts := caller.facts();
    let .some(id) := facts.account else {
        return .value(.refused);
    };
    // By the session, so that a thief's guesses on a stolen one hold up nobody on another.
    let .some(session) := facts.session else {
        return .value(.refused);
    };
    let bucket := f"{s64.(session)}";
    if let .error(.wait(left)) := accounts.shared.throttle.admit(.proof, bucket) {
        return .value(.wait(left));
    }
    // Read before anything is checked: a change that ends all sessions from here on refuses the proof.
    let .some(owner) := account.find(accounts, id, memory)! else {
        return .value(.refused);
    };
    let mut shown := sessions.Shown.{ epoch = owner.epoch };
    switch given {
        case .password(typed): {
            let stored: ?password.Stored = if let .some(kept) := owner.password {
                .some(password.Stored.(kept))
            } else {
                .none
            };
            switch accounts.shared.keeper.check(typed, stored, asker_of(&owner), memory) {
                case .value(.right(_)): { shown.proof = .some(.password); };
                case .value(.wrong), .error(.malformed), .error(.pepper_unknown): {
                    sessions.proof_failed(accounts, session)!;
                    return .value(.refused);
                };
                case .error(.busy): {
                    return .value(.busy);
                };
                case .error(.out_of_memory): {
                    return .error(error.create(.out_of_memory, "no memory is left"));
                };
            }
        };
        case .code(typed): {
            switch factor.check(accounts, id, typed, true, memory)! {
                case .accepted: {
                    // Beside a password a code is the second half and says nothing of the first. Without one it is all
                    // there is to ask for.
                    shown.proof = if owner.password is .some(_) { .none } else { .some(facts.proof) };
                    shown.has_second_factor = true;
                };
                // It passes the factor alone, so a found list does not make a stolen session a fresh one.
                case .accepted_recovery: { shown.has_second_factor = true; };
                case .refused: {
                    sessions.proof_failed(accounts, session)!;
                    return .value(.refused);
                };
                case .limited: {
                    return .value(.wait(time.minutes(1)));
                };
            }
        };
    }
    // Not for a password, or whoever knows their own could keep every slot for a hash busy. A code costs no hash and is
    // good once.
    if given is .code(_) {
        accounts.shared.throttle.cleared(.proof, bucket);
    }
    return .value(
        if let .some(opened) := sessions.replace(accounts, received, .some(shown), memory)! {
            .opened(opened)
        } else {
            .refused
        },
    );
};

pub const Recovered := union {
    done;
    password_refused: account.Refusal;
    refused;
};

/// Sets a new password with a recovery code of kind `.password`. It ends every session and opens none, and an
/// authenticator is still asked for at the next login.
pub const recover := fn(
    accounts: *Accounts,
    name: String,
    code: String,
    typed: password.Typed,
    memory: *mut arena.Arena,
) -> Result(Recovered, error.Error) {
    // The code first and the hash after it, so a stranger costs this machine no hash and nobody has to wait for what
    // others tried. What the time tells is whether the code is right, which only its holder can bring about.
    let known := account.find_by_name(accounts, name, memory)!;
    let id := if let .some(row) := &known { base.id_of(row.id) } else { proof.AccountId.(0) };
    let is_live := factor.recovery_is_live(accounts, id, code)!;
    let .some(holder) := known else {
        log.count("accounts.recovery.refused", 1);
        return .value(.refused);
    };
    if not is_live {
        log.count("accounts.recovery.refused", 1);
        return .value(.refused);
    }
    // Spent below, so a password that is refused leaves the code good.
    let stored := switch account.password_prepare(accounts, typed, asker_of(&holder), memory)! {
        case .stored(made): { made };
        case .refused(why): {
            return .value(.password_refused(why));
        };
    };
    return accounts.connection.transaction(
        fn[accounts, name, code, stored, memory]() -> Result(Recovered, error.Error) {
            let .some(owner) := account.find_by_name(accounts, name, memory)! else {
                return .value(.refused);
            };
            if owner.disabled is .some(_) {
                return .value(.refused);
            }
            let id := base.id_of(owner.id);
            if not factor.recovery_spend(accounts, id, .password, code)! {
                return .value(.refused);
            }
            if not account.password_put(accounts, .some(id), id, stored, .none)! {
                return .value(.refused);
            }
            return .value(.done);
        },
    )!;
};

/// The last attempts on an account, the latest first.
pub const attempts := fn(
    accounts: *Accounts,
    id: proof.AccountId,
    memory: *mut arena.Arena,
) -> Result(Slice(*Attempt), error.Error) {
    let filter := orm.where(Attempt, .account, .equal, base.key_of(id)).order_by(.id, .descending);
    return accounts.store.account_attempts.select(memory, filter.take(ATTEMPTS_SHOWN_MAX))!;
};

/// Forgets what counts against an account, on an administrator's word. What is stored of the attempts stays.
pub const clear := fn(
    accounts: *Accounts,
    actor: base.Actor,
    id: proof.AccountId,
    memory: *mut arena.Arena,
) -> Result(b8, error.Error) {
    let .some(row) := account.find(accounts, id, memory)! else {
        return false;
    };
    base.record(accounts, actor, row.id, .login_cleared)!;
    accounts.shared.throttle.cleared(.login_name, row.name);
    accounts.shared.watch.clear(row.name);
    return true;
};

/// Holds the account's epoch, so whatever ends every session ends this login too.
const pending_seal := fn(
    accounts: *Accounts,
    attempt: orm.Id(Attempt),
    owner: *Account,
    memory: *mut arena.Arena,
) -> Result(Pending, error.Error) {
    let secrets := &accounts.shared.options.secrets;
    let content := f"{s64.(attempt)} {owner.epoch}";
    return Pending.{
        text = seal.token_seal(secrets, PENDING_LABEL, content, PENDING_LIFE, context.clock.now(), memory)!,
    };
};

/// Opens the session and marks its attempt, once: of two second steps at one moment one gets it. Every way in ends
/// here, where the account is read again: what was checked against `owner` opens nothing if it changed since.
const finish := fn(
    accounts: *Accounts,
    attempt: orm.Id(Attempt),
    owner: *Account,
    how: sessions.How,
    from: *From,
    memory: *mut arena.Arena,
) -> Result(Answer, error.Error) {
    return accounts.connection.transaction(
        fn[accounts, attempt, owner, how, from, memory]() -> Result(Answer, error.Error) {
            let .some(now) := sessions.current(accounts, owner, memory)! else {
                return .value(.refused);
            };
            let marked := accounts.store.execute(
                sql"update account_attempts set has_opened = true where id = {attempt} and has_opened = false",
            )!;
            if marked == 0 {
                return .value(.refused);
            }
            let opened := sessions.open_unchecked(accounts, &now, how, from.place(), memory)!;
            if let .some(session) := opened.caller.facts().session {
                _ = accounts.store.execute(
                    sql"update account_attempts set session = {s64.(session)} where id = {attempt}",
                )!;
            }
            return .value(.opened(opened));
        },
    )!;
};

const refuse := fn(
    accounts: *Accounts,
    found: *?Account,
    request: *Request,
    was: model.PasswordWas,
    why: String,
) -> Result(Answer, error.Error) {
    log.count("accounts.login.refused", 1);
    log.info("a login was refused", .{ why });
    let score := risk.Score.{ verdict = .refuse, reasons = .{} };
    _ = attempt_store(accounts, found, &request.from, .password, was, request.has_worked, &score)!;
    return .value(.refused);
};

/// Tells the owner, once in `TOLD_EVERY`, that many failed at their name. For a name nobody has it asks the table the
/// same and tells nobody. Where somebody is told the answer takes a write longer, once a day and under `answers.hold`,
/// which is too seldom to be told from chance.
const guesses_tell := fn(
    accounts: *Accounts,
    found: *?Account,
    failures: u32,
    now: time.Instant,
) -> Result(void, error.Error) {
    let owner := if let .some(row) := found { row.id } else { NOBODY };
    let before := now - TOLD_EVERY;
    let is_due := accounts.connection.transaction(
        fn[accounts, owner, failures, now, before]() -> Result(b8, error.Error) {
            let changed := accounts.store.execute(
                sql"update accounts set guesses_told = {now} where id = {owner} and disabled is null
                    and (guesses_told is null or guesses_told <= {before})",
            )!;
            if changed == 0 {
                return false;
            }
            base.record(accounts, .none, owner, .password_guessed, f"{failures} failed logins within a day")!;
            return true;
        },
    )!;
    log.count("accounts.login.guessed", 1);
    log.warn("many logins fail at one name", .{ failures });
    if is_due and let .some(row) := found {
        _ = base.notify(accounts, row, .password_guessed);
    }
};

/// The password hashed anew at the present cost under the present secret. The login goes on without, since it was
/// right.
const password_renewed := fn(
    accounts: *Accounts,
    owner: *Account,
    typed: password.Typed,
    memory: *mut arena.Arena,
) -> ?password.Stored {
    return switch accounts.shared.keeper.store(typed, asker_of(owner), memory) {
        case .value(stored): { .some(stored) };
        case .error(why): {
            log.warn("a password kept its old hash", .{ account = s64.(owner.id), why });
            .none
        };
    };
};

/// Only over the text that was checked, so a password changed at this moment is not undone.
const password_replace := fn(
    accounts: *Accounts,
    owner: *Account,
    renewed: password.Stored,
) -> Result(void, error.Error) {
    let .some(before) := owner.password else {
        return;
    };
    let after := queries.hidden(String.(renewed));
    let changed := accounts.store.execute(
        sql"update accounts set password = {after} where id = {owner.id} and password = {queries.hidden(before)}",
    )!;
    log.count("accounts.password.renewed", changed);
};

const asker_of := fn(owner: *Account) -> password.Asker {
    return .known(convert.exact(u64, s64.(owner.id)));
};

const device_hash := fn(from: *From) -> ?hash.Digest(hash.SHA256_BYTES) {
    return if let .some(device) := from.device { .some(hash.sha256(device)) } else { .none };
};

/// With the account in it, so the table does not tell which accounts share a network.
const network_hash := fn(from: *From, owner: *?Account) -> ?hash.Digest(hash.SHA256_BYTES) {
    if from.network.count == 0 {
        return .none;
    }
    let .some(row) := owner else {
        return .none;
    };
    return .some(hash.sha256(f"{s64.(row.id)} {from.network}".bytes()));
};

const TOLD_EVERY: time.Duration = time.hours(24);

/// Rows of no account, so that a name nobody has costs the same reads as one somebody has.
const NOBODY: orm.Id(Account) = orm.Id(Account).(0);

/// A device and a network are known from the present epoch alone: whatever ended every session may have ended a
/// thief's, whose device is then as strange as any. The session that did it keeps its own, `sessions.end_all`.
const history_read := fn(accounts: *Accounts, found: *?Account, from: *From) -> Result(risk.History, error.Error) {
    let (owner, epoch) := if let .some(row) := found { (row.id, row.epoch) } else { (NOBODY, 0) };
    // A hash of nothing would be known as soon as one login came without a device, so what is missing matches no row.
    let device: ?Slice(*u8) = if let .some(digest) := &device_hash(from) { .some(digest.bytes[..]) } else { .none };
    let network: ?Slice(*u8) = if let .some(digest) := &network_hash(from, found) {
        .some(digest.bytes[..])
    } else {
        .none
    };
    // Each is one seek, the first into the `opened` index by its two first columns, the second by all four, the third into
    // the one of `network`, and each stops at the first row it finds, however many logins the account has had.
    let counted := accounts.store.first(
        context.temporary,
        sql"select exists(select 1 from account_attempts where account = {owner} and has_opened = true) as is_used,
            exists(select 1 from account_attempts where account = {owner} and has_opened = true and epoch = {epoch}
                and device is {device} and device is not null) as device,
            exists(select 1 from account_attempts where network is {network} and network is not null
                and has_opened = true and epoch = {epoch}) as network",
    )!;
    let .some(known) := counted else {
        return risk.History.{};
    };
    return risk.History.{
        has_logged_in = known.is_used,
        is_device_known = known.device,
        is_network_known = known.network,
    };
};

const last_attempt := fn(accounts: *Accounts, found: *?Account) -> Result(?time.Instant, error.Error) {
    let owner := if let .some(row) := found { row.id } else { NOBODY };
    let mut last: ?time.Instant = .none;
    // By the two halves of the index, where the last row of each is found at once. Over both SQLite would sort them
    // all, and the wrong passwords others tried would show in the time.
    for has_opened in .{ false, true } {
        let half := orm.where(Attempt, .account, .equal, owner).where(.has_opened, .equal, *has_opened);
        let newest := accounts.store.account_attempts.first(context.temporary, half.order_by(.id, .descending))!;
        if let .some(row) := newest {
            last = .some(math.max(row.at, last.or(row.at)));
        }
    }
    return .value(last);
};

const attempt_store := fn(
    accounts: *Accounts,
    found: *?Account,
    from: *From,
    how: proof.Proof,
    was: model.PasswordWas,
    has_worked: b8,
    score: *risk.Score,
) -> Result(orm.Id(Attempt), error.Error) {
    let device := device_hash(from);
    let network := network_hash(from, found);
    let mut row := Attempt.{
        id = .{},
        at = context.clock.now(),
        account = if let .some(owner) := found { .some(owner.id) } else { .none },
        epoch = if let .some(owner) := found { owner.epoch } else { 0 },
        proof = how,
        password = was,
        has_worked,
        address = text.truncate(from.address, 63),
        device = if let .some(digest) := &device { .some(digest.bytes[..]) } else { .none },
        network = if let .some(digest) := &network { .some(digest.bytes[..]) } else { .none },
        agent = text.truncate(from.agent, 127),
        verdict = score.verdict,
        reasons = f"{score.reasons}",
        points = score.points,
    };
    accounts.store.account_attempts.insert(&mut row)!;
    log.count(verdict_metric(score.verdict), 1);
    for reason in score.reasons {
        log.count(reason_metric(reason), 1);
    }
    return row.id;
};

const verdict_metric := fn(verdict: risk.Verdict) -> String {
    return switch verdict {
        case .allow: { "accounts.login.allow" };
        case .work: { "accounts.login.work" };
        case .second_factor: { "accounts.login.second_factor" };
        case .mail: { "accounts.login.mail" };
        case .refuse: { "accounts.login.refuse" };
    };
};

/// A wave of stolen passwords shows as `address_hot` rising.
const reason_metric := fn(reason: risk.Reason) -> String {
    return switch reason {
        case .new_device: { "accounts.login.reason.new_device" };
        case .new_network: { "accounts.login.reason.new_network" };
        case .address_hot: { "accounts.login.reason.address_hot" };
        case .account_hot: { "accounts.login.reason.account_hot" };
        case .account_failures: { "accounts.login.reason.account_failures" };
        case .burst: { "accounts.login.reason.burst" };
        case .password_common: { "accounts.login.reason.password_common" };
    };
};
