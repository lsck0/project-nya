//! Passkeys on routes, with the browser's half of them.
//!
//! ```nya
//! const passkey_routes := scope "std/http/auth/passkeys"(.{ accounts = this_thread_accounts });
//!
//! pub const SITE := http.routers("site", .{ account_routes.ROUTER, passkey_routes.ROUTER });
//! ```
//!
//! A page loads `SCRIPT_URL` and marks a form `data-passkey="login"`, `"register"` or `"enrol"`. The script needs no
//! inline code, so a strict content policy holds. Nothing here asks for a name before a sign in: the authenticator says
//! whose passkey it is, so there is no answer that could tell who has an account.
scope passkeys(
    /// The accounts opened by the calling thread.
    accounts: fn() -> *people.Accounts,
);

const account := scope "std/accounts/account";
const answers := scope "std/http/auth/answers";
const auth := scope "std/http/auth/signed_in";
const callers := scope "std/accounts/caller";
const encoding := scope "std/crypto/encoding";
const error := scope "std/error";
const file := scope "std/file";
const http := scope "std/http";
const keys := scope "std/accounts/keys";
const meta := scope "std/meta";
const model := scope "std/accounts/model";
const orm := scope "std/orm";
const passkey := scope "std/accounts/passkey";
const people := scope "std/accounts/base";
const time := scope "std/time";
const .{ secret } := scope "std/text";

const Exchange := http.Exchange;

const WEB := http.static(
    "passkeys",
    .{ files = .{ .{ name = "passkey.js", bytes = file.embed("passkey.js") } }, prefix = "/static/accounts" },
);
/// Changes with the script, so a browser keeps it for good.
pub const SCRIPT_URL := WEB.url("passkey.js");

pub const ROUTES := meta.tagged_in(meta.module(), http.Route);
pub const ROUTER := http.routers("passkeys", .{ http.router("passkey", ROUTES), WEB.router });

const DRAFT_COOKIE := "__Host-passkey-draft";

/// What the script hands to `navigator.credentials`. Bytes are base64url.
pub const Ceremony := struct {
    challenge: String;
    party: String;
    /// The service, as the authenticator shows it.
    service: String;
    handle: String = "";
    name: String = "";
    algorithms: Slice(*s32) = .{};
    known: Slice(*String) = .{};
    /// Whether the service admits only some makers. A browser leaves the maker out unless it is asked for.
    wants_model: b8 = false;
};

const ceremony_give := fn(
    exchange: *mut Exchange,
    begun: *keys.Begun,
    name: String,
) -> Result(http.Status, error.Error) {
    let asked := switch begun {
        case .asked(asked): { asked };
        case .refused(why): {
            return begin_refused(exchange, *why);
        };
    };
    let options := &accounts().shared.options;
    let .some(party) := &options.party else {
        return begin_refused(exchange, .unsupported);
    };
    if asked.draft.count > 0 {
        let held := answers.cookie(DRAFT_COOKIE, asked.draft, passkey.CHALLENGE_LIFE)!;
        exchange.response.cookie_set(held)!;
    }
    let ceremony := Ceremony.{
        challenge = asked.challenge,
        party = party.id,
        service = options.issuer,
        handle = asked.handle,
        name,
        algorithms = ALGORITHMS[..],
        known = asked.known,
        wants_model = party.models.count > 0,
    };
    answers.secret_json(exchange, &ceremony)!;
    return .ok;
};

/// COSE's numbers for ES256 and EdDSA, the ones `std/accounts/passkey` reads.
const ALGORITHMS: s32[2] = .{ -7, -8 };

const begin_refused := fn(exchange: *mut Exchange, why: keys.BeginRefusal) -> http.Status {
    return switch why {
        case .unsupported: { exchange.problem(.not_found, "this service has no passkeys") };
        case .full: { exchange.problem(.too_many_requests, "too many passkeys, or too many asked for one just now") };
        case .closed: { exchange.problem(.forbidden, "no accounts are made here") };
        case .name_reserved: { exchange.invalid("name", "this name is kept for the service") };
        case .name_malformed: {
            exchange.invalid("name", "1 to 63 letters, digits, dots, dashes and underscores")
        };
    };
};

pub const Registration := struct {
    client_data: String;
    attestation: String;
    /// What its owner calls the passkey.
    name: String = "";
    #secret
    invite: String = "";
};

/// `.none` for what is no base64url, and the answer is then a refusal like any other.
const bytes_of := fn(exchange: *mut Exchange, field: String) -> Result(?Slice(*u8), error.Error) {
    return switch encoding.base64url_decode(field, exchange.memory) {
        case .value(bytes): { .value(.some(bytes)) };
        case .error(.malformed(_)): { .value(.none) };
        case .error(.out_of_memory): { .error(.out_of_memory) };
    };
};

