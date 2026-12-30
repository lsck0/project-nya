//! Accounts on routes: registering, signing in and out, the second factor, recovery, sessions, tokens and invites.
//!
//! ```nya
//! const account_routes := scope "std/http/auth/routes"(.{ accounts = this_thread_accounts });
//!
//! pub const SITE := http.routers("site", .{ API, account_routes.ROUTER });
//!
//! // Before the server starts:
//! context.auth.verifier = .some(account_routes.VERIFIER);
//! ```
//!
//! Beside it, each for itself: `passkeys`, `mail_routes`, `provider_routes` and `admin_routes`. A program that knows
//! its callers by a signed token alone needs none of them, see `auth.token_verifier`.
//!
//! A login says "no" in one way and after one time, whatever was wrong. What changes the ways into an account is
//! `#auth.Confirmed`, so a stolen session cannot make itself a home; the page then asks for the password again, and for
//! a code where there is a second factor, and posts each to `/api/session/prove`.
scope routes(
    /// The accounts opened by the calling thread, since a database connection is one thread's.
    accounts: fn() -> *people.Accounts,
    /// Where a form that names no page of its own goes on.
    landing: String = "/",
);

const account := scope "std/accounts/account";
const answers := scope "std/http/auth/answers";
const arena := scope "std/arena";
const auth := scope "std/http/auth/signed_in";
const callers := scope "std/accounts/caller";
const error := scope "std/error";
const factor := scope "std/accounts/factor";
const http := scope "std/http";
const login := scope "std/accounts/login";
const meta := scope "std/meta";
const model := scope "std/accounts/model";
const one_time := scope "std/accounts/one_time";
const orm := scope "std/orm";
const password := scope "std/accounts/password";
const people := scope "std/accounts/base";
const session := scope "std/accounts/session";
const session_sockets := scope "std/http/auth/session_sockets";
const time := scope "std/time";
const work := scope "std/accounts/work";
const .{ secret } := scope "std/text";

const Exchange := http.Exchange;

pub const ROUTES := meta.tagged_in(meta.module(), http.Route);
pub const ROUTER := http.router("accounts", ROUTES);

/// Knows a caller by the session cookie, and a program by the access token in its `Authorization` header. A session's
/// token in that header is refused: a browser's cookie has no business there. What websockets a session opens end with
/// it, `std/http/auth/session_sockets`.
pub const VERIFIER: auth.Verifier = .{ state = meta.any(&NO_STATE), check = verify };

const NO_STATE: b8 = false;

const verify := fn(_: meta.Any, exchange: *mut Exchange) -> Result(auth.Verdict, error.Error) {
    // Before the session is looked at, so that it cannot end unseen between the two.
    session_sockets.watch(exchange, accounts())!;
    let checked := switch auth.credential_of(exchange.request) {
        case .absent: {
            return .value(.absent);
        };
        case .malformed: {
            return .value(.refused("the credential is malformed"));
        };
        case .cookie(found): { session.check(accounts(), found.reveal(), exchange.memory)! };
        case .bearer(found): { session.access_check(accounts(), found.reveal(), exchange.memory)! };
    };
    return switch checked {
        case .caller(caller): { .value(.caller(caller)) };
        case .refused(why): { .value(.refused(arena.print(exchange.memory, f"{why}")!)) };
    };
};

const step_of := fn(name: String, wanted: String) -> answers.Step {
    return .{ name, landing = wanted, otherwise = landing };
};

const caller_id := fn(caller: *auth.Caller) -> Result(callers.AccountId, error.Error) {
    return answers.account_of(caller)!;
};

// Registering.

pub const RegisterRequest := struct {
    name: String;
    #secret
    password: String;
    #secret
    invite: String = "";
    landing: String = "";
};

pub const Registered := struct {
    account: s64;
};

/// Makes an account and signs nobody in.
#http.Route.{
    method = .post,
    path = "/api/register",
    request = RegisterRequest,
    response = Registered,
    statuses = .{ .created, .see_other, .conflict, .forbidden, .service_unavailable, .unprocessable_content },
}
#http.Anyone.{}
#http.Throttle.{ per_minute = 10 }
const register := fn(exchange: *mut Exchange, wanted: RegisterRequest) -> Result(http.Status, error.Error) {
    defer answers.hold(exchange);
    let step := step_of("register", wanted.landing);
    let new := account.New.{
        name = wanted.name,
        password = .some(password.Typed.(wanted.password)),
        invite = code_or_none(wanted.invite),
    };
    return switch account.register(accounts(), new, .none, exchange.memory)! {
        case .refused(why): { answers.account_refused(exchange, step, why)! };
        case .account(made): {
            exchange.response.json(&Registered.{ account = s64.(made.id) })!;
            answers.settle(exchange, step, .created)!
        };
    };
};

