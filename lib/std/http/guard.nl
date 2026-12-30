//! What a server holds for its routes beside their code, and the requirements of `std/http` that read it: who may call,
//! how often, with which link, and whether the site is up at all.
//!
//! ```nya
//! let throttler := http.Throttler.create("api")!;
//! let maintenance := http.Maintenance.create()!;
//! let services := http.Services.{ throttler = .some(throttler), maintenance = .some(maintenance) };
//! ```
//!
//! The server attaches its `Services` to every exchange, and a test attaches its own, so nothing here is global.
scope guard;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const encoding := scope "std/encoding";
const error := scope "std/error";
const hashes := scope "std/crypto/hash";
const http := scope "std/http";
const idempotency := scope "std/http/idempotency";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const route := scope "std/http/route";
const seal := scope "std/crypto/seal";
const secrets := scope "std/crypto/secret";
const sockets := scope "std/http/sockets";
const share := scope "std/http/share";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";
const url := scope "std/url";

/// Shared by every worker, so it holds handles alone.
@synchronizes
pub const Services := struct {
    /// What `#http.Throttle` counts in. Without it such a route answers 500: a limit nobody keeps would be a lie.
    throttler: ?Throttler = .none;
    /// What signs and checks the links of `#http.SignedLink`. It outlives the server.
    link_secrets: ?*seal.Secrets = .none;
    maintenance: ?Maintenance = .none;
    /// What `#http.Once` keeps its answers in.
    once: ?idempotency.Store = .none;
    /// What holds the connections of routes that answer `http.upgrade`.
    sockets: ?sockets.Hub = .none;
};

const services_of := fn(exchange: *http.Exchange) -> Services {
    if let .some(services) := exchange.services {
        return *services;
    }
    return switch exchange.attached(Services) {
        case .some(services): { *services };
        case .none: { .{} };
    };
};

/// The store the exchange's server keeps for `#http.Once`.
pub const once_store := fn(exchange: *http.Exchange) -> ?idempotency.Store {
    return services_of(exchange).once;
};

/// The hub the exchange's server keeps its websockets in.
pub const sockets_hub := fn(exchange: *http.Exchange) -> ?sockets.Hub {
    return services_of(exchange).sockets;
};

/// The span of a tag on a route, for an error about it.
const tag_error := fn(Tag: type, target: meta.Declaration, message: String) -> Slice(*meta.Diagnostic) {
    return meta.refused(meta.tag_span(target, Tag).or(target.span), message);
};

// Anyone.

/// Says that anyone may call the route: a login, a public form, a page.
pub const Anyone := struct {};

pub const Anyone.Given := void;

pub const Anyone.Takes := void;

pub const Anyone.decides_caller: b8 = true;

pub const Anyone.statuses := fn(_: *Anyone) -> Slice(*http.Status) {
    return .{};
};

pub const Anyone.meet := fn(_: *Anyone, _: *mut http.Exchange, _: void) -> Result(route.Met(void), error.Error) {
    return .value(.given(.{}));
};

/// Says why no requirement decides who may call: the handler answers from what the caller brings, say, or asks itself.
#route.Passive.{}
pub const Unguarded := struct {
    why: String;
};

pub const Unguarded.check := fn(unguarded: *Unguarded, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    if unguarded.why.count == 0 {
        return tag_error(Unguarded, target, "`why` says why nothing guards the route");
    }
    return .{};
};

// Throttle.

/// How many windows are counted at once, and how many places one of them may have.
pub const THROTTLE_KEYS_MAX: u64 = 4096;
const THROTTLE_PROBES: u64 = 16;
const THROTTLE_SECONDS: s64 = 60;

/// How many calls one caller may make of this route in a minute, counted by the clock's minutes; 429 past it. Below a
/// requirement that identifies the caller it counts by that, and otherwise by address, where everyone behind one address
/// shares.
pub const Throttle := struct {
    per_minute: u32;
};

pub const Throttle.Given := void;

pub const Throttle.Takes := void;

pub const Throttle.decides_caller: b8 = false;

pub const Throttle.check := fn(throttle: *Throttle, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    if throttle.per_minute == 0 {
        return tag_error(Throttle, target, "`per_minute = 0` lets no call pass");
    }
    return .{};
};

pub const Throttle.statuses := fn(_: *Throttle) -> Slice(*http.Status) {
    return .{ .too_many_requests };
};