const registration_of := fn(
    exchange: *mut Exchange,
    sent: *Registration,
) -> Result(?passkey.Registration, error.Error) {
    let .some(client_data) := bytes_of(exchange, sent.client_data)! else {
        return .value(.none);
    };
    let .some(attestation) := bytes_of(exchange, sent.attestation)! else {
        return .value(.none);
    };
    return .value(.some(.{ client_data, attestation }));
};

const refused := fn(exchange: *mut Exchange, status: http.Status = .unauthorized) -> Result(http.Status, error.Error) {
    let step := answers.Step.{ name = "passkey", landing = "", otherwise = "/" };
    return answers.refuse(exchange, step, status, "the passkey did not match", "see the passkey's own line")!;
};

// Enrolling, for whoever is signed in.

#http.Route.{
    method = .post,
    path = "/api/passkeys/enrol/begin",
    response = Ceremony,
    statuses = .{ .ok, .conflict, .forbidden, .not_found, .too_many_requests, .unprocessable_content },
}
#auth.Confirmed.{}
const enrol_begin := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    let id := caller_id(&caller)!;
    let .some(owner) := account.find(accounts(), id, exchange.memory)! else {
        return exchange.problem(.not_found, "the account is gone");
    };
    let begun := keys.enrol_begin(accounts(), id, exchange.memory)!;
    return ceremony_give(exchange, &begun, owner.name)!;
};

#http.Route.{
    method = .post,
    path = "/api/passkeys/enrol/finish",
    request = Registration,
    statuses = .{ .created, .unauthorized, .conflict, .too_many_requests },
}
#auth.Confirmed.{}
const enrol_finish := fn(
    exchange: *mut Exchange,
    caller: auth.Caller,
    sent: Registration,
) -> Result(http.Status, error.Error) {
    let .some(response) := registration_of(exchange, &sent)! else {
        return refused(exchange)!;
    };
    let id := caller_id(&caller)!;
    let done := answers.while_live(
        accounts(),
        &caller,
        fn[exchange, id, response, sent]() { keys.enrol(accounts(), id, response, sent.name, exchange.memory) },
    )!;
    let .some(enrolled) := done else {
        return answers.signed_out(exchange);
    };
    return switch enrolled {
        case .done(_): { .created };
        case .known: { exchange.problem(.conflict, "this passkey opens an account already") };
        case .full: { begin_refused(exchange, .full) };
        case .refused: { refused(exchange)! };
    };
};

// A new account with a passkey and no password.

pub const RegisterBegin := struct {
    name: String;
};

#http.Route.{
    method = .post,
    path = "/api/passkeys/register/begin",
    request = RegisterBegin,
    response = Ceremony,
    statuses = .{ .ok, .conflict, .forbidden, .not_found, .too_many_requests, .unprocessable_content },
}
#http.Anyone.{}
#http.Throttle.{ per_minute = 10 }
const register_begin := fn(exchange: *mut Exchange, wanted: RegisterBegin) -> Result(http.Status, error.Error) {
    let begun := keys.register_begin(accounts(), wanted.name, exchange.memory)!;
    return ceremony_give(exchange, &begun, wanted.name)!;
};

#http.Route.{
    method = .post,
    path = "/api/passkeys/register/finish",
    request = Registration,
    response = answers.SessionGiven,
    statuses = .{ .created, .unauthorized, .conflict, .forbidden, .service_unavailable, .unprocessable_content },
}
#http.Anyone.{}
#http.Throttle.{ per_minute = 10 }
const register_finish := fn(exchange: *mut Exchange, sent: Registration) -> Result(http.Status, error.Error) {
    let .value(.some(draft)) := exchange.request.cookie(DRAFT_COOKIE) else {
        return refused(exchange)!;
    };
    let .some(response) := registration_of(exchange, &sent)! else {
        return refused(exchange)!;
    };
    answers.cookie_drop(exchange, DRAFT_COOKIE)!;
    let invite := if sent.invite.count > 0 { .some(.{ text = sent.invite }) } else { .none };
    let from := answers.from_of(exchange)!;
    let step := answers.Step.{ name = "register", landing = "", otherwise = "/" };
    return switch keys.register(accounts(), draft.reveal(), response, invite, from, exchange.memory)! {
        case .account_refused(why): { answers.account_refused(exchange, step, why)! };
        case .refused: { refused(exchange)! };
        case .opened(opened): {
            answers.session_swap(exchange, accounts(), &opened)!;
            .created
        };
    };
};

// Signing in.

#http.Route.{
    method = .post,
    path = "/api/passkeys/login/begin",
    response = Ceremony,
    statuses = .{ .ok, .conflict, .forbidden, .not_found, .too_many_requests, .unprocessable_content },
}
#http.Anyone.{}
#http.Throttle.{ per_minute = 30 }
const login_begin := fn(exchange: *mut Exchange) -> Result(http.Status, error.Error) {
    let begun := keys.sign_in_begin(accounts(), exchange.memory)!;
    return ceremony_give(exchange, &begun, "")!;
};

