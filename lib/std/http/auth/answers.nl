//! What the routes of `std/http/auth` share: the cookies, who a request comes from, and how a form is answered.
scope answers;

const account := scope "std/accounts/account";
const arena := scope "std/arena";
const auth := scope "std/http/auth/signed_in";
const callers := scope "std/accounts/caller";
const encoding := scope "std/crypto/encoding";
const error := scope "std/error";
const http := scope "std/http";
const iter := scope "std/iter";
const log := scope "std/log";
const login := scope "std/accounts/login";
const math := scope "std/math";
const people := scope "std/accounts/base";
const secrets := scope "std/crypto/secret";
const session := scope "std/accounts/session";
const text := scope "std/text";
const time := scope "std/time";

/// An answer that depends on a secret leaves at a whole multiple of this after its request came, and up to `PAD_JITTER`
/// later, `hold`. That hides a difference of a few milliseconds on a server with little to do. On a busy one the times
/// are spread, and whoever asks thousands of times finds the difference in their mean. So what is behind such an answer
/// does the same work whatever is true, and where it cannot, as with a forgotten password, it answers before it looks.
pub const PAD: time.Duration = time.milliseconds(200);
pub const PAD_JITTER: time.Duration = time.milliseconds(15);

/// Holds the answer back to the next multiple of `PAD`. It looks at the time that has gone by, so a handler says
/// `defer answers.hold(exchange);` first of all, and it counts for each way out. No worker waits meanwhile.
pub const hold := fn(exchange: *mut http.Exchange) {
    let steps := exchange.elapsed().nanoseconds() / PAD.nanoseconds() + 1;
    exchange.pad(time.nanoseconds(steps * PAD.nanoseconds()), PAD_JITTER);
};

pub const FRESH := auth.FRESH;

pub const PENDING_COOKIE := "__Host-login";
const DEVICE_COOKIE := "__Host-device";
const DEVICE_BYTES: u64 = 16;
const DEVICE_LIFE: time.Duration = time.hours(400 * 24);
const LANDING_BYTES_MAX: u64 = 255;

/// The cookie `name` with a value of this program's own making. Out of reach of scripts, only over TLS, only for this
/// host, and never sent along by another site.
pub const cookie := fn(name: String, value: String, life: time.Duration) -> Result(http.Cookie, error.Error) {
    return http.Cookie.{ name, value = http.cookie_value(value)!, age_max = .some(life) };
};

pub const cookie_drop := fn(exchange: *mut http.Exchange, name: String) -> Result(void, error.Error) {
    exchange.response.cookie_clear(.{ name, value = http.cookie_value("")! })!;
};

/// Who signs in, as far as a request tells. A browser without a device id gets one, which opens nothing: it only makes
/// the next login from there an expected one. `carried` is the id where the cookie could not come along.
/// Behind a trusted proxy that names no client everybody counts as one address, so one of them can use up the logins of
/// all: have the proxy send `X-Forwarded-For`.
pub const from_of := fn(exchange: *mut http.Exchange, carried: ?Slice(*u8) = .none) -> Result(login.From, error.Error) {
    let memory := exchange.memory;
    let mut from := login.From.{ agent = exchange.request.header("user-agent").or("") };
    if let .some(client) := exchange.client {
        from.address = arena.print(memory, f"{client}")!;
        from.source = arena.print(memory, f"{client.customer()}")!;
        // A proxy that names nobody stands for everybody behind it, so its network is known of no account.
        if not exchange.is_client_proxy {
            from.network = arena.print(memory, f"{http.host_network(client)}")!;
        }
    }
    if carried is .some(_) {
        from.device = carried;
        return from;
    }
    if let .value(.some(kept)) := exchange.request.cookie(DEVICE_COOKIE) {
        if let .value(device) := encoding.base64url_decode(kept.reveal(), memory) and device.count == DEVICE_BYTES {
            from.device = .some(device);
            return from;
        }
    }
    let drawn := memory.push_uninitialized(u8, DEVICE_BYTES)!;
    secrets.entropy_fill(drawn)!;
    exchange.response.cookie_set(cookie(DEVICE_COOKIE, encoding.base64url_encode(drawn, memory)!, DEVICE_LIFE)!)!;
    from.device = .some(drawn);
    return from;
};

/// What a client is told of its session.
pub const SessionGiven := struct {
    account: s64;
    session: s64;
    proof: callers.Proof;
    has_second_factor: b8;
    proven: time.Instant;
    expires: time.Instant;
};

pub const signed_of := fn(caller: *auth.Caller) -> SessionGiven {
    let facts := caller.facts();
    return .{
        account = if let .some(id) := facts.account { s64.(id) } else { 0 },
        session = if let .some(id) := facts.session { s64.(id) } else { 0 },
        proof = facts.proof,
        has_second_factor = facts.has_second_factor(),
        proven = facts.proven,
        expires = facts.expires,
    };
};

/// Hands the browser its session. The cookie lives as long as a session may at most; that one unused ends sooner is the
/// table's to say.
pub const session_give := fn(
    exchange: *mut http.Exchange,
    opened: *session.Opened,
    longest: time.Duration,
) -> Result(void, error.Error) {
    exchange.response.cookie_set(cookie(auth.SESSION_COOKIE, opened.token.reveal(), longest)!)!;
    exchange.response.header_set("Cache-Control", "no-store")!;
    exchange.response.json(&signed_of(&opened.caller))!;
};