pub const Throttle.meet := fn(
    throttle: *Throttle,
    exchange: *mut http.Exchange,
    _: void,
) -> Result(route.Met(void), error.Error) {
    let .some(throttler) := services_of(exchange).throttler else {
        return .error(error.create(.throttler_missing, "no `Services.throttler`: this route cannot count its callers"));
    };
    // The route's own method, since a HEAD is a call of the GET that answers it.
    let method := exchange.attached(route.Routing).map(fn(routing) routing.route.method).or(exchange.request.method);
    let caller := route.caller_key(exchange);
    let key := f"{method.name()} {exchange.route} {caller}";
    let .some(wait) := throttler.take(key, caller, throttle.per_minute, exchange.now) else {
        return .value(.given(.{}));
    };
    let detail := "too many requests, try again later";
    let reason := f"past {throttle.per_minute} a minute";
    return .value(route.refuse(exchange, .too_many_requests, detail, .{ reason, retry_after = .some(wait) }));
};

const Window := struct {
    /// Of the key, 0 for a place never taken.
    digest: u64 = 0;
    holder: u64 = 0;
    minute: s64 = 0;
    count: u32 = 0;
};

const Windows := struct {
    /// The windows each caller has.
    shares: share.Shares;
    windows: Window[THROTTLE_KEYS_MAX] = .{};
};

const THROTTLER_KEYS: u64 = 0;
const THROTTLER_REFUSED: u64 = 1;
const THROTTLER_EVICTED: u64 = 2;
const THROTTLER: live.Kind = .{
    name = "http throttler",
    numbers = .{ .{ name = "keys", bound = .evicts }, .{ name = "refused" }, .{ name = "evicted while counting" } },
};

/// The counts behind `#http.Throttle`, shared by every thread. It lives in the `context.allocator` of `create`.
@synchronizes
pub const Throttler := struct {
    windows: thread.Mutex(Windows);
    /// The shares of `windows` seen from outside its lock, for `holder_of`, which reads the key that is never changed
    /// after `create`: the digests are made before the lock is taken.
    holders: share.Shares;
    object: live.Object;
};

pub const Throttler.create := fn(name: String, site: meta.Location = meta.caller()) -> Result(Throttler, error.Error) {
    let shares := share.Shares.create(context.allocator, THROTTLE_KEYS_MAX, site)!;
    let windows := thread.Mutex.create(Windows, .{ shares }, .{ name = "http throttler" }, site)!;
    let object := context.live.open(&THROTTLER, name, site);
    context.live.capacity_set(object, THROTTLER_KEYS, THROTTLE_KEYS_MAX);
    return .value(.{ windows, holders = shares, object });
};

#resource.Release
pub const Throttler.close := fn(throttler: Throttler, site: meta.Location = meta.caller()) {
    if context.live.close(throttler.object, site) {
        throttler.windows.destroy();
    }
};

/// The key's own window, or the one it takes: a free one, one of an earlier minute, or else one of the caller that has
/// most, and of those the one that forgets least.
const Windows.place_of := fn(held: *Windows, digest: u64, minute: s64) -> u64 {
    let mut chosen: u64 = digest % THROTTLE_KEYS_MAX;
    let mut chosen_rank: (u64, u64) = (0, 0);
    for probe in 0 .. THROTTLE_PROBES {
        let place := (digest +% probe) % THROTTLE_KEYS_MAX;
        let window := &held.windows[place];
        if window.digest == digest {
            return place;
        }
        let shared := if window.digest == 0 or window.minute != minute {
            u64.maximum
        } else {
            held.shares.count(window.holder)
        };
        let spare: u64 = u32.maximum - window.count;
        if shared > chosen_rank.0 or (shared == chosen_rank.0 and spare > chosen_rank.1) {
            chosen = place;
            chosen_rank = (shared, spare);
        }
    }
    return chosen;
};

