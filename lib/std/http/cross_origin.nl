//! Which other sites may read a route's answers, and the refusal of writes that another site makes a browser send.
//!
//! ```nya
//! const API := http.router("api", ROUTES, .{
//!     cross_origin = .some(.{ origins = .{ "https://app.example.com" }, methods = .{ .get, .post }, credentials = true }),
//! });
//! ```
//!
//! Without a policy no other site reads anything, and with or without one no other site writes anything it is not named
//! for. A tag `#http.CrossOrigin` on a route stands in place of its router's policy.
scope cross_origin;

const http := scope "std/http";
const iter := scope "std/iter";
const list := scope "std/list";
const log := scope "std/log";
const meta := scope "std/meta";
const route := scope "std/http/route";
const text := scope "std/text";
const time := scope "std/time";
const url := scope "std/url";

pub const ORIGINS_MAX: u64 = 8;

#route.Passive.{}
pub const CrossOrigin := struct {
    /// Whole origins, `https://app.example.com`, compared byte by byte, or `*` for every site, which never comes with
    /// `credentials`.
    origins: Slice(*String);
    /// What a script there may call.
    methods: Slice(*http.Method) = .{ .get };
    /// The headers a script may send beside those every request may carry.
    headers: Slice(*String) = .{};
    /// The headers a script may read beside the simple ones.
    exposes: Slice(*String) = .{};
    /// Whether the browser sends cookies along and lets the script read the answer to them.
    credentials: b8 = false;
    /// How long a browser keeps the answer to its question. `.none` leaves it to the browser.
    age_max: ?time.Duration = .none;
};

pub const CrossOrigin.check := fn(policy: *CrossOrigin, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let .some(problem) := policy.problem() else {
        return .{};
    };
    return meta.refused(meta.tag_span(target, CrossOrigin).or(target.span), problem);
};

/// What makes the policy unusable or unsafe, `.none` for a good one.
pub const CrossOrigin.problem := fn(policy: *CrossOrigin) -> ?String {
    if policy.origins.count == 0 {
        return .some("a cross-origin policy names an origin; leave it out to allow none");
    }
    if policy.origins.count > ORIGINS_MAX {
        return .some(f"a cross-origin policy names at most {ORIGINS_MAX} origins");
    }
    if policy.methods.count == 0 {
        return .some("a cross-origin policy names a method");
    }
    for origin in policy.origins {
        if *origin == "*" {
            if policy.credentials {
                return .some("`*` with `credentials` would show every site what a signed-in person sees");
            }
        } else if not is_origin(*origin) {
            return .some(f"`{*origin}` is no origin: scheme, host and port alone, `https://app.example.com`");
        }
    }
    return .none;
};

/// An origin as a browser writes it: no path, not even `/`, and no user.
const is_origin := fn(source: String) -> b8 {
    let .value(parsed) := url.parse(source) else {
        return false;
    };
    let parts := parsed.parts();
    return text.count_of(source, "/") == 2 and not text.contains(source, "@") and parts.query is .none
        and parts.fragment is .none;
};

/// What `Access-Control-Allow-Origin` answers this request: its own origin where the policy names it, or `*`.
pub const CrossOrigin.allowed_origin := fn(policy: *CrossOrigin, request: *http.Request) -> ?String {
    let origin := request.header("Origin")?;
    if origin == "" {
        return .none;
    }
    if policy.origins |> iter.any(fn[origin](named) *named == origin) {
        return .some(origin);
    }
    let is_open := policy.origins |> iter.any(fn(named) *named == "*");
    return if is_open and not policy.credentials { .some("*") } else { .none };
};

const CrossOrigin.grants := fn(policy: *CrossOrigin, method: http.Method) -> b8 {
    return policy.methods |> iter.any(fn[method](named) *named == method);
};

/// What a policy writes as lists in its headers, joined once for a route. `apply` and `preflight` write these on every
/// answer, so the join is not made again for each of them.
pub const CrossOriginText := struct {
    exposes: String = "";
    headers: String = "";
    methods: String = "";
};

/// Compile time: the lists of `policy` as the headers write them, in the compiler's memory.
pub const CrossOrigin.text := fn(policy: *CrossOrigin) -> CrossOriginText {
    let mut names := list.DynamicArray(String).create(meta.arena());
    for granted in policy.methods {
        if names.push(granted.name()) is .error(_) {
            meta.trap(.out_of_memory, "no memory to describe the routes");
        }
    }
    return .{
        exposes = joined_once(policy.exposes),
        headers = joined_once(policy.headers),
        methods = joined_once(names.items),
    };
};

const joined_once := fn(names: Slice(*String)) -> String {
    return switch text.join(meta.arena(), names, ", ") {
        case .value(joined): { joined };
        case .error(_): { meta.trap(.out_of_memory, "no memory to describe the routes") };
    };
};

/// Puts the headers on an answer that lets the asking site read it, a refusal's too. `lists` is `policy.text()`, made
/// once for the route.
pub const apply := fn(policy: ?CrossOrigin, lists: CrossOriginText, exchange: *mut http.Exchange) {
    let .some(stated) := policy else {
        return;
    };
    // Also where nothing is allowed: a shared cache that did not keep the answers apart by origin would hand one site
    // what was meant for another.
    header_add(exchange, "Vary", "Origin");
    let .some(allowed) := stated.allowed_origin(exchange.request) else {
        return;
    };
    header_add(exchange, "Access-Control-Allow-Origin", allowed);
    if stated.credentials {
        header_add(exchange, "Access-Control-Allow-Credentials", "true");
    }
    if stated.exposes.count > 0 {
        header_add(exchange, "Access-Control-Expose-Headers", lists.exposes);
    }
};

