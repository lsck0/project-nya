//! Requests to other servers. Every status is an answer, and only no answer is an error.
//!
//! ```nya
//! const client := scope "std/http/client";
//!
//! let answer := client.send(.{ url = "https://api.example.com/v1/scores", bearer = .some(token) }, memory)!;
//! let scores := answer.read(memory, Scores)!;
//! ```
//!
//! The defaults are for a URL that somebody else chose: it reaches public addresses alone, follows no redirect, takes
//! 30 seconds and 16 MiB at most, and a server that cannot prove its name is an error that nothing turns off. A call to
//! a service of one's own says `destination = .any`.
//!
//! Each call stands in `context.live` while it runs and is a span, `http.call`, with one `http.transfer` for each
//! request it sends; it logs its method, origin, status, tries, sizes and the time of each phase, and carries on the
//! trace of `context.tracing`. A URL's path and query, a header's value and a body stand in none of them.
scope client;

const arena := scope "std/arena";
const encoding := scope "std/encoding";
const error := scope "std/error";
const headers := scope "std/http/headers";
const io := scope "std/io";
const live := scope "std/live";
const log := scope "std/log";
const message := scope "std/http/message";
const meta := scope "std/meta";
const rate := scope "std/time/rate";
const request := scope "std/http/request";
const serde := scope "std/serde";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const time := scope "std/time";
const transport := scope "std/http/transport";
const url := scope "std/url";
const wire := scope "std/http/wire";

pub const TIMEOUT_DEFAULT: time.Duration = time.seconds(30);
pub const BODY_BYTES_MAX_DEFAULT: u64 = 16777216;

/// What a 429 without a number waits: sending again at once is what gets an address blocked.
const TOLD_WAIT_DEFAULT: time.Duration = time.seconds(1);

pub const Destination := transport.Destination;

/// `Authorization: Basic`, which hides nothing and so goes over TLS alone, unless `destination` is `.any`.
pub const Basic := struct {
    user: String;
    password: message.SecretText;
};

pub const Call := struct {
    method: message.Method = .get;
    /// Its query may hold a token, so it is logged as its origin alone. A user and password in it are refused.
    #secret
    url: String;
    /// In place of what the client would write by itself, `Accept` and `traceparent`. One that holds a credential under
    /// a name of its own is given as `.{ name = "x-shop-key", value = .secret(key) }` and stays with its origin.
    /// Such a one, and one whose name says it, `Cookie` or `X-Api-Key`, goes over TLS alone, unless `destination` is
    /// `.any`.
    headers: Slice(*headers.Header) = .{};
    /// `Authorization: Bearer`, over TLS alone, unless `destination` is `.any`.
    bearer: ?message.SecretText = .none;
    basic: ?Basic = .none;
    media_type: ?message.MediaType = .none;
    #secret
    body: Slice(*u8) = .{};
    /// For each try with all its redirects.
    timeout: time.Duration = TIMEOUT_DEFAULT;
    destination: Destination = .public;
    /// 0 hands a redirect back as the answer. Past any other number a further one is an error.
    redirects_max: u32 = 0;
    body_bytes_max: u64 = BODY_BYTES_MAX_DEFAULT;

    /// How many more tries a failure is worth that may pass by itself: 408, 425, 429, 5xx and no answer.
    retries: u32 = 0;
    /// Whether a POST or a PATCH is sent again when its answer was lost, though the server may have done it. For one
    /// that carries an idempotency key. A 429, and a server that was never reached, did nothing, so those are tried
    /// again whatever this says.
    retries_unsafe: b8 = false;
    backoff: rate.Backoff = .{};
    /// The budget it spends from. It waits for it before each try and learns from what the server says of it.
    limiter: ?*mut rate.Limiter = .none;
    /// Ends the call at once while the service is known to be down.
    breaker: ?*mut rate.Breaker = .none;
    /// What the two count by, the URL's host where it is empty. An API that limits each route has one for each.
    rate_key: String = "";

    /// PEM certificates to trust in place of the system's, for a service with an authority of its own.
    authority: ?String = .none;
};

pub const Answer := struct {
    status: message.Status;
    headers: headers.Headers;
    /// `.none` where the server did not say.
    media_type: ?message.MediaType;
    #secret
    body: Slice(*u8);
    /// Where it came from after the redirects.
    #secret
    url: String;
    /// Of the last request.
    timing: transport.Timing;
    tries: u32;
    redirects: u32;
};