/// Counts one call of `key`, a caller and a route, or says how long its minute still runs where it has made `per_minute`.
/// Where every place the key may take is counting, the window of the caller that has most of them there is forgotten,
/// which `evicted while counting` shows: a client with thousands of networks can shake a limit by address, and none by
/// account.
pub const Throttler.take := fn(
    throttler: Throttler,
    key: String,
    caller: String,
    per_minute: u32,
    now: time.Instant,
) -> ?time.Duration {
    let second := (now - time.EPOCH).nanoseconds() / 1000000000;
    let minute := second / THROTTLE_SECONDS;
    // Both hashed before the lock: inside it only the table is probed and counted.
    let digest := throttler.holders.holder_of(key.bytes());
    let holder := throttler.holders.holder_of(caller.bytes());
    let mut is_refused := false;
    let mut is_new := false;
    let mut is_evicting := false;
    throttler.windows.locked(
        fn[digest, holder, per_minute, minute, mut is_refused, mut is_new, mut is_evicting](held) {
            let chosen := held.place_of(digest, minute);
            let window := &mut held.windows[chosen];
            if window.digest != digest {
                is_new = window.digest == 0;
                is_evicting = window.digest != 0 and window.minute == minute;
                held.shares.remove(window.holder);
                *window = .{ digest, holder, minute };
                held.shares.add(window.holder);
            } else if window.minute != minute {
                window.minute = minute;
                window.count = 0;
            }
            if window.count >= per_minute {
                is_refused = true;
            } else {
                window.count += 1;
            }
        },
    );
    if is_new {
        context.live.add(throttler.object, THROTTLER_KEYS);
    }
    if is_evicting {
        context.live.add(throttler.object, THROTTLER_EVICTED);
        log.count("http.throttle_evicted", 1);
    }
    if not is_refused {
        return .none;
    }
    context.live.add(throttler.object, THROTTLER_REFUSED);
    return .some(time.seconds((minute + 1) * THROTTLE_SECONDS - second));
};

// Signed links.

const LINK_DOMAIN := "nya signed url\n";
const LINK_EXPIRES := "expires";
const LINK_SIGNATURE := "signature";
const LINK_TAIL_PREFIX := "&signature=";
const LINK_TAIL_BYTES: u64 = LINK_TAIL_PREFIX.count + hashes.SHA256_BYTES * 2;

/// Only a link `http.link_sign` made, not changed and not expired; 403 otherwise. It says that this program gave the
/// link out and not who follows it: whoever sees the link can.
pub const SignedLink := struct {};

pub const SignedLink.Given := void;

pub const SignedLink.Takes := void;

pub const SignedLink.decides_caller: b8 = true;

pub const SignedLink.statuses := fn(_: *SignedLink) -> Slice(*http.Status) {
    return .{ .forbidden };
};

pub const SignedLink.meet := fn(
    _: *SignedLink,
    exchange: *mut http.Exchange,
    _: void,
) -> Result(route.Met(void), error.Error) {
    let .some(held) := services_of(exchange).link_secrets else {
        return .error(error.create(.link_secrets_missing, "no `Services.link_secrets`: this route can check no link"));
    };
    if let .error(failure) := link_verify(held, exchange.request.target, exchange.now) {
        // One answer for a forgery and an old link, and the log knows which.
        let detail := "this link is not valid or has expired";
        return .value(route.refuse(exchange, .forbidden, detail, .{ reason = f"{failure}" }));
    }
    return .value(.given(.{}));
};

pub const LinkError := union {
    /// No path of this site, as `/files/7?size=2`.
    malformed: url.ParseError;
    /// It has an `expires` or a `signature` already.
    signed;
    too_long;
    out_of_memory;
};