const code_or_none := fn(typed: String) -> ?one_time.Code {
    return if typed.count > 0 { .some(.{ text = typed }) } else { .none };
};

// Signing in.

pub const PuzzleRequest := struct {
    /// Of the account the login will name. The puzzle is good for no other.
    name: String;
};

pub const Puzzle := struct {
    challenge: String;
    /// Zero bits SHA-256 of the challenge and the answer must begin with.
    bits: u32;
};

/// A puzzle for a login from an address that failed a lot or by a name many failed on, good once, soon, from there and
/// for that name. The more failed, the more work it is, up to `Policy.work_bits_max`.
#http.Route.{
    method = .post,
    path = "/api/login/challenge",
    request = PuzzleRequest,
    response = Puzzle,
    statuses = .{ .ok },
}
#http.Anyone.{}
#http.Throttle.{ per_minute = 60 }
const login_challenge := fn(exchange: *mut Exchange, sent: PuzzleRequest) -> Result(http.Status, error.Error) {
    let shared := accounts().shared;
    let from := answers.from_of(exchange)!;
    let bits := login.work_bits(accounts(), sent.name, &from);
    let bound := work.Bound.{ address = from.counted(), name = sent.name, bits };
    let challenge := work.create(&shared.options.secrets, &bound, exchange.now, exchange.memory)!;
    answers.secret_json(exchange, &Puzzle.{ challenge, bits })!;
    return .ok;
};

pub const LoginRequest := struct {
    name: String;
    #secret
    password: String;
    challenge: String = "";
    /// The puzzle's answer.
    work: String = "";
    landing: String = "";
};

pub const LoginOwes := struct {
    /// `second_factor`, or `mailed_code` for one that went to the owner's address.
    owes: String;
};

/// Signs in with a password. 202 where a second factor is owed: its code goes to `/api/login/code` within 5 minutes.
#http.Route.{
    method = .post,
    path = "/api/login",
    request = LoginRequest,
    response = answers.SessionGiven,
    statuses = .{
        .ok,
        .accepted,
        .see_other,
        .unauthorized,
        .precondition_required,
        .too_many_requests,
        .service_unavailable,
    },
}
#http.Anyone.{}
#http.Throttle.{ per_minute = 30 }
const login_password := fn(exchange: *mut Exchange, sent: LoginRequest) -> Result(http.Status, error.Error) {
    defer answers.hold(exchange);
    let from := answers.from_of(exchange)!;
    let request := login.Request.{
        name = sent.name,
        password = password.Typed.(sent.password),
        from,
        has_worked = has_worked(exchange, sent.challenge, sent.work, from.counted(), sent.name)!,
    };
    let answer := login.with_password(accounts(), request, exchange.memory)!;
    return login_answer(exchange, step_of("login", sent.landing), answer)!;
};

const has_worked := fn(
    exchange: *mut Exchange,
    challenge: String,
    solution: String,
    source: String,
    name: String,
) -> Result(b8, error.Error) {
    if challenge.count == 0 {
        return false;
    }
    let options := &accounts().shared.options;
    let is_solved := work.is_solved(
        &options.secrets,
        challenge,
        solution,
        source,
        name,
        exchange.now,
        exchange.memory,
    )!;
    // Spent only once solved, so nobody can fill the table with what costs them nothing.
    return is_solved and people.spend(accounts(), challenge, exchange.now + work.LIFE)!;
};