pub const CallError := union {
    url_malformed: url.ParseError;
    /// The URL holds a user and a password, which `basic` is for.
    url_holds_credentials;
    /// `ws` and `wss` are the web socket client's.
    scheme_unsupported;
    header: headers.HeaderError;
    /// The user holds a `:`, or a secret header would go out without TLS to a public address.
    credentials_refused;
    /// The method takes no body.
    body_not_allowed;
    /// The limiter would have to wait longer than it does, with what is left.
    held_back: time.Duration;
    breaker_open;
    /// A redirect to a place this client does not go to: from `https` to `http`, with the body to another origin, or to
    /// a URL that is none.
    redirect_refused;
    /// Past `redirects_max`.
    too_many_redirects;
    unresolved;
    unreachable;
    timed_out;
    certificate_refused;
    certificates_missing;
    destination_refused;
    too_large;
    cut_short;
    malformed: wire.Refusal;
    unsupported;
    /// The program is replayed, and HTTP is not recorded yet.
    not_recorded;
    failed: transport.Failure;
    out_of_memory;
};

const WAITING: u64 = 0;
const SENDING: u64 = 1;
const PAUSING: u64 = 2;

const TRIES: u64 = 0;
const REDIRECTS: u64 = 1;
const STATUS: u64 = 2;
const SENT: u64 = 3;
const RECEIVED: u64 = 4;
const CALL: live.Kind = .{
    name = "http call",
    numbers = .{
        .{ name = "tries" },
        .{ name = "redirects" },
        .{ name = "last status" },
        .{ name = "body sent", unit = .bytes },
        .{ name = "body received", unit = .bytes },
    },
    states = .{ "waiting for its budget", "sending", "pausing before the next try" },
};

/// `https://example.com:8443`, the part of a URL that a log may show.
pub const Origin := struct {
    scheme: url.Scheme;
    host: String;
    host_kind: url.HostKind;
    port: u16;
};

pub const Origin.of := fn(target: url.Url) -> Origin {
    let parts := target.parts();
    let port := parts.port.or(if parts.scheme == .https or parts.scheme == .wss { 443 } else { 80 });
    return .{ scheme = parts.scheme, host = parts.host, host_kind = parts.host_kind, port };
};

const Origin.is_same := fn(left: *Origin, right: *Origin) -> b8 {
    return left.scheme == right.scheme
        and left.port == right.port
        and text.equal_ignore_ascii_case(left.host, right.host);
};

pub const Origin.format := fn(origin: *Origin, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(origin.scheme.name())!;
    out.write("://")!;
    out.write(if origin.host_kind == .ipv6 { f"[{origin.host}]" } else { origin.host })!;
    out.write(f":{origin.port}")!;
};

/// One request of a call, the first or one a redirect led to.
const Hop := struct {
    method: message.Method;
    target: url.Url;
    #secret
    target_text: String;
    headers: headers.Headers;
    #secret
    body: ?Slice(*u8);
};

/// Sends `call` and waits for its answer, which is in `memory`.
pub const send := fn(
    call: Call,
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Answer, CallError) {
    @trace("http.call") {
        let first := hop_create(&call, memory)!;
        let origin := Origin.of(first.target);
        let object := context.live.open(&CALL, f"{first.method.name()} {origin}", site);
        defer context.live.close(object);
        let started := context.clock.elapsed();
        let answer := tries_run(&call, &first, object, memory);
        let taken := context.clock.elapsed() - started;
        log.count("http.client.calls", 1);
        log.histogram("http.client.seconds", taken.seconds());
        switch &answer {
            case .value(found): {
                let timing := &found.timing;
                log.debug(
                    "http call answered",
                    .{
                        method = first.method.name(),
                        origin,
                        status = found.status,
                        tries = found.tries,
                        redirects = found.redirects,
                        sent = call.body.count,
                        received = found.body.count,
                        taken,
                        name_found = timing.name_found,
                        connected = timing.connected,
                        secured = timing.secured,
                        first_byte = timing.first_byte,
                    },
                );
            };
            case .error(failure): {
                log.count("http.client.failures", 1);
                log.warn(
                    "http call failed",
                    .{
                        method = first.method.name(),
                        origin,
                        reason = *failure,
                        taken,
                        file = site.file,
                        line = site.line,
                    },
                );
            };
        }
        return answer;
    }
};

