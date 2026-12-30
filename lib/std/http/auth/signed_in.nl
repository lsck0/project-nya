//! The requirement that a route is called by someone known, and the credentials a request carries.
scope signed_in;

const arena := scope "std/arena";
const callers := scope "std/accounts/caller";
const credentials := scope "std/accounts/credential";
const error := scope "std/error";
const http := scope "std/http";
const log := scope "std/log";
const meta := scope "std/meta";
const seal := scope "std/crypto/seal";
const time := scope "std/time";
const token := scope "std/accounts/token";

/// Who calls, which a handler takes.
pub const Caller := callers.Caller;

/// The cookie a session or a token travels in. A browser takes the name only over TLS, for this host alone.
pub const SESSION_COOKIE := "__Host-session";

/// How old a proof may be for what changes the ways into an account.
pub const FRESH: time.Duration = time.minutes(10);

/// What a request's credential came to.
pub const Verdict := union {
    caller: callers.Caller;
    /// The request carries none.
    absent;
    /// Why, for the log and never for the client. No part of the credential.
    refused: String;
};

/// Who checks a request's credential. It is shared by every worker, so `check` writes only through what synchronizes.
pub const Verifier := struct {
    state: meta.Any;
    /// An error is a check that could not be made, a database that is away, and lets nobody pass.
    check: fn(state: meta.Any, exchange: *mut http.Exchange) -> Result(Verdict, error.Error);
};

#context.Field.{ name = "auth" }
pub const ContextAuth := struct {
    /// Without one every route that takes a caller fails with a 500.
    verifier: ?Verifier = .none;
};

/// Gives a handler its `auth.Caller`, and answers 401 without a valid credential and 403 with one that is not enough.
///
/// ```nya
/// #http.Route.{ method = .delete, path = "/account", statuses = .{ .no_content } }
/// #auth.SignedIn.{ within = time.minutes(10) }
/// const account_delete := fn(exchange: *mut http.Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) { }
/// ```
pub const SignedIn := struct {
    /// What the credential has to be good for. `.none` goes by the method: whatever may change something needs
    /// `.write`. A route whose `POST` only reads says so with `.some(.{ .read })`.
    scopes: ?callers.Scopes = .none;
    /// Refuses a caller who gave no second factor.
    second_factor: b8 = false;
    /// Refuses a proof older than this, so a stolen session cannot do what only its owner may.
    within: ?time.Duration = .none;
};

pub const SignedIn.Given := callers.Caller;
pub const SignedIn.Takes := void;
pub const SignedIn.decides_caller: b8 = true;

pub const SignedIn.check := fn(needed: *SignedIn, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    if let .some(within) := needed.within and within <= time.seconds(0) {
        return meta.refused(target.span, "`within` lets no caller pass");
    }
    return .{};
};

pub const SignedIn.statuses := fn(needed: *SignedIn) -> Slice(*http.Status) {
    let is_plain := needed.scopes == .some(callers.Scopes.{}) and not needed.second_factor and needed.within is .none;
    return if is_plain { .{ .unauthorized } } else { .{ .unauthorized, .forbidden } };
};

/// What `credential_of` reads.
pub const SignedIn.credentials := fn(_: *SignedIn) -> Slice(*http.Credential) {
    return .{ .bearer, .cookie(SESSION_COOKIE) };
};

pub const SignedIn.meet := fn(
    needed: *SignedIn,
    exchange: *mut http.Exchange,
    _: void,
) -> Result(http.Met(callers.Caller), error.Error) {
    let .some(verifier) := context.auth.verifier else {
        return .error(error.create(.verifier_missing, "no `context.auth.verifier`: this route can know nobody"));
    };
    let caller := switch verifier.check(verifier.state, exchange)! {
        case .caller(known): { known };
        case .absent: {
            return refused(exchange, .unauthorized, "this route needs you signed in", "no credential");
        };
        case .refused(reason): {
            return refused(exchange, .unauthorized, "this route needs you signed in", reason);
        };
    };
    let facts := caller.facts();
    http.identify(exchange, facts.subject, facts.session.map(fn(session) s64.(session)));
    let scopes := needed.scopes.or(scopes_of(exchange.request.method));
    if not (scopes <= facts.scopes) {
        return refused(exchange, .forbidden, "your token is not good for this", "a scope is missing");
    }
    if needed.second_factor and not facts.has_second_factor() {
        return refused(exchange, .forbidden, "this needs a second factor", "no second factor");
    }
    if let .some(within) := needed.within and not is_fresh(facts.proven, exchange.now, within) {
        return refused(exchange, .forbidden, "confirm that it is you, then try again", "the proof is too old");
    }
    log.count("http.auth.met", 1);
    return .value(.given(caller));
};

const scopes_of := fn(method: http.Method) -> callers.Scopes {
    return if method.is_safe() { .{} } else { .{ .write } };
};

/// A proof from the future is none: the clock was set back, and by how much nobody knows.
const is_fresh := fn(proven: time.Instant, now: time.Instant, within: time.Duration) -> b8 {
    return proven <= now and now - proven <= within;
};