const login_answer := fn(
    exchange: *mut Exchange,
    step: answers.Step,
    answer: login.Answer,
) -> Result(http.Status, error.Error) {
    switch answer {
        case .opened(opened): {
            answers.session_swap(exchange, accounts(), &opened)!;
            return answers.settle(exchange, step, .ok)!;
        };
        case .second_factor(pending): {
            return code_ask(exchange, step, pending, "second_factor")!;
        };
        case .mailed_code(pending): {
            return code_ask(exchange, step, pending, "mailed_code")!;
        };
        case .work_needed(_): {
            return answers.refuse(
                exchange,
                step,
                .precondition_required,
                "solve the puzzle of /api/login/challenge first",
                "the address is busy",
            )!;
        };
        case .wait(left): {
            return answers.wait(exchange, left)!;
        };
        case .busy: {
            return answers.busy(exchange)!;
        };
        case .refused: {
            return answers.refuse(exchange, step, .unauthorized, "that did not match", "see the login's own line")!;
        };
    }
};

const code_ask := fn(
    exchange: *mut Exchange,
    step: answers.Step,
    pending: login.Pending,
    owes: String,
) -> Result(http.Status, error.Error) {
    let held := answers.cookie(answers.PENDING_COOKIE, pending.reveal(), login.PENDING_LIFE)!;
    exchange.response.cookie_set(held)!;
    answers.secret_json(exchange, &LoginOwes.{ owes })!;
    return answers.settle(exchange, step, .accepted)!;
};

pub const CodeRequest := struct {
    #secret
    code: String;
    landing: String = "";
};

/// The second step of a login, with a code of the authenticator application, a recovery code or the one that was
/// mailed.
#http.Route.{
    method = .post,
    path = "/api/login/code",
    request = CodeRequest,
    response = answers.SessionGiven,
    statuses = .{ .ok, .see_other, .unauthorized, .too_many_requests },
}
#http.Anyone.{}
#http.Throttle.{ per_minute = 30 }
const login_code := fn(exchange: *mut Exchange, sent: CodeRequest) -> Result(http.Status, error.Error) {
    defer answers.hold(exchange);
    let step := step_of("login_code", sent.landing);
    let .value(.some(pending)) := exchange.request.cookie(answers.PENDING_COOKIE) else {
        return answers.refuse(exchange, step, .unauthorized, "that did not match", "no first step")!;
    };
    let from := answers.from_of(exchange)!;
    let typed := factor.Typed.(sent.code);
    let answer := login.with_code(accounts(), pending.reveal(), typed, from, exchange.memory)!;
    return login_answer(exchange, step, answer)!;
};

/// Ends the session the browser carries, if it is one. It always works, so nobody is left signed in by a refusal.
#http.Route.{ method = .post, path = "/api/logout", statuses = .{ .no_content, .see_other } }
#http.Anyone.{}
#http.Throttle.{ per_minute = 60 }
const logout := fn(exchange: *mut Exchange) -> Result(http.Status, error.Error) {
    if let .value(.some(held)) := exchange.request.cookie(auth.SESSION_COOKIE) {
        session.end_by_token(accounts(), held.reveal())!;
    }
    answers.cookie_drop(exchange, auth.SESSION_COOKIE)!;
    answers.cookie_drop(exchange, answers.PENDING_COOKIE)!;
    return answers.settle(exchange, step_of("logout", ""), .no_content)!;
};

// The session.

pub const Person := struct {
    name: String;
    /// Proven to be theirs.
    email: ?String;
    signed: answers.SessionGiven;
};

#http.Route.{ method = .get, path = "/api/session", response = Person, statuses = .{ .ok, .not_found } }
#auth.SignedIn.{}
const session_show := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    let .some(owner) := account.find(accounts(), caller_id(&caller)!, exchange.memory)! else {
        return exchange.problem(.not_found, "the account is gone");
    };
    answers.secret_json(
        exchange,
        &Person.{ name = owner.name, email = owner.email, signed = answers.signed_of(&caller) },
    )!;
    return .ok;
};

pub const ProveRequest := struct {
    #secret
    password: String = "";
    #secret
    code: String = "";
    landing: String = "";
};