pub const get := fn(
    source: String,
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Answer, CallError) {
    return send(.{ url = source }, memory, site);
};

/// Sends `value` as JSON. One that cannot be written is the program's own mistake and `serialize`. A `T` with a `#secret`
/// does not compile without a word on it, as `Response.json` has it: a login says `.write`.
pub const post := fn(
    source: String,
    value: *$T,
    memory: *mut arena.Arena,
    $secrets: serde.Secrets = .refused,
    site: meta.Location = meta.caller(),
) -> Result(Answer, union { serialize: serde.Error; call: CallError; }) {
    let mut out := text.Buffer.create(memory);
    if let .error(failure) := serde.json_write(&mut out, value, .{}, secrets) {
        return .error(.serialize(failure));
    }
    let call: Call = .{ method = .post, url = source, media_type = .some(.json), body = out.view().bytes() };
    return send(call, memory, site).map_error(fn(failure) .call(failure));
};

const url_read := fn(source: String) -> Result(url.Url, CallError) {
    let target := switch url.parse(source) {
        case .value(target): { target };
        case .error(failure): { return .error(.url_malformed(failure)); };
    };
    let parts := target.parts();
    if parts.has_userinfo {
        return .error(.url_holds_credentials);
    }
    if parts.scheme != .http and parts.scheme != .https {
        return .error(.scheme_unsupported);
    }
    return .value(target);
};

/// The URL without its fragment, which is the client's own business.
const target_text := fn(memory: *mut arena.Arena, source: String) -> Result(String, arena.OutOfMemory) {
    let (before, _) := text.cut(source, '#').or((source, ""));
    return before.copy(memory);
};

const header_put := fn(held: *mut headers.Headers, header: headers.Header) -> Result(void, CallError) {
    if let .error(failure) := held.push(header) {
        return .error(.header(failure));
    }
};

/// Checks all of the call before anything of it leaves.
const hop_create := fn(call: *Call, memory: *mut arena.Arena) -> Result(Hop, CallError) {
    let target := url_read(call.url)!;
    if call.body.count > 0 and not call.method.takes_body() {
        return .error(.body_not_allowed);
    }
    let mut held: headers.Headers = .{};
    for header in call.headers {
        // `Host` follows the URL: another one would take the credentials to a place the checks never saw.
        if headers.is_reserved(header.name) or text.equal_ignore_ascii_case(header.name, "host") {
            return .error(.header(.reserved));
        }
        if let .error(failure) := headers.header_check(header.name, header.reveal()) {
            return .error(.header(failure));
        }
        let is_named_secret := headers.is_secret(header.name);
        header_put(
            &mut held,
            if is_named_secret { headers.Header.create(header.name, header.reveal()) } else { *header },
        )!;
    }
    if held.count_of("authorization") == 0 {
        if let .some(authorization) := authorization_create(call, memory)! {
            if let .error(failure) := headers.header_check("Authorization", authorization) {
                return .error(.header(failure));
            }
            header_put(&mut held, headers.Header.create("Authorization", authorization))!;
        }
    }
    // Everybody on the way to a public address could read it. `.any` is the caller's word that the way is their own.
    if target.parts().scheme != .https and call.destination == .public {
        for header in held {
            if header.value is .secret(_) {
                return .error(.credentials_refused);
            }
        }
    }
    if held.count_of("accept") == 0 {
        header_put(&mut held, headers.Header.create("Accept", "application/json"))!;
    }
    if let .some(media_type) := call.media_type and held.count_of("content-type") == 0 {
        header_put(&mut held, headers.Header.create("Content-Type", media_type.header()))!;
    }
    if let .some(parent) := context.tracing.parent and held.count_of("traceparent") == 0 {
        let trace := arena.print(memory, f"{parent.child()}")!;
        header_put(&mut held, headers.Header.create("traceparent", trace))!;
    }
    // A POST without a body says so with a length of 0, or some servers wait for one. DELETE has none to speak of.
    let has_body := call.body.count > 0 or (call.method.takes_body() and call.method != .delete);
    return .value(
        .{
            method = call.method,
            target,
            target_text = target_text(memory, call.url)!,
            headers = held,
            body = if has_body { .some(call.body) } else { .none },
        },
    );
};