/// `target`, a path and maybe a query, with an expiry and a signature over both at its end. Every parameter counts: a
/// link with one more, one less or another order is refused.
///
/// ```nya
/// let link := http.link_sign(&secrets, f"/files/{id}", context.clock.now() + time.hours(1), memory)!;
/// ```
pub const link_sign := fn(
    held: *seal.Secrets,
    target: String,
    expires: time.Instant,
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(String, LinkError) {
    let parsed := switch url.parse_target(target) {
        case .value(parsed): { parsed };
        case .error(failure): {
            return .error(.malformed(failure));
        };
    };
    let query := parsed.query().or("");
    for pair in url.query_pairs(query) {
        if pair.name == LINK_EXPIRES or pair.name == LINK_SIGNATURE {
            return .error(.signed);
        }
    }
    let separator := if query == "" { "" } else { "&" };
    let second := (expires - time.EPOCH).nanoseconds() / 1000000000;
    let dated := f"{query}{separator}{LINK_EXPIRES}={second}";
    let code := link_code(held.current(), parsed.path(), dated);
    let link := f"{parsed.path()}?{dated}{LINK_TAIL_PREFIX}{hashes.Digest(32).{ bytes = code.bytes }}";
    if link.count > url.URL_BYTES_MAX {
        return .error(.too_long);
    }
    return .value(link.copy(memory, site)!);
};

pub const LinkRefusal := union {
    unsigned;
    /// Changed, or signed with another secret.
    refused;
    expired;
};

/// Checks what `link_sign` made. The signature first, so an expiry somebody wrote is never read.
pub const link_verify := fn(held: *seal.Secrets, target: url.Target, now: time.Instant) -> Result(void, LinkRefusal) {
    let query := target.query().or("");
    if query.count <= LINK_TAIL_BYTES {
        return .error(.unsigned);
    }
    let tail_start := query.count - LINK_TAIL_BYTES;
    let signed := text.get(query, 0 .. tail_start).or_error(.unsigned)!;
    let ending := text.get(query, tail_start .. query.count).or_error(.unsigned)!;
    let written_code := text.strip_prefix(ending, LINK_TAIL_PREFIX).or_error(.unsigned)!;
    let .value(received) := encoding.hex_decode(context.temporary, written_code) else {
        return .error(.unsigned);
    };
    let mut is_ours := is_link_code(held.current(), target.path(), signed, received);
    if not is_ours and let .some(previous) := held.previous() {
        is_ours = is_link_code(previous, target.path(), signed, received);
    }
    if not is_ours {
        return .error(.refused);
    }
    let .value(.some(written)) := url.query_find(context.temporary, signed, LINK_EXPIRES) else {
        return .error(.refused);
    };
    let .value(second) := s64.parse(written) else {
        return .error(.refused);
    };
    // By a clock before 1970, one that is not set, no link would ever expire.
    if now < time.EPOCH or (now - time.EPOCH).nanoseconds() / 1000000000 >= second {
        return .error(.expired);
    }
};

/// The query a signed link was made with, without the expiry and the signature `link_sign` put at its end.
pub const link_query := fn(query: String) -> String {
    let start := text.find_last(query, f"{LINK_EXPIRES}=").or(query.count);
    return if start == 0 { "" } else { text.get(query, 0 .. start - 1).or("") };
};

const is_link_code := fn(key: secrets.Sensitive, path: String, query: String, received: Slice(*u8)) -> b8 {
    return link_code(key, path, query).is(received);
};

/// The `?` stands between the two, which neither an escaped path nor the start of a query can move.
const link_code := fn(key: secrets.Sensitive, path: String, query: String) -> hashes.Code(hashes.SHA256_BYTES) {
    return hashes.hmac_sha256(key, f"{LINK_DOMAIN}{path}?{query}".bytes());
};

// Maintenance.

/// The cookie that lets the operator past, which holds a hash of the secret and never the secret.
pub const MAINTENANCE_COOKIE := "__Host-maintenance";

pub const MAINTENANCE_SECRET_MIN: u64 = 16;
pub const MAINTENANCE_SECRET_MAX: u64 = 64;

const MAINTENANCE_DOMAIN := "nya maintenance\n";
const MAINTENANCE_HEX: u64 = hashes.SHA256_BYTES * 2;

const MaintenanceState := struct {
    retry_after: time.Duration = time.seconds(60);
    bypass: hashes.Digest(hashes.SHA256_BYTES) = .{ bytes = .{} };
};

const MaintenanceShared := struct {
    /// Read by every request, so a site that is up takes no lock for it.
    is_down: atomic.Atomic(u32) = .{};
    state: thread.Mutex(MaintenanceState);
};

/// Takes a site down: every request is answered 503, but for whoever opened `/<secret>` once. Shared by every thread.
@synchronizes
pub const Maintenance := struct {
    shared: *mut MaintenanceShared;
};

pub const Maintenance.create := fn(site: meta.Location = meta.caller()) -> Result(Maintenance, error.Error) {
    let state := thread.Mutex.create(MaintenanceState, .{}, .{ name = "http maintenance" }, site)!;
    let shared := context.allocator.push(MaintenanceShared, site)!;
    *shared = .{ state };
    return .value(.{ shared });
};

#resource.Release
pub const Maintenance.close := fn(maintenance: Maintenance) {
    maintenance.shared.state.destroy();
};

/// Down from the next request on. The secret is a segment of a path: 16 to 64 letters, digits, `-` or `_`.
pub const Maintenance.enable := fn(
    maintenance: Maintenance,
    secret: http.SecretText,
    retry_after: time.Duration,
) -> Result(void, union { secret_malformed; })
requires retry_after > time.seconds(0)
{
    if not is_maintenance_secret(secret.reveal()) {
        return .error(.secret_malformed);
    }
    let bypass := maintenance_hash(secret.reveal());
    maintenance.shared.state.locked(
        fn[bypass, retry_after](state) {
            *state = .{ retry_after, bypass };
        },
    );
    maintenance.shared.is_down.store(1, .release);
    log.warn("the site is down for maintenance", .{ retry_after });
};

pub const Maintenance.disable := fn(maintenance: Maintenance) {
    maintenance.shared.is_down.store(0, .release);
    maintenance.shared.state.locked(
        fn(state) {
            *state = .{};
        },
    );
    log.warn("the site is up again");
};

pub const Maintenance.is_enabled := fn(maintenance: Maintenance) -> b8 {
    return maintenance.shared.is_down.load(.acquire) != 0;
};

/// 128 random bits as text, for `enable`: nothing to guess, everything to type.
pub const maintenance_secret := fn(
    memory: *mut arena.Arena,
) -> Result(http.SecretText, union { entropy_unavailable; out_of_memory; }) {
    let mut random: secrets.Scratch(16) = .{};
    defer secrets.wipe(random.bytes[..]);
    secrets.entropy_fill(random.bytes[..])!;
    return .value(.{ text = encoding.hex_encode(memory, random.bytes[..])! });
};

const is_maintenance_secret := fn(secret: String) -> b8 {
    if secret.count < MAINTENANCE_SECRET_MIN or secret.count > MAINTENANCE_SECRET_MAX {
        return false;
    }
    for byte in secret.bytes() {
        if not text.is_letter_or_digit(*byte) and *byte != '-' and *byte != '_' {
            return false;
        }
    }
    return true;
};

const maintenance_hash := fn(secret: String) -> hashes.Digest(hashes.SHA256_BYTES) {
    let mut running := hashes.Sha256.create();
    running.write(MAINTENANCE_DOMAIN.bytes());
    running.write(secret.bytes());
    return running.finish();
};

/// What maintenance answers before any route, `.none` to go on: a 503, or for the secret's path the cookie that lets its
/// opener past from then on. The path is hashed whatever it holds and both are compared in constant time.
pub const maintenance_answer := fn(exchange: *mut http.Exchange) -> ?http.Status {
    let maintenance := services_of(exchange).maintenance?;
    if not maintenance.is_enabled() {
        return .none;
    }
    let mut state: MaintenanceState = .{};
    maintenance.shared.state.locked(
        fn[mut state](held) {
            state = *held;
        },
    );

    let expected := f"{state.bypass}";
    if let .value(.some(cookie)) := exchange.request.cookie(MAINTENANCE_COOKIE) {
        if secrets.equal(secrets.sensitive(cookie.reveal()), secrets.sensitive(expected)) {
            return .none;
        }
    }
    let segment := text.strip_prefix(exchange.request.path, "/").or("");
    if exchange.request.method.is_safe() and segment.count > 0 and segment.count <= MAINTENANCE_SECRET_MAX {
        let hashed := maintenance_hash(segment);
        if secrets.equal(secrets.sensitive(hashed.bytes[..]), secrets.sensitive(state.bypass.bytes[..])) {
            return .some(bypass_answer(exchange, expected));
        }
    }
    let answered := exchange.problem(.service_unavailable, "this site is down for maintenance");
    route.retry_after_put(exchange, state.retry_after);
    log.count("http.maintenance", 1);
    return .some(answered);
};

const bypass_answer := fn(exchange: *mut http.Exchange, hashed: String) -> http.Status {
    let .value(value) := http.cookie_value(hashed) else {
        unreachable("hexadecimal digits are a cookie's value");
    };
    let status := exchange.redirect("/");
    let set := exchange.response.cookie_set(.{ name = MAINTENANCE_COOKIE, value, same_site = .lax });
    if let .error(failure) := set {
        log.error("the maintenance cookie could not be set", .{ request = exchange.id, reason = failure });
        return exchange.problem(.service_unavailable, "this site is down for maintenance");
    }
    log.warn("the operator went past maintenance", .{ request = exchange.id, client = exchange.client });
    return status;
};