/// Shows again who is there, by the password or a second factor's code, one at a time. The session gets another token.
#http.Route.{
    method = .post,
    path = "/api/session/prove",
    request = ProveRequest,
    response = answers.SessionGiven,
    statuses = .{ .ok, .see_other, .forbidden, .too_many_requests, .service_unavailable, .unprocessable_content },
}
#auth.SignedIn.{}
const session_prove := fn(
    exchange: *mut Exchange,
    _: auth.Caller,
    sent: ProveRequest,
) -> Result(http.Status, error.Error) {
    defer answers.hold(exchange);
    let step := step_of("prove", sent.landing);
    if (sent.password.count == 0) == (sent.code.count == 0) {
        return answers.settle(exchange, step, exchange.invalid("password", "either the password or a code"))!;
    }
    let .cookie(held) := auth.credential_of(exchange.request) else {
        return answers.refuse(exchange, step, .forbidden, "only a session proves itself again", "an access token")!;
    };
    let given: login.Given = if sent.password.count > 0 {
        .password(password.Typed.(sent.password))
    } else {
        .code(factor.Typed.(sent.code))
    };
    switch login.prove_again(accounts(), held.reveal(), given, exchange.memory)! {
        case .opened(opened): {
            answers.session_give(exchange, &opened, accounts().shared.options.session.longest)!;
            return answers.settle(exchange, step, .ok)!;
        };
        case .wait(left): {
            return answers.wait(exchange, left)!;
        };
        case .busy: {
            return answers.busy(exchange)!;
        };
        // 403 and not 401: the session itself is still good.
        case .refused, .second_factor(_), .mailed_code(_), .work_needed(_): {
            return answers.refuse(exchange, step, .forbidden, "that did not match", "the new proof is wrong")!;
        };
    }
};

/// Gives the session another token after what it may do changed, so that one taken before does not go on, and neither
/// does a websocket opened with it.
const session_rotate := fn(exchange: *mut Exchange) -> Result(void, error.Error) {
    let .cookie(held) := auth.credential_of(exchange.request) else {
        return;
    };
    let .some(opened) := session.rotate(accounts(), held.reveal(), exchange.memory)! else {
        return;
    };
    session_sockets.token_replaced(exchange);
    let longest := accounts().shared.options.session.longest;
    exchange.response.cookie_set(answers.cookie(auth.SESSION_COOKIE, opened.token.reveal(), longest)!)!;
};

pub const SessionShown := struct {
    id: s64;
    created: time.Instant;
    used: time.Instant;
    expires: time.Instant;
    address: String;
    agent: String;
    proof: callers.Proof;
    has_second_factor: b8;
    is_this: b8;
};

#http.Route.{ method = .get, path = "/api/sessions", response = Slice(*SessionShown), statuses = .{ .ok } }
#auth.SignedIn.{}
const sessions_show := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    let rows := session.list(accounts(), caller_id(&caller)!, exchange.memory)!;
    let this := answers.signed_of(&caller).session;
    let shown := exchange.memory.push_uninitialized(SessionShown, rows.count)!;
    for index in 0 .. rows.count {
        let row := &rows[index];
        shown[index] = .{
            id = s64.(row.id),
            created = row.created,
            used = row.used,
            expires = row.expires,
            address = row.address,
            agent = row.agent,
            proof = row.proof,
            has_second_factor = row.factor_proven is .some(_),
            is_this = s64.(row.id) == this,
        };
    }
    answers.secret_json(exchange, &shown)!;
    return .ok;
};

/// Ends one of the caller's sessions. Their own needs nothing; another takes what `#auth.Confirmed` asks for, or
/// whoever holds an old one could keep its owner out. An access token ends none: `/api/token/revoke` is a program's
/// way.
#http.Route.{ method = .delete, path = "/api/sessions/{id}", statuses = .{ .no_content, .not_found } }
#auth.SignedIn.{}
const session_end := fn(exchange: *mut Exchange, caller: auth.Caller, id: s64) -> Result(http.Status, error.Error) {
    let facts := caller.facts();
    let is_own := not facts.is_access and facts.session == .some(callers.SessionId.(id));
    if not is_own and let .some((detail, reason)) := auth.lack_of(&caller, exchange.now) {
        return answers.refuse(exchange, step_of("sessions", ""), .forbidden, detail, reason)!;
    }
    let owner := caller_id(&caller)!;
    let done := answers.while_live(
        accounts(),
        &caller,
        fn[owner, id]() { session.end(accounts(), .some(owner), owner, callers.SessionId.(id)) },
    )!;
    let .some(was_there) := done else {
        return answers.signed_out(exchange);
    };
    // Another account's session is not there either, so its number says nothing.
    return if was_there { .no_content } else { exchange.problem(.not_found, "you have no such session") };
};

pub const Ended := struct {
    ended: u64;
};