const authorization_create := fn(call: *Call, memory: *mut arena.Arena) -> Result(?String, CallError) {
    if let .some(token) := call.bearer {
        return .value(.some(text.join_array(memory, .{ "Bearer ", token.reveal() })!));
    }
    let .some(basic) := call.basic else {
        return .value(.none);
    };
    if text.contains(basic.user, ":") {
        return .error(.credentials_refused);
    }
    let pair := text.join_array(memory, .{ basic.user, ":", basic.password.reveal() })!;
    return .value(.some(text.join_array(memory, .{ "Basic ", encoding.base64_encode(memory, pair.bytes())! })!));
};

/// Tries until there is an answer worth keeping or no try is left.
const tries_run := fn(
    call: *Call,
    first: *Hop,
    object: live.Object,
    memory: *mut arena.Arena,
) -> Result(Answer, CallError) {
    let key := if call.rate_key.count > 0 { call.rate_key } else { first.target.parts().host };
    let mark := memory.scope_begin();
    let mut tried: u32 = 0;
    loop limit iterations u64.(call.retries) + 1 {
        context.live.state_set(object, WAITING);
        if let .some(limiter) := call.limiter {
            if let .error(.wait_for(left)) := limiter.wait(key) {
                return .error(.held_back(left));
            }
        }
        if let .some(breaker) := call.breaker and not breaker.allows(key) {
            return .error(.breaker_open);
        }
        context.live.state_set(object, SENDING);
        context.live.add(object, TRIES, 1);
        tried += 1;
        let mut answer := hops_follow(call, first, object, memory);

        if let .some(breaker) := call.breaker {
            // A 4xx is the word of a service that is up.
            let is_up := if let .value(found) := &answer { found.status.code() < 500 } else { false };
            breaker.record(key, is_up);
        }
        let told := if let .value(found) := &answer { told_wait(found) } else { .none };
        if let .some(limiter) := call.limiter and let .value(found) := &answer {
            limiter_teach(limiter, key, found, told);
        }
        if tried > call.retries or not is_worth_retrying(call, &answer) {
            switch &mut answer {
                case .value(found): { found.tries = tried; };
                case .error(failure): {
                    // A refusal may name bytes of the answer, so those stay. No other failure holds any.
                    if not (*failure is .malformed(_)) {
                        memory.scope_end(mark);
                    }
                };
            }
            return answer;
        }

        // The limiter waits as long as a 429 said, so only without one is it waited here.
        let is_told := if let .value(found) := &answer { found.status == .too_many_requests } else { false };
        let wait := if is_told {
            if call.limiter is .some { time.Duration.{} } else { told.or(TOLD_WAIT_DEFAULT) }
        } else {
            let backoff := call.backoff.delay(tried - 1);
            let named := told.or(.{});
            if named > backoff { named } else { backoff }
        };
        // It is another arena's now, or the next answer's.
        memory.scope_end(mark);
        log.count("http.client.retries", 1);
        log.info("http call tried again", .{ origin = Origin.of(first.target), tried, wait });
        context.live.state_set(object, PAUSING);
        if wait > time.Duration.{} {
            context.clock.sleep(wait);
        }
    }
    unreachable("the last try returns");
};

const is_worth_retrying := fn(call: *Call, answer: *Result(Answer, CallError)) -> b8 {
    let may_repeat := call.method.is_idempotent() or call.retries_unsafe;
    return switch answer {
        case .value(found): {
            let is_untouched := found.status == .too_many_requests;
            rate.is_worth_retrying(found.status.code()) and (is_untouched or may_repeat)
        };
        // The server never heard of it.
        case .error(.unresolved), .error(.unreachable): { true };
        case .error(.timed_out), .error(.cut_short), .error(.failed(_)): { may_repeat };
        // The same again would end the same.
        case .error(_): { false };
    };
};

/// The wait that `Retry-After` names, in seconds or as a date, no longer than a limiter would wait.
const told_wait := fn(answer: *Answer) -> ?time.Duration {
    let source := answer.headers.find("retry-after")?;
    if let .some(seconds) := seconds_read(source) {
        return .some(if seconds > rate.WAIT_MAX { rate.WAIT_MAX } else { seconds });
    }
    let .value(date) := time.http_date_parse(source) else {
        return .none;
    };
    return .some(wait_until(date, context.clock.now()));
};