/// Whether a browser asks before it sends another site's request.
pub const is_preflight := fn(request: *http.Request) -> b8 {
    return request.method == .options and request.header("Origin") is .some(_)
        and request.header("Access-Control-Request-Method") is .some(_);
};

/// Answers that question for the route it is about, `.none` where there is none. A browser reads an answer without the
/// headers as the refusal it is. `lists` is `policy.text()`, made once for the route.
pub const preflight := fn(
    policy: ?CrossOrigin,
    lists: CrossOriginText,
    method: ?http.Method,
    exchange: *mut http.Exchange,
) -> http.Status {
    exchange.response.reset();
    let .some(stated) := policy else {
        return .no_content;
    };
    header_add(exchange, "Vary", "Origin");
    let .some(allowed) := stated.allowed_origin(exchange.request) else {
        return refused(exchange, "the origin is not named");
    };
    let .some(asked) := method else {
        return refused(exchange, "no route answers the method");
    };
    if not stated.grants(asked) {
        return refused(exchange, "the policy does not grant the method");
    }
    header_add(exchange, "Access-Control-Allow-Origin", allowed);
    if stated.credentials {
        header_add(exchange, "Access-Control-Allow-Credentials", "true");
    }
    header_add(exchange, "Access-Control-Allow-Methods", lists.methods);
    if stated.headers.count > 0 {
        header_add(exchange, "Access-Control-Allow-Headers", lists.headers);
    }
    if let .some(age) := stated.age_max {
        header_add(exchange, "Access-Control-Max-Age", f"{age.nanoseconds() / 1000000000}");
    }
    return .no_content;
};

const refused := fn(exchange: *mut http.Exchange, reason: String) -> http.Status {
    log.count("http.preflight_refused", 1);
    let origin := exchange.request.header("Origin").or("");
    log.info("another site's request refused", .{ request = exchange.id, route = exchange.route, origin, reason });
    return .no_content;
};

/// Why a request that changes something may not pass, `.none` for one that may: a page of another site makes a browser
/// send it with this site's cookies. A policy that names the very origin and grants the method expects it; `*` names
/// nobody.
pub const write_problem := fn(policy: ?CrossOrigin, exchange: *http.Exchange) -> ?String {
    let request := exchange.request;
    if request.method.is_safe() {
        return .none;
    }
    let reason := cross_site_reason(exchange)?;
    if let .some(stated) := policy and let .some(allowed) := stated.allowed_origin(request) {
        if allowed != "*" and stated.grants(request.method) {
            return .none;
        }
    }
    return .some(reason);
};

/// Why the page that opens a websocket may not, `.none` where it may. A browser asks nobody before it opens one and sends
/// the site's cookies along, so this check is the only one there is: a page of another site needs the route's
/// `#http.CrossOrigin` to name it.
pub const socket_problem := fn(policy: ?CrossOrigin, exchange: *http.Exchange) -> ?String {
    let reason := cross_site_reason(exchange)?;
    let .some(stated) := policy else {
        return .some(reason);
    };
    let is_named := stated.allowed_origin(exchange.request).map(fn(allowed) allowed != "*").or(false);
    return if is_named { .none } else { .some(reason) };
};

/// Why the request counts as sent by a page of another site. One that says nothing of where it is from came from no
/// browser, which has no cookies to abuse.
const cross_site_reason := fn(exchange: *http.Exchange) -> ?String {
    let request := exchange.request;
    if let .some(site) := request.header("Sec-Fetch-Site") {
        // Believed over `Origin`, which a form of this very site sends as `null` under `Referrer-Policy: no-referrer`.
        let is_own := site == "same-origin" or site == "none";
        return if is_own { .none } else { .some("Sec-Fetch-Site names another site") };
    }
    let origin := request.header("Origin")?;
    let mut authority := request.header("Host").or("");
    if exchange.is_from_trusted_proxy {
        // Of several lines the last one is the proxy's, and any before it may be the client's.
        for header in &request.headers {
            if text.equal_ignore_ascii_case(header.name, "X-Forwarded-Host") {
                authority = last_of(header.reveal());
            }
        }
    }
    if authority == "" {
        return .some("no Host to hold the Origin against");
    }
    let scheme := if exchange.is_encrypted { "https" } else { "http" };
    let is_own := text.equal_ignore_ascii_case(origin, f"{scheme}://{authority}");
    return if is_own { .none } else { .some("Origin is another site") };
};

/// The entry the nearest proxy wrote, the last of a list each hop adds to.
pub const last_of := fn(list_text: String) -> String {
    return text.trim(
        switch text.find_last(list_text, ",") {
            case .some(at): { list_text[at + 1..] };
            case .none: { list_text };
        },
    );
};

/// One header more. Without a place for it the answer is right and only no other site can read it.
const header_add := fn(exchange: *mut http.Exchange, name: String, value: String) {
    if let .error(failure) := exchange.response.header_add(name, value) {
        log.warn("a cross-origin header was left out", .{ request = exchange.id, header = name, reason = failure });
    }
};