/// Ends every session but this one, and what is halfway into the account.
#http.Route.{ method = .post, path = "/api/sessions/end-others", response = Ended, statuses = .{ .ok, .see_other } }
#auth.Confirmed.{}
const sessions_end_others := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    let id := caller_id(&caller)!;
    let kept := caller.facts().session;
    let done := answers.while_live(accounts(), &caller, fn[id, kept]() { session.end_all(accounts(), id, kept) })!;
    let .some(ended) := done else {
        return answers.signed_out(exchange);
    };
    exchange.response.json(&Ended.{ ended })!;
    return answers.settle(exchange, step_of("sessions", ""), .ok)!;
};

// The password.

pub const PasswordRequest := struct {
    #secret
    password: String;
    landing: String = "";
};

/// Sets a new password, or a first one, and ends every other session.
#http.Route.{
    method = .post,
    path = "/api/password",
    request = PasswordRequest,
    statuses = .{ .no_content, .see_other, .not_found, .service_unavailable, .unprocessable_content },
}
#auth.Confirmed.{}
#http.Throttle.{ per_minute = 10 }
const password_change := fn(
    exchange: *mut Exchange,
    caller: auth.Caller,
    sent: PasswordRequest,
) -> Result(http.Status, error.Error) {
    let step := step_of("password", sent.landing);
    let id := caller_id(&caller)!;
    let typed := password.Typed.(sent.password);
    let kept := caller.facts().session;
    return switch account.password_set(accounts(), .some(id), id, typed, kept, exchange.memory)! {
        case .refused(why): { answers.account_refused(exchange, step, why)! };
        case .missing: { exchange.problem(.not_found, "the account or this session is gone") };
        case .done: {
            session_rotate(exchange)!;
            answers.settle(exchange, step, .no_content)!
        };
    };
};

pub const RecoverRequest := struct {
    name: String;
    #secret
    code: String;
    #secret
    password: String;
    landing: String = "";
};

/// Sets a new password with a recovery code. It signs nobody in, and a second factor is asked for at the next login as
/// ever.
#http.Route.{
    method = .post,
    path = "/api/password/recover",
    request = RecoverRequest,
    statuses = .{
        .no_content,
        .see_other,
        .unauthorized,
        .too_many_requests,
        .service_unavailable,
        .unprocessable_content,
    },
}
#http.Anyone.{}
#http.Throttle.{ per_minute = 10 }
const password_recover := fn(exchange: *mut Exchange, sent: RecoverRequest) -> Result(http.Status, error.Error) {
    defer answers.hold(exchange);
    let step := step_of("recover", sent.landing);
    let typed := password.Typed.(sent.password);
    return switch login.recover(accounts(), sent.name, sent.code, typed, exchange.memory)! {
        case .done: { answers.settle(exchange, step, .no_content)! };
        case .password_refused(why): { answers.account_refused(exchange, step, why)! };
        case .refused: {
            answers.refuse(exchange, step, .unauthorized, "that did not match", "no such name or code")!
        };
    };
};

// The second factor.

pub const FactorShown := struct {
    is_on: b8;
    /// Codes that stand in for the application.
    recovery_codes_left: u64;
    /// Codes that set a new password.
    password_codes_left: u64;
};

#http.Route.{ method = .get, path = "/api/second-factor", response = FactorShown, statuses = .{ .ok } }
#auth.SignedIn.{}
const factor_show := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    let id := caller_id(&caller)!;
    let shown := FactorShown.{
        is_on = factor.is_on(accounts(), id)!,
        recovery_codes_left = factor.recovery_left(accounts(), id, .factor)!,
        password_codes_left = factor.recovery_left(accounts(), id, .password)!,
    };
    exchange.response.json(&shown)!;
    return .ok;
};

pub const FactorBegun := struct {
    /// `otpauth://...`, to show as a picture for the application to read.
    #secret
    link: String;
    #secret
    key: String;
};

/// Draws a secret for an authenticator application, shown this once. It counts from `confirm` on, and one that was
/// there before goes on until then.
#http.Route.{
    method = .post,
    path = "/api/second-factor/begin",
    response = FactorBegun,
    statuses = .{ .ok, .not_found },
}
#auth.Confirmed.{}
const factor_begin := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    let id := caller_id(&caller)!;
    let .some(owner) := account.find(accounts(), id, exchange.memory)! else {
        return exchange.problem(.not_found, "the account is gone");
    };
    let .some(begun) := factor.begin(accounts(), id, owner.name, exchange.memory)! else {
        return exchange.problem(.not_found, "the account is gone");
    };
    defer begun.wipe();
    answers.secret_json(exchange, &FactorBegun.{ link = begun.link.reveal(), key = begun.key.reveal() })!;
    return .ok;
};