/// From `now` to `date`, zero for one that has passed and `rate.WAIT_MAX` at most. The date is the server's, and one
/// far enough from now is further than a `Duration` holds, so it is compared before anything is subtracted.
const wait_until := fn(date: time.Instant, now: time.Instant) -> time.Duration {
    if date <= now {
        return .{};
    }
    // Past the last instant there is, every date is nearer than the longest wait.
    if let .some(latest) := now.add_checked(rate.WAIT_MAX) and date > latest {
        return rate.WAIT_MAX;
    }
    return date - now;
};

const seconds_read := fn(source: String) -> ?time.Duration {
    let .value(count) := f64.parse(source) else {
        return .none;
    };
    // A NaN fails this too, and what is past the type is no wait but the longest.
    if not (count >= 0.0) {
        return .none;
    }
    return .some(time.Duration.from_seconds(count).or(rate.WAIT_MAX));
};

/// Levels the limiter with what the server counts, so it is right before the first refusal: GitHub and Discord say with
/// every answer how many calls are left.
const limiter_teach := fn(limiter: *mut rate.Limiter, key: String, answer: *Answer, told: ?time.Duration) {
    if answer.status == .too_many_requests {
        limiter.told(key, told.or(TOLD_WAIT_DEFAULT));
        return;
    }
    let .some(source) := answer.headers.find("x-ratelimit-remaining") else {
        return;
    };
    let .value(remaining) := f64.parse(source) else {
        return;
    };
    if not (remaining >= 0.0) {
        return;
    }
    let reset := if let .some(after) := answer.headers.find("x-ratelimit-reset-after") {
        seconds_read(after).or(.{})
    } else {
        .{}
    };
    limiter.observed(key, remaining, if reset > rate.WAIT_MAX { rate.WAIT_MAX } else { reset });
};

/// Sends one try and goes where its redirects lead.
const hops_follow := fn(
    call: *Call,
    first: *Hop,
    object: live.Object,
    memory: *mut arena.Arena,
) -> Result(Answer, CallError) {
    let started := context.clock.elapsed();
    // The first request is read where it stands. A redirect makes the one copy that it changes.
    let mut redirected: ?Hop = .none;
    let mut redirects: u32 = 0;
    loop limit iterations u64.(call.redirects_max) + 1 {
        let hop := if let .some(moved) := &redirected { moved } else { first };
        // The timeout is for the way as a whole, or each redirect would begin it anew.
        let rest := call.timeout - (context.clock.elapsed() - started);
        if rest <= time.Duration.{} {
            return .error(.timed_out);
        }
        let wanted: transport.Transfer = .{
            method = hop.method,
            target = hop.target,
            target_text = hop.target_text,
            headers = &hop.headers,
            body = hop.body,
            timeout = rest,
            body_bytes_max = call.body_bytes_max,
            destination = call.destination,
            authority = call.authority,
        };
        let reply := context.http.transfer(&wanted, memory)!;
        context.live.set(object, STATUS, reply.status.code());
        context.live.add(object, SENT, hop.body.or(.{}).count);
        context.live.add(object, RECEIVED, reply.body.count);
        if reply.headers_dropped > 0 {
            log.warn(
                "http answer had headers dropped",
                .{ origin = Origin.of(hop.target), count = reply.headers_dropped },
            );
        }
        let location := if call.redirects_max > 0 and reply.status.is_redirect() {
            reply.headers.find("location")
        } else {
            .none
        };
        let .some(reference) := location else {
            return .value(
                .{
                    status = reply.status,
                    headers = reply.headers,
                    media_type = reply.headers.find("content-type").map(message.MediaType.of_header),
                    body = reply.body,
                    url = hop.target_text,
                    timing = reply.timing,
                    tries = 1,
                    redirects,
                },
            );
        };
        if redirects == call.redirects_max {
            return .error(.too_many_redirects);
        }
        redirects += 1;
        context.live.add(object, REDIRECTS, 1);
        if redirected is .none {
            redirected = .some(*first);
        }
        if let .some(moved) := &mut redirected {
            redirect_take(moved, reply.status, reference, memory)!;
        }
    }
    unreachable("the last hop returns");
};