/// `session_give` for a new sign in. The session the browser carried ends when another takes its place, so one planted
/// there before is worth nothing.
pub const session_swap := fn(
    exchange: *mut http.Exchange,
    accounts: *people.Accounts,
    opened: *session.Opened,
) -> Result(void, error.Error) {
    if let .value(.some(before)) := exchange.request.cookie(auth.SESSION_COOKIE) {
        session.end_by_token(accounts, before.reveal())!;
    }
    session_give(exchange, opened, accounts.shared.options.session.longest)!;
    cookie_drop(exchange, PENDING_COOKIE)!;
};

/// Runs `change` in one transaction with a look at the session that asks. `.none` where that one ended while the
/// request was on its way, by a new password for one, and nothing was changed.
pub const while_live := fn(
    accounts: *people.Accounts,
    caller: *auth.Caller,
    $change: fn() -> Result($T, error.Error),
) -> Result(?T, error.Error) {
    let facts := caller.facts();
    let .some(id) := facts.account else {
        return .value(.none);
    };
    let .some(asking) := facts.session else {
        return .value(.none);
    };
    return accounts.connection.transaction(
        fn[accounts, id, asking, change]() -> Result(?T, error.Error) {
            if not session.is_live(accounts, id, asking)! {
                return .value(.none);
            }
            return .value(.some(change()!));
        },
    )!;
};

pub const signed_out := fn(exchange: *mut http.Exchange) -> http.Status {
    return exchange.problem(.unauthorized, "you were signed out meanwhile");
};

/// The caller's account. A token of another service's making may name none.
pub const account_of := fn(caller: *auth.Caller) -> Result(callers.AccountId, error.Error) {
    let .some(id) := caller.facts().account else {
        return .error(error.create(.account_missing, "the caller is known by a token that names no account"));
    };
    return id;
};

/// Answers with something shown this once.
pub const secret_json := fn(exchange: *mut http.Exchange, value: *$T) -> Result(void, error.Error) {
    exchange.response.header_set("Cache-Control", "no-store")!;
    exchange.response.json(value, .write)!;
};

/// Where a browser's form goes on: `landing` as the form names it, `otherwise` as the program does.
pub const Step := struct {
    /// What the page finds as `?account=`.
    name: String;
    landing: String;
    otherwise: String;
};

/// The answer to a client that reads statuses is `status`. A browser that sent a form is taken to a page of this site,
/// which finds `?account=<step>&status=<code>` and the names of the wrong fields, never what was typed. One it should
/// send again later, and a failure of ours, stay what they are.
pub const settle := fn(
    exchange: *mut http.Exchange,
    step: Step,
    status: http.Status,
) -> Result(http.Status, error.Error) {
    let is_form := exchange.request.media_type.or(.other) == .form;
    if not is_form or status.code() >= 500 or status == .too_many_requests {
        return status;
    }
    let is_usable := step.landing.count > 0 and step.landing.count <= LANDING_BYTES_MAX and
        http.path_is_local(step.landing) and not text.contains(step.landing, "#");
    let path := if is_usable { step.landing } else { step.otherwise };
    let first := if text.contains(path, "?") { "&" } else { "?" };
    let mut names := text.Buffer.create(exchange.memory);
    for (index, field) in exchange.fields |> iter.enumerate() {
        names.write(if index == 0 { "&fields=" } else { "," })!;
        names.write(field.field)!;
    }
    let target := f"{path}{first}account={step.name}&status={status.code()}{names.view()}";
    return exchange.redirect(arena.print(exchange.memory, target)!);
};

/// Refuses with `detail`, which the client reads, and logs `reason`, which it does not.
pub const refuse := fn(
    exchange: *mut http.Exchange,
    step: Step,
    status: http.Status,
    detail: String,
    reason: String,
) -> Result(http.Status, error.Error) {
    log.count("http.auth.answered_no", 1);
    log.info("an account route refused", .{ request = exchange.id, step = step.name, status, reason });
    return settle(exchange, step, exchange.problem(status, detail))!;
};

/// 429, and when to come back.
pub const wait := fn(exchange: *mut http.Exchange, left: time.Duration) -> Result(http.Status, error.Error) {
    let seconds := math.max(left.nanoseconds() / 1000000000 + 1, 1);
    let status := exchange.problem(.too_many_requests, "too many attempts, try again later");
    exchange.response.header_set("Retry-After", arena.print(exchange.memory, f"{seconds}")!)!;
    return status;
};

pub const busy := fn(exchange: *mut http.Exchange) -> Result(http.Status, error.Error) {
    let status := exchange.problem(.service_unavailable, "too much to do at this moment, try again");
    exchange.response.header_set("Retry-After", "1")!;
    return status;
};

/// What a person who wants an account or a password is told, with the field to mend.
pub const account_refused := fn(
    exchange: *mut http.Exchange,
    step: Step,
    why: account.Refusal,
) -> Result(http.Status, error.Error) {
    let status := switch why {
        case .closed: {
            return refuse(exchange, step, .forbidden, "no accounts are made here", "registration is closed")!;
        };
        case .busy: {
            return busy(exchange)!;
        };
        case .name_taken: {
            exchange.field_note("name", "someone has this name");
            exchange.problem(.conflict, "someone has this name")
        };
        case .name_malformed: {
            exchange.invalid("name", "1 to 63 letters, digits, dots, dashes and underscores")
        };
        case .name_reserved: { exchange.invalid("name", "this name is kept for the service") };
        case .password_too_short: { exchange.invalid("password", "at least 12 characters") };
        case .password_too_long: { exchange.invalid("password", "at most 1024 bytes") };
        case .password_common: { exchange.invalid("password", "this password is on lists of common ones") };
        case .invite_refused: { exchange.invalid("invite", "this invite is unknown, used or too old") };
    };
    return settle(exchange, step, status)!;
};