/// Turns the second factor on with the first code the application shows, and ends every other session.
#http.Route.{
    method = .post,
    path = "/api/second-factor/confirm",
    request = CodeRequest,
    statuses = .{ .no_content, .see_other, .forbidden, .too_many_requests },
}
#auth.Confirmed.{}
const factor_confirm := fn(
    exchange: *mut Exchange,
    caller: auth.Caller,
    sent: CodeRequest,
) -> Result(http.Status, error.Error) {
    let step := step_of("second_factor", sent.landing);
    let typed := factor.Typed.(sent.code);
    let id := caller_id(&caller)!;
    let kept := caller.facts().session;
    let done := answers.while_live(
        accounts(),
        &caller,
        fn[exchange, id, kept, typed]() { factor.confirm(accounts(), id, kept, typed, exchange.memory) },
    )!;
    let .some(verdict) := done else {
        return answers.signed_out(exchange);
    };
    return switch verdict {
        case .accepted: {
            session_rotate(exchange)!;
            answers.settle(exchange, step, .no_content)!
        };
        case .refused: { answers.refuse(exchange, step, .forbidden, "that did not match", "the code is wrong")! };
        case .limited: { answers.wait(exchange, time.minutes(1))! };
    };
};

/// Turns it off, and its recovery codes with it.
#http.Route.{ method = .post, path = "/api/second-factor/remove", statuses = .{ .no_content, .see_other, .not_found } }
#auth.Confirmed.{}
const factor_remove := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    let id := caller_id(&caller)!;
    let done := answers.while_live(accounts(), &caller, fn[id]() { factor.remove(accounts(), .some(id), id) })!;
    let .some(had) := done else {
        return answers.signed_out(exchange);
    };
    if not had {
        return exchange.problem(.not_found, "there is no second factor");
    }
    return answers.settle(exchange, step_of("second_factor", ""), .no_content)!;
};

pub const CodesMade := struct {
    #secret
    codes: Slice(*String);
};

/// New codes that set a new password, shown this once, in place of the older ones. They leave the second factor on.
#http.Route.{ method = .post, path = "/api/recovery", response = CodesMade, statuses = .{ .ok, .conflict } }
#auth.Confirmed.{}
const recovery_create := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    return codes_give(exchange, &caller, .password)!;
};

/// New codes that stand in for the application at a login, shown this once, in place of the older ones.
#http.Route.{
    method = .post,
    path = "/api/second-factor/recovery",
    response = CodesMade,
    statuses = .{ .ok, .conflict },
}
#auth.Confirmed.{}
const factor_recovery_create := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    return codes_give(exchange, &caller, .factor)!;
};

const codes_give := fn(
    exchange: *mut Exchange,
    caller: *auth.Caller,
    kind: model.RecoveryKind,
) -> Result(http.Status, error.Error) {
    let id := caller_id(caller)!;
    let drawn := answers.while_live(
        accounts(),
        caller,
        fn[exchange, id, kind]() { factor.recovery_create(accounts(), .some(id), id, kind, exchange.memory) },
    )!;
    let .some(made) := drawn else {
        return answers.signed_out(exchange);
    };
    let .some(fresh) := made else {
        return exchange.problem(.conflict, "turn the second factor on first");
    };
    let codes := exchange.memory.push_uninitialized(String, fresh.count)!;
    for index in 0 .. fresh.count {
        codes[index] = fresh[index].reveal();
    }
    answers.secret_json(exchange, &CodesMade.{ codes })!;
    return .ok;
};

// Tokens, for a program that keeps no cookies.

pub const TokenRequest := struct {
    name: String;
    #secret
    password: String;
    /// Where the account has a second factor.
    #secret
    code: String = "";
    /// A puzzle of `/api/login/challenge` and its answer, where one was asked for.
    challenge: String = "";
    work: String = "";
};

pub const TokenOwes := struct {
    /// For `/api/token/code`, with the code that was mailed.
    #secret
    pending: String;
};