/// Turns `hop` into the request that a redirect asks for.
const redirect_take := fn(
    hop: *mut Hop,
    status: message.Status,
    reference: String,
    memory: *mut arena.Arena,
) -> Result(void, CallError) {
    let source := hop.target.resolve(reference, memory)!;
    let .value(target) := url_read(source) else {
        log.warn(
            "http redirect refused",
            .{ origin = Origin.of(hop.target), reason = "it leads to no URL of the web" },
        );
        return .error(.redirect_refused);
    };
    let from := Origin.of(hop.target);
    let to := Origin.of(target);
    if from.scheme == .https and to.scheme == .http {
        log.warn("http redirect refused", .{ from, to, reason = "it leaves TLS" });
        return .error(.redirect_refused);
    }
    // 303 always asks for a GET. For the two older ones browsers turned a POST into one, which servers now count on.
    let becomes_get := switch status {
        case .see_other: { hop.method != .head };
        case .moved_permanently, .found: { hop.method == .post };
        case _: { false };
    };
    if becomes_get {
        hop.method = .get;
        hop.body = .none;
        for name in BODY_HEADERS {
            hop.headers.remove(*name);
        }
    }
    if not from.is_same(&to) {
        // What a body holds was meant for the server it was sent to.
        if hop.body.or(.{}).count > 0 {
            log.warn("http redirect refused", .{ from, to, reason = "it takes the body to another origin" });
            return .error(.redirect_refused);
        }
        let removed := hop.headers.remove_secrets();
        log.debug("http redirect left its origin", .{ from, to, credentials_removed = removed });
    }
    hop.target = target;
    hop.target_text = target_text(memory, source)!;
};

const BODY_HEADERS: String[4] = .{ "content-type", "content-encoding", "content-language", "content-location" };

// Answers.

pub const AnswerError := union {
    /// It is no success, and `Answer.problem` may say why.
    status: message.Status;
    body: request.BodyError;
};

/// The body as a `T`, by its media type. A body that does not fit gives nothing of itself.
pub const Answer.read := fn(answer: *Answer, memory: *mut arena.Arena, T: type) -> Result(T, AnswerError) {
    if not answer.status.is_success() {
        return .error(.status(answer.status));
    }
    // Servers that say nothing mostly mean JSON.
    return switch request.body_read(.some(answer.media_type.or(.json)), answer.body, memory, T) {
        case .value(value): { .value(value) };
        case .error(failure): { .error(.body(failure)) };
    };
};

/// What a server of `std/http` says of a refusal, `.none` where the body is something else.
pub const Answer.problem := fn(answer: *Answer, memory: *mut arena.Arena) -> ?message.Problem {
    if answer.status.is_success() or answer.media_type.or(.other) != .json {
        return .none;
    }
    return switch request.body_read(.some(.json), answer.body, memory, message.Problem) {
        case .value(problem): { .some(problem) };
        case .error(_): { .none };
    };
};

/// `200 OK from https://example.com:443, 1204 bytes`.
pub const Answer.format := fn(answer: *Answer, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{answer.status}")!;
    if let .value(target) := url.parse(answer.url) {
        out.write(f" from {Origin.of(target)}")!;
    }
    out.write(f", {answer.body.count} bytes")!;
};

/// The fields of a struct as `application/x-www-form-urlencoded`, which token endpoints of OAuth take and nothing else.
/// A field that is `.none` is left out.
pub const form_encode := fn(memory: *mut arena.Arena, value: *$T) -> Result(String, arena.OutOfMemory)
requires meta.kind(T) is .struct
{
    let mut out := text.Buffer.create(memory);
    unroll for field in meta.fields(T) {
        if let .some(written) := form_value(meta.field_get(*value, field)) {
            if out.count > 0 {
                out.write("&")!;
            }
            out.write(url.percent_encode(memory, field.name)!)!;
            out.write("=")!;
            out.write(url.percent_encode(memory, written)!)!;
        }
    }
    return .value(out.view());
};

const form_value := fn(value: ?$F) -> ?String {
    return form_value(value?);
};

const form_value := fn(value: String) -> ?String {
    return .some(value);
};

// A form has no place for a struct or a list, which JSON is for, so there is none for either.

const form_value := fn(value: $F) -> ?String
requires F: Integer
{
    return .some(f"{value}");
};

const form_value := fn(value: $F) -> ?String
requires F: Float
{
    return .some(f"{value}");
};

const form_value := fn(value: b8) -> ?String {
    return .some(if value { "true" } else { "false" });
};

const form_value := fn(value: $F) -> ?String
requires meta.kind(F) is .enum
{
    // `{:?}` writes it as code does, `.name`.
    return .some(f"{value:?}"[1..]);
};