pub const Assertion := struct {
    credential: String;
    handle: String;
    client_data: String;
    authenticator_data: String;
    signature: String;
};

const answer_of := fn(exchange: *mut Exchange, sent: *Assertion) -> Result(?keys.Answer, error.Error) {
    let .some(credential) := bytes_of(exchange, sent.credential)! else {
        return .value(.none);
    };
    let .some(handle) := bytes_of(exchange, sent.handle)! else {
        return .value(.none);
    };
    let .some(client_data) := bytes_of(exchange, sent.client_data)! else {
        return .value(.none);
    };
    let .some(authenticator_data) := bytes_of(exchange, sent.authenticator_data)! else {
        return .value(.none);
    };
    let .some(signature) := bytes_of(exchange, sent.signature)! else {
        return .value(.none);
    };
    return .value(.some(.{ credential, handle, assertion = .{ client_data, authenticator_data, signature } }));
};

#http.Route.{
    method = .post,
    path = "/api/passkeys/login/finish",
    request = Assertion,
    response = answers.SessionGiven,
    statuses = .{ .ok, .unauthorized },
}
#http.Anyone.{}
#http.Throttle.{ per_minute = 30 }
const login_finish := fn(exchange: *mut Exchange, sent: Assertion) -> Result(http.Status, error.Error) {
    defer answers.hold(exchange);
    let .some(answer) := answer_of(exchange, &sent)! else {
        return refused(exchange)!;
    };
    let from := answers.from_of(exchange)!;
    let .opened(opened) := keys.sign_in(accounts(), answer, from, exchange.memory)! else {
        return refused(exchange)!;
    };
    answers.session_swap(exchange, accounts(), &opened)!;
    return .ok;
};

/// `/api/session/prove` with a passkey, whose challenge `/api/passkeys/login/begin` gives. Wrong ones count against the
/// session and not the account, or an old one could keep the owner from proving anything.
#http.Route.{
    method = .post,
    path = "/api/passkeys/prove",
    request = Assertion,
    response = answers.SessionGiven,
    statuses = .{ .ok, .forbidden },
}
#auth.SignedIn.{}
const prove := fn(exchange: *mut Exchange, _: auth.Caller, sent: Assertion) -> Result(http.Status, error.Error) {
    defer answers.hold(exchange);
    let .cookie(held) := auth.credential_of(exchange.request) else {
        return refused(exchange, .forbidden)!;
    };
    let .some(answer) := answer_of(exchange, &sent)! else {
        return refused(exchange, .forbidden)!;
    };
    let .opened(opened) := keys.prove_again(accounts(), held.reveal(), answer, exchange.memory)! else {
        return refused(exchange, .forbidden)!;
    };
    answers.session_give(exchange, &opened, accounts().shared.options.session.longest)!;
    return .ok;
};

// The caller's passkeys.

pub const PasskeyShown := struct {
    id: s64;
    name: String;
    created: time.Instant;
    used: time.Instant;
};

#http.Route.{ method = .get, path = "/api/passkeys", response = Slice(*PasskeyShown), statuses = .{ .ok } }
#auth.SignedIn.{}
const passkeys_show := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    let rows := keys.list(accounts(), caller_id(&caller)!, exchange.memory)!;
    let shown := exchange.memory.push_uninitialized(PasskeyShown, rows.count)!;
    for index in 0 .. rows.count {
        let row := &rows[index];
        shown[index] = .{ id = s64.(row.id), name = row.name, created = row.created, used = row.used };
    }
    answers.secret_json(exchange, &shown)!;
    return .ok;
};

#http.Route.{ method = .delete, path = "/api/passkeys/{id}", statuses = .{ .no_content, .conflict, .not_found } }
#auth.Confirmed.{}
const passkey_remove := fn(exchange: *mut Exchange, caller: auth.Caller, id: s64) -> Result(http.Status, error.Error) {
    let owner := caller_id(&caller)!;
    let kept := caller.facts().session;
    let done := answers.while_live(
        accounts(),
        &caller,
        fn[owner, id, kept]() { keys.remove(accounts(), owner, orm.Id(model.Passkey).(id), kept) },
    )!;
    let .some(removed) := done else {
        return answers.signed_out(exchange);
    };
    return switch removed {
        case .done: { .no_content };
        case .missing: { exchange.problem(.not_found, "you have no such passkey") };
        case .last: { exchange.problem(.conflict, "it is the only way into your account") };
    };
};

const caller_id := fn(caller: *auth.Caller) -> Result(callers.AccountId, error.Error) {
    return answers.account_of(caller)!;
};
