//! "Sign in with" on routes: the way to a provider and back, and the identities linked to an account.
//!
//! ```nya
//! const provider_routes := scope "std/http/auth/provider_routes"(.{
//!     accounts = this_thread_accounts,
//!     providers = .{ .{ name = "steam", state = meta.any(&steam), begin = steam_begin, finish = steam_finish } },
//! });
//! ```
//!
//! A provider is two functions, so this knows no protocol. What every protocol needs is done here: the `state` that
//! ties the way back to the browser that left, the sealed cookie, that each trip counts once, and that one provider's
//! answer is never handed to another: each has a way back of its own, `/api/providers/<name>/callback`, which `begin`
//! names as the redirect.
scope provider_routes(
    /// The accounts opened by the calling thread.
    accounts: fn() -> *people.Accounts,
    /// At most `PROVIDERS_MAX`, each with a name of its own.
    providers: Slice(*Provider),
    /// Where a person lands who comes back, a path of this site.
    landing: String = "/",
) requires url.parse_target(landing) is .value(_);

const answers := scope "std/http/auth/answers";
const arena := scope "std/arena";
const auth := scope "std/http/auth/signed_in";
const callers := scope "std/accounts/caller";
const encoding := scope "std/crypto/encoding";
const error := scope "std/error";
const html := scope "std/html";
const http := scope "std/http";
const identity := scope "std/accounts/identity";
const iter := scope "std/iter";
const log := scope "std/log";
const login := scope "std/accounts/login";
const meta := scope "std/meta";
const people := scope "std/accounts/base";
const seal := scope "std/crypto/seal";
const secrets := scope "std/crypto/secret";
const session := scope "std/accounts/session";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const time := scope "std/time";
const url := scope "std/url";

const Exchange := http.Exchange;

pub const PROVIDERS_MAX: u64 = 8;
/// What fits a sealed cookie of 300 bytes beside the names, the numbers and the device: a nonce and a PKCE verifier do.
const PENDING_BYTES_MAX: u64 = 109;
const ANSWER_BYTES_MAX: u64 = 2048;
/// For someone who types a password and a second factor over there.
const TRIP_LIFE: time.Duration = time.minutes(10);
const TRIP_LABEL := "accounts-provider";
const TRIP_COOKIE := "__Host-provider";
const STATE_BYTES: u64 = 32;

/// Compile time: what is wrong with `providers`, empty for nothing.
const PROBLEM: String = problem_of(providers);

const problem_of := fn($known: Slice(*Provider)) -> String {
    if known.count > PROVIDERS_MAX {
        return "more providers than `PROVIDERS_MAX`";
    }
    for (index, provider) in known |> iter.enumerate() {
        let claim := identity.Claim.{ provider = provider.name, subject = "1" };
        if not claim.is_valid() {
            return "a provider's name is up to 39 lower case letters, digits, `.`, `-` and `_`";
        }
        for other in known[..index] {
            if other.name == provider.name {
                return "two providers have one name";
            }
        }
    }
    return "";
};

pub const Provider := struct {
    /// Stands in the path and in the identity's row, so it never changes.
    name: String;
    /// The `iss` that the provider sends back with every answer, RFC 9207. Set it for each one that does: an answer
    /// without it, or with another, is refused then.
    issuer: ?String = .none;
    state: meta.Any;
    begin: fn(state: meta.Any, trip: String, memory: *mut arena.Arena) -> Result(Begun, error.Error);
    /// Redeems what the provider sent back. `.none` is its "no". An error says that it could not be asked, which is a
    /// 502.
    finish: fn(state: meta.Any, returned: *Returned, memory: *mut arena.Arena) -> Result(?String, error.Error);
};

pub const Begun := struct {
    /// Where to send the browser. It holds `trip` as the protocol's `state`.
    url: String;
    /// What `finish` needs again, a nonce or a PKCE verifier. It travels sealed in the browser's cookie, and at most
    /// `PENDING_BYTES_MAX` of it.
    #secret
    pending: String = "";
};

/// What came back, its `state` already compared. `finish` gives the provider's own unchanging id for the person.
pub const Returned := struct {
    #secret
    code: String;
    #secret
    pending: String;
    request: *http.Request;
};

pub const ROUTES := meta.tagged_in(meta.module(), http.Route);
pub const ROUTER := router_of();

const router_of := fn() -> http.Router
requires meta.require(PROBLEM == "", PROBLEM)
{
    return http.router("account providers", ROUTES);
};