/// The one rule for a route that adds, changes or takes away a way into an account or a protection of it: a proof not
/// older than `within`, the second factor's own not older either where the account has one, and the session itself. An
/// access token never passes, since programs hand it around. It gives the `auth.Caller` as `SignedIn` does.
///
/// ```nya
/// #http.Route.{ method = .post, path = "/api/keys", statuses = .{ .created } }
/// #auth.Confirmed.{}
/// ```
pub const Confirmed := struct {
    scopes: callers.Scopes = .{ .write };
    within: time.Duration = FRESH;
    /// Refuses a caller whose account has no second factor at all, too.
    second_factor: b8 = false;
};

pub const Confirmed.Given := callers.Caller;
pub const Confirmed.Takes := void;
pub const Confirmed.decides_caller: b8 = true;

pub const Confirmed.check := fn(needed: *Confirmed, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    return SignedIn.{ within = .some(needed.within) }.check(target);
};

pub const Confirmed.statuses := fn(_: *Confirmed) -> Slice(*http.Status) {
    return .{ .unauthorized, .forbidden };
};

pub const Confirmed.meet := fn(
    needed: *Confirmed,
    exchange: *mut http.Exchange,
    _: void,
) -> Result(http.Met(callers.Caller), error.Error) {
    let known := SignedIn.{ scopes = .some(needed.scopes) };
    let caller := switch known.meet(exchange, .{})! {
        case .given(found): { found };
        case .answered(status): {
            return .value(.answered(status));
        };
        case .instead(_): { unreachable("a sign-in gives a caller or answers") };
    };
    if let .some((detail, reason)) := lack_of(&caller, exchange.now, needed.within, needed.second_factor) {
        return refused(exchange, .forbidden, detail, reason);
    }
    return .value(.given(caller));
};

/// What `caller` lacks for `Confirmed`, as the client reads it and as the log does, `.none` for nothing. For a route
/// that asks for it only at times.
pub const lack_of := fn(
    caller: *callers.Caller,
    now: time.Instant,
    within: time.Duration = FRESH,
    needs_factor: b8 = false,
) -> ?(String, String) {
    let facts := caller.facts();
    if facts.is_access or facts.session is .none {
        return .some(("sign in here to change this", "a token and not a session"));
    }
    if not is_fresh(facts.proven, now, within) {
        return .some(("confirm that it is you, then try again", "the proof is too old"));
    }
    if not (facts.is_factor_on or needs_factor) {
        return .none;
    }
    if let .some(at) := facts.factor_proven and is_fresh(at, now, within) {
        return .none;
    }
    return .some(
        ("confirm with your second factor, then try again", "the second factor's proof is too old or missing"),
    );
};

const refused := fn(
    exchange: *mut http.Exchange,
    status: http.Status,
    detail: String,
    reason: String,
) -> Result(http.Met(callers.Caller), error.Error) {
    log.count("http.auth.refused", 1);
    let challenge := if status == .unauthorized { "Bearer" } else { "" };
    return .value(http.refuse(exchange, status, detail, .{ reason, challenge }));
};

pub const Credential := union {
    absent;
    /// Two headers, two cookies, or a header of another scheme: what two servers would read differently.
    malformed;
    /// `Authorization: Bearer`, which a program sends on purpose.
    bearer: http.SecretText;
    /// The session cookie, which a browser sends by itself. What it may do stands on `SameSite` and on the server's
    /// refusal of writes from another site.
    cookie: http.SecretText;
};

const BEARER := "Bearer ";

/// The header first, since whoever sent one meant to. A request with both a header and a cookie goes by the header
/// alone.
pub const credential_of := fn(request: *http.Request) -> Credential {
    let .value(header) := request.headers.find_single("authorization") else {
        return .malformed;
    };
    if let .some(found) := header {
        return switch credentials.after(found.reveal(), BEARER) {
            case .some(sent): { .bearer(.{ text = sent }) };
            case .none: { .malformed };
        };
    }
    let .value(cookie) := request.cookie(SESSION_COOKIE) else {
        return .malformed;
    };
    return switch cookie {
        case .some(found): { .cookie(.{ text = found.reveal() }) };
        case .none: { .absent };
    };
};

/// A verifier of tokens alone: no account, no table. `secrets` and `memory` outlive the server: the signer that checks
/// every token, with the headers of both secrets made once, stands in `memory`.
pub const token_verifier := fn(
    secrets: *seal.Secrets,
    memory: *mut arena.Arena,
) -> Result(Verifier, arena.OutOfMemory) {
    let signer := memory.push(token.Signer)!;
    *signer = token.Signer.create(secrets, memory)!;
    return .{ state = meta.any(signer), check = token_check };
};

const token_check := fn(state: meta.Any, exchange: *mut http.Exchange) -> Result(Verdict, error.Error) {
    let .some(signer) := meta.cast(token.Signer, state) else {
        unreachable("`token_verifier` sets the state");
    };
    let sent := switch credential_of(exchange.request) {
        case .bearer(found), .cookie(found): { found };
        case .absent: {
            return .value(.absent);
        };
        case .malformed: {
            return .value(.refused("the credential is malformed"));
        };
    };
    return switch signer.caller(sent.reveal(), exchange.now, exchange.memory) {
        case .value(known): { .value(.caller(known)) };
        case .error(.expired): { .value(.refused("the token expired")) };
        case .error(.not_yet_valid): { .value(.refused("the token is not valid yet")) };
        case .error(.refused): { .value(.refused("the token's signature does not hold")) };
        case .error(.malformed): { .value(.refused("the token is malformed")) };
        case .error(.out_of_memory): { .error(.out_of_memory) };
    };
};