pub const TokenCodeRequest := struct {
    #secret
    pending: String;
    #secret
    code: String;
};

pub const TokenPair := struct {
    /// For `Authorization: Bearer`, good for minutes.
    #secret
    access: String;
    /// For `/api/token/refresh` alone, which gives another in its place. One used twice ends the session.
    #secret
    refresh: String;
    expires: time.Instant;
};

#http.Route.{
    method = .post,
    path = "/api/token",
    request = TokenRequest,
    response = TokenPair,
    statuses = .{ .ok, .accepted, .unauthorized, .precondition_required, .too_many_requests, .service_unavailable },
}
#http.Anyone.{}
#http.Throttle.{ per_minute = 30 }
const token_create := fn(exchange: *mut Exchange, sent: TokenRequest) -> Result(http.Status, error.Error) {
    defer answers.hold(exchange);
    let step := step_of("token", "");
    let from := answers.from_of(exchange)!;
    let request := login.Request.{
        name = sent.name,
        password = password.Typed.(sent.password),
        from,
        has_worked = has_worked(exchange, sent.challenge, sent.work, from.counted(), sent.name)!,
    };
    let mut answer := login.with_password(accounts(), request, exchange.memory)!;
    if let .second_factor(pending) := answer and sent.code.count > 0 {
        let typed := factor.Typed.(sent.code);
        answer = login.with_code(accounts(), pending.reveal(), typed, from, exchange.memory)!;
    }
    switch answer {
        case .opened(opened): {
            return token_give(exchange, &opened)!;
        };
        case .mailed_code(pending): {
            answers.secret_json(exchange, &TokenOwes.{ pending = pending.reveal() })!;
            return .accepted;
        };
        // The password was right, and only whoever has it reads this.
        case .second_factor(_): {
            return answers.refuse(
                exchange,
                step,
                .precondition_required,
                "send a code of your second factor along",
                "the second factor is missing",
            )!;
        };
        case .work_needed(_), .wait(_), .busy, .refused: {
            return login_answer(exchange, step, answer)!;
        };
    }
};

/// Finishes `/api/token` with the code that went to the owner's address.
#http.Route.{
    method = .post,
    path = "/api/token/code",
    request = TokenCodeRequest,
    response = TokenPair,
    statuses = .{ .ok, .unauthorized, .too_many_requests },
}
#http.Anyone.{}
#http.Throttle.{ per_minute = 30 }
const token_code := fn(exchange: *mut Exchange, sent: TokenCodeRequest) -> Result(http.Status, error.Error) {
    defer answers.hold(exchange);
    let from := answers.from_of(exchange)!;
    let typed := factor.Typed.(sent.code);
    let answer := login.with_code(accounts(), sent.pending, typed, from, exchange.memory)!;
    if let .opened(opened) := answer {
        return token_give(exchange, &opened)!;
    }
    return login_answer(exchange, step_of("token", ""), answer)!;
};

const token_give := fn(exchange: *mut Exchange, opened: *session.Opened) -> Result(http.Status, error.Error) {
    let access := session.access_create(accounts(), &opened.caller, exchange.memory)!;
    let pair := TokenPair.{
        access = access.reveal(),
        refresh = opened.token.reveal(),
        expires = exchange.now + session.ACCESS_LIFE,
    };
    answers.secret_json(exchange, &pair)!;
    return .ok;
};

pub const RefreshRequest := struct {
    #secret
    refresh: String;
};

#http.Route.{
    method = .post,
    path = "/api/token/refresh",
    request = RefreshRequest,
    response = TokenPair,
    statuses = .{ .ok, .unauthorized },
}
#http.Anyone.{}
#http.Throttle.{ per_minute = 60 }
const token_refresh := fn(exchange: *mut Exchange, sent: RefreshRequest) -> Result(http.Status, error.Error) {
    let .some(opened) := session.rotate(accounts(), sent.refresh, exchange.memory)! else {
        return answers.refuse(exchange, step_of("token", ""), .unauthorized, "sign in again", "no live session")!;
    };
    return token_give(exchange, &opened)!;
};