const provider_find := fn(name: String) -> ?*Provider {
    for provider in providers {
        if provider.name == name {
            return .some(provider);
        }
    }
    return .none;
};

pub const Leaving := struct {
    #secret
    url: String;
};

/// Whose session a trip began in.
const Asking := struct {
    account: callers.AccountId;
    session: callers.SessionId;
};

/// Begins a trip and says where it leads. The strict cookies stay behind on the way back, so what they say goes along
/// sealed: the device, and the session, `asking`, that wants a link or that a sign in replaces.
const leave := fn(
    exchange: *mut Exchange,
    name: String,
    is_link: b8,
    asking: ?Asking,
) -> Result(http.Status, error.Error) {
    let memory := exchange.memory;
    let .some(provider) := provider_find(name) else {
        return exchange.problem(.not_found, "there is no such provider");
    };
    let mut drawn: secrets.Scratch(STATE_BYTES) = .{};
    defer secrets.wipe(drawn.bytes[..]);
    secrets.entropy_fill(drawn.bytes[..])!;
    let trip := encoding.base64url_encode(drawn.bytes[..], memory)!;
    let begun := provider.begin(provider.state, trip, memory)!;
    if begun.pending.count > PENDING_BYTES_MAX {
        return .error(error.create(.pending_too_long, "a provider keeps more for its trip than the cookie takes"));
    }
    let pending := encoding.base64url_encode(begun.pending.bytes(), memory)!;
    let seal_secrets := &accounts().shared.options.secrets;
    let aim := if is_link { "link" } else { "sign" };
    let owner := if let .some(known) := asking { f"{s64.(known.account)}:{s64.(known.session)}" } else { "-" };
    let from := answers.from_of(exchange)!;
    let device := encoding.base64url_encode(from.device.or(.{}), memory)!;
    let content := f"{provider.name} {trip} {aim} {owner} {device} {pending}";
    let sealed := seal.token_seal(seal_secrets, TRIP_LABEL, content, TRIP_LIFE, exchange.now, memory)!;
    let mut kept := answers.cookie(TRIP_COOKIE, sealed, TRIP_LIFE)!;
    // The one cookie another site's link brings along: the way back is such a link.
    kept.same_site = .lax;
    exchange.response.cookie_set(kept)!;
    if exchange.request.accepts_html() {
        exchange.response.header_set("Referrer-Policy", "no-referrer")!;
        exchange.response.header_set("Location", begun.url)!;
        return .see_other;
    }
    answers.secret_json(exchange, &Leaving.{ url = begun.url })!;
    return .ok;
};

/// Sends the browser to a provider to sign in.
#http.Route.{
    method = .get,
    path = "/api/providers/{provider}/start",
    response = Leaving,
    statuses = .{ .ok, .see_other, .not_found },
}
#http.Anyone.{}
#http.Throttle.{ per_minute = 20 }
const start := fn(exchange: *mut Exchange, provider: String) -> Result(http.Status, error.Error) {
    let mut before: ?Asking = .none;
    if let .value(.some(held)) := exchange.request.cookie(auth.SESSION_COOKIE) {
        if let .some((owner, own)) := session.id_by_token(accounts(), held.reveal(), exchange.memory)! {
            before = .some(.{ account = owner, session = own });
        }
    }
    return leave(exchange, provider, false, before)!;
};

/// Sends the browser there to link what it finds to the caller's account.
#http.Route.{
    method = .post,
    path = "/api/providers/{provider}/link",
    response = Leaving,
    statuses = .{ .ok, .see_other, .not_found },
}
#auth.Confirmed.{}
const link := fn(exchange: *mut Exchange, caller: auth.Caller, provider: String) -> Result(http.Status, error.Error) {
    let owner := answers.account_of(&caller)!;
    let .some(own) := caller.facts().session else {
        return answers.signed_out(exchange);
    };
    return leave(exchange, provider, true, .some(.{ account = owner, session = own }))!;
};

const Trip := struct {
    provider: *Provider;
    is_link: b8;
    asking: ?Asking;
    device: Slice(*u8);
    /// The provider's own words, UTF-8. `callback` wipes them.
    pending: secrets.Opened;
};

/// The trip this browser is on, once. `.none` for none, for one that was used, for another's `state`, and for an answer
/// that did not come from the provider `came_by` the browser was sent to.
const trip_take := fn(exchange: *mut Exchange, came_by: String) -> Result(?Trip, error.Error) {
    let memory := exchange.memory;
    let .value(.some(held)) := exchange.request.cookie(TRIP_COOKIE) else {
        return .value(.none);
    };
    answers.cookie_drop(exchange, TRIP_COOKIE)!;
    let seal_secrets := &accounts().shared.options.secrets;
    let content := switch seal.token_open(seal_secrets, TRIP_LABEL, held.reveal(), exchange.now, memory) {
        case .value(opened): { opened };
        case .error(.refused), .error(.expired): {
            return .value(.none);
        };
        case .error(.out_of_memory): {
            return .error(error.create(.out_of_memory, "no memory is left"));
        };
    };
    defer content.wipe();
    let (name, after_name) := text.cut(text.from_utf8(content.reveal())!, ' ').or(("", ""));
    let (trip, after_trip) := text.cut(after_name, ' ').or(("", ""));
    let (aim, after_aim) := text.cut(after_trip, ' ').or(("", ""));
    let (owner, after_owner) := text.cut(after_aim, ' ').or(("", ""));
    let (device, pending) := text.cut(after_owner, ' ').or(("", ""));
    let .value(.some(state)) := exchange.request.query(memory, "state") else {
        return .value(.none);
    };
    if not secrets.equal(state.bytes(), trip.bytes()) {
        log.warn("a provider's answer came to another browser than left", .{ provider = name });
        return .value(.none);
    }
    if name != came_by {
        log.warn("a provider's answer came by another's way back", .{ provider = name, came_by });
        return .value(.none);
    }
    if not people.spend(accounts(), held.reveal(), exchange.now + TRIP_LIFE)! {
        return .value(.none);
    }
    let .some(provider) := provider_find(name) else {
        return .value(.none);
    };
    if let .some(issuer) := provider.issuer {
        let is_same := if let .value(.some(sent)) := exchange.request.query(memory, "iss") {
            sent == issuer
        } else {
            false
        };
        if not is_same {
            log.warn("a provider's answer names another issuer or none", .{ provider = name });
            return .value(.none);
        }
    }
    let mut asking: ?Asking = .none;
    if let .some((account_text, session_text)) := text.cut(owner, ':') {
        asking = .some(
            .{
                account = callers.AccountId.(s64.parse(account_text)!),
                session = callers.SessionId.(s64.parse(session_text)!),
            },
        );
    }
    let kept := secrets.Opened.{ bytes = encoding.base64url_decode(pending, memory)! };
    return .value(
        .some(
            .{
                provider,
                is_link = aim == "link",
                asking,
                device = encoding.base64url_decode(device, memory)!,
                pending = kept,
            },
        ),
    );
};

/// The way back. It ends on a page of this site and not in a redirect: a browser holds the strict session cookie back
/// on a redirect that another site began.
#http.Route.{ method = .get, path = "/api/providers/{provider}/callback", statuses = .{ .ok, .bad_gateway } }
#http.Anyone.{}
#http.Throttle.{ per_minute = 20 }
const callback := fn(exchange: *mut Exchange, provider: String) -> Result(http.Status, error.Error) {
    let memory := exchange.memory;
    let .some(trip) := trip_take(exchange, provider)! else {
        return arrive(exchange, .unauthorized)!;
    };
    defer trip.pending.wipe();
    let .value(.some(code)) := exchange.request.query(memory, "code") else {
        log.info("a provider sent nobody", .{ provider = trip.provider.name });
        return arrive(exchange, .unauthorized)!;
    };
    if code.count > ANSWER_BYTES_MAX {
        return arrive(exchange, .unauthorized)!;
    }
    let returned := Returned.{ code, pending = text.from_utf8(trip.pending.reveal())!, request = exchange.request };
    let answered := @trace("accounts.provider.finish") {
        trip.provider.finish(trip.provider.state, &returned, memory)
    };
    let found := switch answered {
        case .value(found): { found };
        case .error(failure): {
            log.warn("a provider could not be asked", .{ provider = trip.provider.name, failure });
            return exchange.problem(.bad_gateway, "the other service did not answer, try again");
        };
    };
    let .some(subject) := found else {
        log.info("a provider refused", .{ provider = trip.provider.name });
        return arrive(exchange, .unauthorized)!;
    };
    let claim := identity.Claim.{ provider = trip.provider.name, subject };
    if trip.is_link {
        return arrive(exchange, link_finish(exchange, &trip, claim)!)!;
    }
    return arrive(exchange, sign_in_finish(exchange, &trip, claim)!)!;
};