/// Ends the session a refresh token belongs to. 204 whether it was one or not.
#http.Route.{ method = .post, path = "/api/token/revoke", request = RefreshRequest, statuses = .{ .no_content } }
#http.Anyone.{}
#http.Throttle.{ per_minute = 60 }
const token_revoke := fn(_: *mut Exchange, sent: RefreshRequest) -> Result(http.Status, error.Error) {
    session.end_by_token(accounts(), sent.refresh)!;
    return .no_content;
};

// The account itself.

const RECORDS_SHOWN_MAX: u64 = 100;

/// What was done to the account, the latest first.
#http.Route.{ method = .get, path = "/api/records", response = Slice(*account.RecordExport), statuses = .{ .ok } }
#auth.SignedIn.{}
const records_show := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    let id := caller_id(&caller)!;
    let shown := account.records_own(accounts(), id, RECORDS_SHOWN_MAX, exchange.memory)!;
    answers.secret_json(exchange, &shown)!;
    return .ok;
};

/// Everything stored about the caller.
#http.Route.{ method = .get, path = "/api/account", response = account.Export, statuses = .{ .ok, .not_found } }
#auth.Confirmed.{}
const account_export := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    let .some(everything) := account.export(accounts(), caller_id(&caller)!, exchange.memory)! else {
        return exchange.problem(.not_found, "the account is gone");
    };
    answers.secret_json(exchange, &everything)!;
    return .ok;
};

/// Deletes the caller's account with all that belongs to it. What was done to it stays on record, without a name.
#http.Route.{ method = .delete, path = "/api/account", statuses = .{ .no_content } }
#auth.Confirmed.{}
const account_delete := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    let id := caller_id(&caller)!;
    let done := answers.while_live(accounts(), &caller, fn[id]() { account.delete(accounts(), .some(id), id) })!;
    if done is .none {
        return answers.signed_out(exchange);
    }
    answers.cookie_drop(exchange, auth.SESSION_COOKIE)!;
    return .no_content;
};

// Invites.

pub const InviteRequest := struct {
    note: String = "";
};

pub const InviteMade := struct {
    #secret
    code: String;
};

pub const InviteShown := struct {
    id: s64;
    note: String;
    expires: time.Instant;
    used: ?time.Instant;
};

/// A code that makes one account, shown this once.
#http.Route.{
    method = .post,
    path = "/api/invites",
    request = InviteRequest,
    response = InviteMade,
    statuses = .{ .created, .conflict },
}
#auth.Confirmed.{}
const invite_create := fn(
    exchange: *mut Exchange,
    caller: auth.Caller,
    sent: InviteRequest,
) -> Result(http.Status, error.Error) {
    let maker := caller_id(&caller)!;
    let done := answers.while_live(
        accounts(),
        &caller,
        fn[exchange, maker, sent]() {
            account.invite_create(accounts(), .some(maker), .{ note = sent.note }, exchange.memory)
        },
    )!;
    let .some(made) := done else {
        return answers.signed_out(exchange);
    };
    let .some(code) := made else {
        return exchange.problem(.conflict, "you have too many open invites");
    };
    answers.secret_json(exchange, &InviteMade.{ code = code.reveal() })!;
    return .created;
};

#http.Route.{ method = .get, path = "/api/invites", response = Slice(*InviteShown), statuses = .{ .ok } }
#auth.SignedIn.{}
const invites_show := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    let rows := account.invites(accounts(), caller_id(&caller)!, exchange.memory)!;
    let shown := exchange.memory.push_uninitialized(InviteShown, rows.count)!;
    for index in 0 .. rows.count {
        let row := &rows[index];
        shown[index] = .{ id = s64.(row.id), note = row.note, expires = row.expires, used = row.used };
    }
    answers.secret_json(exchange, &shown)!;
    return .ok;
};

#http.Route.{ method = .delete, path = "/api/invites/{id}", statuses = .{ .no_content, .not_found } }
#auth.Confirmed.{}
const invite_withdraw := fn(exchange: *mut Exchange, caller: auth.Caller, id: s64) -> Result(http.Status, error.Error) {
    let maker := caller_id(&caller)!;
    let done := answers.while_live(
        accounts(),
        &caller,
        fn[maker, id]() { account.invite_withdraw(accounts(), maker, orm.Id(model.Invite).(id)) },
    )!;
    let .some(was_open) := done else {
        return answers.signed_out(exchange);
    };
    if not was_open {
        return exchange.problem(.not_found, "you have no such open invite");
    }
    return .no_content;
};