const link_finish := fn(
    exchange: *mut Exchange,
    trip: *Trip,
    claim: identity.Claim,
) -> Result(http.Status, error.Error) {
    let .some(who) := trip.asking else {
        return .unauthorized;
    };
    let id := who.account;
    let asking := who.session;
    // The session cookie does not come along here, so what the trip remembers has to be live still, in the transaction
    // that links.
    let linked := accounts().connection.transaction(
        fn[exchange, id, asking, claim]() -> Result(?identity.Linked, error.Error) {
            if not session.is_live(accounts(), id, asking)! {
                return .value(.none);
            }
            return .value(.some(identity.link(accounts(), id, claim, exchange.memory)!));
        },
    )!;
    let .some(done) := linked else {
        log.info("a link came back after its session ended", .{ account = s64.(id) });
        return .unauthorized;
    };
    return switch done {
        case .done: { .no_content };
        case .taken, .full: { .conflict };
        case .malformed: { .unauthorized };
    };
};

const sign_in_finish := fn(
    exchange: *mut Exchange,
    trip: *Trip,
    claim: identity.Claim,
) -> Result(http.Status, error.Error) {
    let from := answers.from_of(exchange, .some(trip.device))!;
    let answer := switch identity.sign_in(accounts(), claim, .none, from, exchange.memory)! {
        case .answer(made): { made };
        case .unknown: { return .forbidden; };
        case .account_refused(_), .claim_malformed: { return .unauthorized; };
    };
    switch answer {
        case .opened(opened): {
            // Its cookie did not come along, so `session_swap` cannot see it.
            if let .some(before) := trip.asking {
                _ = session.end(accounts(), .some(before.account), before.account, before.session)!;
            }
            answers.session_swap(exchange, accounts(), &opened)!;
            return .ok;
        };
        case .second_factor(pending): {
            exchange.response.cookie_set(
                answers.cookie(answers.PENDING_COOKIE, pending.reveal(), login.PENDING_LIFE)!,
            )!;
            return .accepted;
        };
        case .refused, .busy, .wait(_), .work_needed(_), .mailed_code(_): {
            return .unauthorized;
        };
    }
};

/// A page that goes on by itself, now as a visit of this site. Its URL held the code, so it tells nobody where from.
const arrive := fn(exchange: *mut Exchange, status: http.Status) -> Result(http.Status, error.Error) {
    let first := if text.contains(landing, "?") { "&" } else { "?" };
    let target := url.parse_target(f"{landing}{first}account=provider&status={status.code()}")!;
    exchange.response.header_set("Referrer-Policy", "no-referrer")!;
    exchange.response.header_set("Cache-Control", "no-store")!;
    exchange.response.html(
        html"<!doctype html>\n<meta charset=\"utf-8\">\n<meta http-equiv=\"refresh\" content=\"0; url={target}\">\n<title>Signing in</title>\n<p><a href=\"{target}\">Continue</a></p>\n",
    )!;
    return .ok;
};

// The caller's identities.

pub const IdentityShown := struct {
    provider: String;
    created: time.Instant;
};

/// Without the subjects, which are nobody's business here.
#http.Route.{ method = .get, path = "/api/identities", response = Slice(*IdentityShown), statuses = .{ .ok } }
#auth.SignedIn.{}
const identities_show := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    let rows := identity.list(accounts(), answers.account_of(&caller)!, exchange.memory)!;
    let shown := exchange.memory.push_uninitialized(IdentityShown, rows.count)!;
    for index in 0 .. rows.count {
        shown[index] = .{ provider = rows[index].provider, created = rows[index].created };
    }
    answers.secret_json(exchange, &shown)!;
    return .ok;
};

#http.Route.{
    method = .delete,
    path = "/api/identities/{provider}",
    statuses = .{ .no_content, .conflict, .not_found },
}
#auth.Confirmed.{}
const identity_remove := fn(
    exchange: *mut Exchange,
    caller: auth.Caller,
    provider: String,
) -> Result(http.Status, error.Error) {
    let owner := answers.account_of(&caller)!;
    let kept := caller.facts().session;
    let done := answers.while_live(
        accounts(),
        &caller,
        fn[owner, provider, kept]() { identity.unlink(accounts(), owner, provider, kept) },
    )!;
    let .some(unlinked) := done else {
        return answers.signed_out(exchange);
    };
    return switch unlinked {
        case .done: { .no_content };
        case .missing: { exchange.problem(.not_found, "you have no such identity") };
        case .last: { exchange.problem(.conflict, "it is the only way into your account") };
    };
};
