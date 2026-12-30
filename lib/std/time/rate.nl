//! How often to ask, when to ask again, and when to stop asking: a limiter, a backoff, a circuit breaker, and the
//! decisions of a client that reconnects and of a supervisor that restarts. Time comes from `context.clock` and chance
//! from `context.random`, so a simulation replays every decision.
//!
//! ```nya
//! let mut limiter := rate.Limiter.create("api", .{ per_second = 5.0 });
//! defer limiter.close();
//! limiter.wait("messages")!;
//! let answer := send();
//! if rate.is_worth_retrying(answer.status) {
//!     context.clock.sleep(rate.Backoff.{}.delay(attempt));
//! }
//! ```
scope rate;

const convert := scope "std/convert";
const hash := scope "std/hash";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";
const text := scope "std/text";
const time := scope "std/time";

/// How many keys a limiter or a breaker tells apart.
pub const KEYS_MAX: u64 = 32;
/// A key longer than this is known by its beginning and a digest of all of it.
pub const KEY_BYTES_MAX: u64 = 256;

const DIGEST_DIGITS: u64 = 16;

/// How long a limiter or a breaker whose keys are all in use only counts before it says so again.
const CROWDED_EVERY: time.Duration = time.seconds(60);

/// The longest `Limiter.wait` waits.
pub const WAIT_MAX: time.Duration = time.seconds(60);

const ZERO: time.Duration = .{};

/// How long to wait before the next try, longer with each one. Spread out, so that those who failed together do not all
/// come back together.
pub const Backoff := struct {
    /// Before the second try.
    base: time.Duration = time.milliseconds(250);
    cap: time.Duration = time.seconds(30);
    /// The part of the wait that is left to chance, 0 to 1.
    jitter: f64 = 1.0;
};

/// The longest that `delay` may be: `base` doubled `attempt` times, `cap` at most.
pub const Backoff.window := fn(backoff: Backoff, attempt: u32) -> time.Duration
requires backoff.base > ZERO
{
    let cap := longer(backoff.cap, backoff.base);
    let mut window := backoff.base;
    for _ in 0 .. attempt {
        if window >= cap - window {
            return cap;
        }
        window = window + window;
    }
    return window;
};

/// The wait before the next try, `attempt` counting from 0 the tries that failed before the last one.
pub const Backoff.delay := fn(backoff: Backoff, attempt: u32) -> time.Duration
requires backoff.jitter >= 0.0 and backoff.jitter <= 1.0
{
    let window := backoff.window(attempt);
    let share := 1.0 - backoff.jitter * (1.0 - context.random.unit(f64));
    return time.nanoseconds(convert.truncate(s64, convert.round_nearest(f64, window.nanoseconds()) * share));
};

/// Whether the same request may do better later, by the HTTP status it got, 0 for no answer at all.
pub const is_worth_retrying := fn(status: u32) -> b8 {
    return switch status {
        case 0, 408, 425, 429: { true };
        case _: { status >= 500 and status < 600 };
    };
};

/// Tokens that come back at a steady rate, one for each thing done. The caller keeps the numbers and the time, so one
/// is small enough for each connection.
pub const TokenBucket := struct {
    tokens: f64;
    refilled: time.Duration;
};

pub const TokenBucket.create := fn(burst: f64, now: time.Duration) -> TokenBucket {
    return .{ tokens = burst, refilled = now };
};

pub const TokenBucket.take := fn(bucket: *mut TokenBucket, now: time.Duration, per_second: f64, burst: f64) -> b8 {
    bucket.refill(now, per_second, burst);
    if bucket.tokens < 1.0 {
        return false;
    }
    bucket.tokens -= 1.0;
    return true;
};

const TokenBucket.refill := fn(bucket: *mut TokenBucket, now: time.Duration, per_second: f64, burst: f64) {
    // A clock read on another thread may lie a little behind.
    if now > bucket.refilled {
        bucket.tokens = math.min(burst, bucket.tokens + (now - bucket.refilled).seconds() * per_second);
        bucket.refilled = now;
    }
};

const longer := fn(left: time.Duration, right: time.Duration) -> time.Duration {
    return if left < right { right } else { left };
};

const Key := struct {
    bytes: u8[KEY_BYTES_MAX] = .{};
    count: u64 = 0;
};

/// `name`, or what stands for one that is too long.
const key_fit := fn(name: String) -> String {
    if name.count <= KEY_BYTES_MAX {
        return name;
    }
    let digest := hash.wyhash(name.bytes());
    return f"{text.truncate(name, KEY_BYTES_MAX - DIGEST_DIGITS - 1)}~{digest:0>16x}";
};

/// Calls that found every key in use. The first is told, and then how many there were, once in `CROWDED_EVERY`.
const Crowd := struct {
    count: u64 = 0;
    told: ?time.Duration = .none;
};

/// How many came since it was told last, this one included, or `.none` while it is not to be told.
const Crowd.add := fn(crowd: *mut Crowd, now: time.Duration) -> ?u64 {
    crowd.count += 1;
    if let .some(told) := crowd.told and now - told < CROWDED_EVERY {
        return .none;
    }
    let count := crowd.count;
    *crowd = .{ told = .some(now) };
    return .some(count);
};

const Key.create := fn(name: String) -> Key
requires name.count <= KEY_BYTES_MAX
{
    let mut key: Key = .{ count = name.count };
    storage.copy(key.bytes[0 .. name.count], name.bytes());
    return key;
};

const Key.name := fn(key: *Key) -> String {
    return .{ start = &key.bytes[0], count = key.count };
};

pub const LimiterOptions := struct {
    per_second: f64;
    /// How many may go at once after a rest. `.none` is what a second gives, at least 1.
    burst: ?f64 = .none;
};

/// Holds a program to what a server allows, for up to `KEYS_MAX` of the server's buckets. One thread uses it.
pub const Limiter := struct {
    per_second: f64;
    burst: f64;
    buckets: Bucket[KEYS_MAX] = .{};
    bucket_count: u64 = 0;
    crowd: Crowd = .{};
    object: live.Object = .{};
};

const Bucket := struct {
    key: Key = .{};
    tokens: TokenBucket = .{ tokens = 0.0, refilled = .{} };
    /// Nothing goes before this, by the server's word.
    held_until: time.Duration = .{};
};

/// Why a call may not go yet.
pub const Wait := union {
    /// Until it may, as far as anyone knows.
    wait_for: time.Duration;
};

const LIMITER_KEYS: u64 = 0;
const LIMITER_TAKEN: u64 = 1;
const LIMITER_REFUSED: u64 = 2;
const LIMITER_HELD: u64 = 3;
const LIMITER_WAITED: u64 = 4;

const LIMITER: live.Kind = .{
    name = "rate limiter",
    numbers = .{
        .{ name = "keys", bound = .evicts },
        .{ name = "taken" },
        .{ name = "refused" },
        .{ name = "held by the server" },
        .{ name = "waited", unit = .nanoseconds },
    },
};

pub const Limiter.create := fn(name: String, options: LimiterOptions, site: meta.Location = meta.caller()) -> Limiter
requires options.per_second > 0.0
{
    let burst := options.burst.or(math.max(options.per_second, 1.0));
    assert burst >= 1.0;
    let object := context.live.open(&LIMITER, name, site);
    context.live.capacity_set(object, LIMITER_KEYS, KEYS_MAX);
    return .{ per_second = options.per_second, burst, object };
};

#resource.Release
pub const Limiter.close := fn(limiter: *mut Limiter, site: meta.Location = meta.caller()) {
    context.live.close(limiter.object, site);
};

const Limiter.find := fn(limiter: *mut Limiter, known: String) -> ?*mut Bucket {
    for index in 0 .. limiter.bucket_count {
        if limiter.buckets[index].key.name() == known {
            return .some(&mut limiter.buckets[index]);
        }
    }
    return .none;
};

/// The key's bucket, a full one if it is new, or `.none` when `KEYS_MAX` others are all in use.
const Limiter.bucket := fn(limiter: *mut Limiter, key: String, now: time.Duration) -> ?*mut Bucket {
    let known := key_fit(key);
    if let .some(found) := limiter.find(known) {
        return .some(found);
    }
    let mut place: ?u64 = .none;
    if limiter.bucket_count < KEYS_MAX {
        place = .some(limiter.bucket_count);
        limiter.bucket_count += 1;
        context.live.set(limiter.object, LIMITER_KEYS, limiter.bucket_count);
    } else {
        // Only a full one that nobody holds says nothing a new one would not, and of those the one longest unused goes.
        for index in 0 .. KEYS_MAX {
            let bucket := &limiter.buckets[index];
            let mut tokens := bucket.tokens;
            tokens.refill(now, limiter.per_second, limiter.burst);
            if bucket.held_until > now or tokens.tokens < limiter.burst {
                continue;
            }
            if let .some(best) := place and limiter.buckets[best].tokens.refilled <= bucket.tokens.refilled {
                continue;
            }
            place = .some(index);
        }
    }
    let .some(index) := place else {
        return .none;
    };
    limiter.buckets[index] = .{ key = Key.create(known), tokens = TokenBucket.create(limiter.burst, now) };
    return .some(&mut limiter.buckets[index]);
};

const Limiter.wait_of := fn(
    limiter: *Limiter,
    held_until: time.Duration,
    tokens: *TokenBucket,
    now: time.Duration,
) -> time.Duration {
    // The server's word goes first: it is the one that knows.
    if held_until > now {
        return held_until - now;
    }
    if tokens.tokens >= 1.0 {
        return ZERO;
    }
    let missing := (1.0 - tokens.tokens) / limiter.per_second;
    // A microsecond more, since a moment too early is a try for nothing.
    return time.Duration.from_seconds(missing).or(WAIT_MAX) + time.microseconds(1);
};

/// Spends one call on `key`, or says how long it has to wait. A new key is refused while `KEYS_MAX` others are in use:
/// letting it go unseen would be no limit at all.
pub const Limiter.take := fn(limiter: *mut Limiter, key: String) -> Result(void, Wait) {
    let now := context.clock.elapsed();
    let .some(bucket) := limiter.bucket(key, now) else {
        context.live.add(limiter.object, LIMITER_REFUSED);
        if let .some(refused) := limiter.crowd.add(now) {
            log.warn("rate limiter has every key in use", .{ key, keys = KEYS_MAX, refused });
        }
        return .error(.wait_for(time.milliseconds(1)));
    };
    bucket.tokens.refill(now, limiter.per_second, limiter.burst);
    let wait := limiter.wait_of(bucket.held_until, &bucket.tokens, now);
    if wait > ZERO {
        context.live.add(limiter.object, LIMITER_REFUSED);
        return .error(.wait_for(wait));
    }
    bucket.tokens.tokens -= 1.0;
    context.live.add(limiter.object, LIMITER_TAKEN);
};

/// Waits until one call on `key` may go, spends it and says how long that took. When that would take more than
/// `WAIT_MAX` it fails with the wait that is left, nothing spent: a server may ask for a day.
pub const Limiter.wait := fn(limiter: *mut Limiter, key: String) -> Result(time.Duration, Wait) {
    let mut waited := ZERO;
    @trace("rate.wait") {
        while let .error(.wait_for(wait)) := limiter.take(key) limit none {
            if wait > WAIT_MAX - waited {
                return .error(.wait_for(wait));
            }
            context.clock.sleep(wait);
            waited = waited + wait;
            context.live.add(limiter.object, LIMITER_WAITED, convert.exact(u64, wait.nanoseconds()));
        }
    }
    return waited;
};

/// The server refused and named a wait, as `Retry-After` does. Nothing goes on `key` before that.
pub const Limiter.told := fn(limiter: *mut Limiter, key: String, wait: time.Duration) {
    let now := context.clock.elapsed();
    let .some(bucket) := limiter.bucket(key, now) else {
        return;
    };
    // Replies arrive out of order, and only the longest wait keeps the peace.
    bucket.held_until = longer(bucket.held_until, now.add_saturate(wait));
    // The tokens it thought it had were never there.
    bucket.tokens = TokenBucket.create(0.0, now);
    context.live.add(limiter.object, LIMITER_HELD);
    log.info("held back by the server", .{ key, wait });
};

/// The server said how many calls are left and when it counts anew. It only ever lowers what the limiter believes. Less
/// than none is none, and what is no number says nothing.
pub const Limiter.observed := fn(limiter: *mut Limiter, key: String, remaining: f64, reset: time.Duration) {
    if remaining != remaining {
        return;
    }
    let now := context.clock.elapsed();
    let .some(bucket) := limiter.bucket(key, now) else {
        return;
    };
    bucket.tokens.refill(now, limiter.per_second, limiter.burst);
    if remaining < bucket.tokens.tokens {
        bucket.tokens = TokenBucket.create(math.max(remaining, 0.0), now);
    }
    if remaining < 1.0 and reset > ZERO {
        bucket.held_until = longer(bucket.held_until, now.add_saturate(reset));
    }
};

/// What one key of a limiter stands at.
pub const LimiterKey := struct {
    name: String;
    tokens: f64;
    /// How long `take` would ask to wait now.
    wait: time.Duration;
};

/// The key at `index` of `bucket_count`, nothing spent.
pub const Limiter.key_at := fn(limiter: *Limiter, index: u64) -> LimiterKey {
    let now := context.clock.elapsed();
    // Only the tokens are copied, to be refilled for the answer; the bucket with its 256 byte key stays where it is.
    let bucket := &limiter.buckets[index];
    let mut tokens := bucket.tokens;
    tokens.refill(now, limiter.per_second, limiter.burst);
    return .{
        name = bucket.key.name(),
        tokens = tokens.tokens,
        wait = limiter.wait_of(bucket.held_until, &tokens, now),
    };
};

/// How long `take` would ask to wait now, nothing spent.
pub const Limiter.wait_for := fn(limiter: *Limiter, key: String) -> time.Duration {
    let known := key_fit(key);
    for index in 0 .. limiter.bucket_count {
        if limiter.buckets[index].key.name() == known {
            return limiter.key_at(index).wait;
        }
    }
    return ZERO;
};

pub const BreakerOptions := struct {
    /// How many failures in a row open it.
    failures_max: u32 = 5;
    /// How many probes have to succeed before it closes again.
    successes_needed: u32 = 1;
    /// How many probes may be under way at once.
    probes_max: u32 = 1;
    /// How long it stays open before a probe goes.
    open_for: time.Duration = time.seconds(30);
};

pub const BreakerState := enum u8 {
    /// Calls go.
    closed;
    /// Calls are refused.
    open;
    /// A few go to see whether it is over.
    probing;
};

/// Keeps a program from calling what is down, for up to `KEYS_MAX` dependencies. One thread uses it.
pub const Breaker := struct {
    options: BreakerOptions;
    circuits: Circuit[KEYS_MAX] = .{};
    circuit_count: u64 = 0;
    crowd: Crowd = .{};
    object: live.Object = .{};
};

const Circuit := struct {
    key: Key = .{};
    state: BreakerState = .closed;
    failures: u32 = 0;
    successes: u32 = 0;
    probes: u32 = 0;
    opened: time.Duration = .{};
    changed: time.Duration = .{};
};

const BREAKER_KEYS: u64 = 0;
const BREAKER_REFUSED: u64 = 1;
const BREAKER_OPENED: u64 = 2;

const BREAKER: live.Kind = .{
    name = "circuit breaker",
    numbers = .{ .{ name = "keys", bound = .evicts }, .{ name = "refused" }, .{ name = "opened" } },
};

pub const Breaker.create := fn(
    name: String,
    options: BreakerOptions = .{},
    site: meta.Location = meta.caller(),
) -> Breaker
requires options.failures_max > 0 and options.successes_needed > 0 and options.probes_max > 0
{
    let object := context.live.open(&BREAKER, name, site);
    context.live.capacity_set(object, BREAKER_KEYS, KEYS_MAX);
    return .{ options, object };
};

#resource.Release
pub const Breaker.close := fn(breaker: *mut Breaker, site: meta.Location = meta.caller()) {
    context.live.close(breaker.object, site);
};

const Breaker.find := fn(breaker: *mut Breaker, key: String) -> ?*mut Circuit {
    return breaker.find_fitted(key_fit(key));
};

/// `find` for a key that `key_fit` has made.
const Breaker.find_fitted := fn(breaker: *mut Breaker, known: String) -> ?*mut Circuit {
    for index in 0 .. breaker.circuit_count {
        if breaker.circuits[index].key.name() == known {
            return .some(&mut breaker.circuits[index]);
        }
    }
    return .none;
};

/// The key's circuit, a closed one if it is new, or `.none` when none of `KEYS_MAX` others is closed.
const Breaker.circuit := fn(breaker: *mut Breaker, key: String, now: time.Duration) -> ?*mut Circuit {
    let known := key_fit(key);
    if let .some(found) := breaker.find_fitted(known) {
        return .some(found);
    }
    let mut place: ?u64 = .none;
    if breaker.circuit_count < KEYS_MAX {
        place = .some(breaker.circuit_count);
        breaker.circuit_count += 1;
        context.live.set(breaker.object, BREAKER_KEYS, breaker.circuit_count);
    } else {
        // One that is not closed is what the breaker is for, so only a closed one gives up its place.
        for index in 0 .. KEYS_MAX {
            let circuit := &breaker.circuits[index];
            if circuit.state != .closed {
                continue;
            }
            if let .some(best) := place and breaker.circuits[best].changed <= circuit.changed {
                continue;
            }
            place = .some(index);
        }
    }
    let .some(index) := place else {
        return .none;
    };
    breaker.circuits[index] = .{ key = Key.create(known), changed = now };
    return .some(&mut breaker.circuits[index]);
};

/// The state now, after the time an open one or a lost probe waits for.
const Circuit.resolve := fn(circuit: *mut Circuit, options: *BreakerOptions, now: time.Duration) -> BreakerState {
    if circuit.state == .open and now - circuit.opened >= options.open_for {
        circuit.state = .probing;
        circuit.probes = 0;
        circuit.successes = 0;
        circuit.changed = now;
        log.info("circuit breaker probes", .{ key = circuit.key.name() });
    } else if circuit.state == .probing and now - circuit.changed >= options.open_for {
        // A probe nobody reported on for as long is lost, and another one may go.
        circuit.probes = 0;
    }
    return circuit.state;
};

/// Whether a call to `key` may go. One that went is reported with `record`. A new key is let through even when
/// `KEYS_MAX` others are down: refusing it would be the outage a breaker contains.
pub const Breaker.allows := fn(breaker: *mut Breaker, key: String) -> b8 {
    let now := context.clock.elapsed();
    let .some(circuit) := breaker.circuit(key, now) else {
        if let .some(unwatched) := breaker.crowd.add(now) {
            log.warn("circuit breaker has every key open", .{ key, keys = KEYS_MAX, unwatched });
        }
        return true;
    };
    let goes := switch circuit.resolve(&breaker.options, now) {
        case .closed: { true };
        case .open: { false };
        case .probing: { circuit.probes < breaker.options.probes_max };
    };
    if not goes {
        context.live.add(breaker.object, BREAKER_REFUSED);
    } else if circuit.state == .probing {
        circuit.probes += 1;
        circuit.changed = now;
    }
    return goes;
};

/// How a call that `allows` let go ended.
pub const Breaker.record := fn(breaker: *mut Breaker, key: String, has_succeeded: b8) {
    let .some(circuit) := breaker.find(key) else {
        return;
    };
    let now := context.clock.elapsed();
    let options := &breaker.options;
    circuit.changed = now;
    if has_succeeded {
        if circuit.state == .closed {
            circuit.failures = 0;
        } else if circuit.state == .probing {
            circuit.successes += 1;
            circuit.probes = math.max(circuit.probes, 1) - 1;
            if circuit.successes >= options.successes_needed {
                circuit.state = .closed;
                circuit.failures = 0;
                log.info("circuit breaker closed", .{ key });
            }
        }
        return;
    }
    circuit.failures = math.add_saturate(circuit.failures, 1);
    if circuit.state == .closed and circuit.failures < options.failures_max {
        return;
    }
    if circuit.state != .open {
        circuit.state = .open;
        context.live.add(breaker.object, BREAKER_OPENED);
        log.warn("circuit breaker opened", .{ key, failures = circuit.failures, open_for = options.open_for });
    }
    // Also for a call that was under way when it opened: the quiet starts with the last failure.
    circuit.opened = now;
};

pub const Breaker.state := fn(breaker: *mut Breaker, key: String) -> BreakerState {
    let .some(circuit) := breaker.find(key) else {
        return .closed;
    };
    return circuit.resolve(&breaker.options, context.clock.elapsed());
};

/// What one key of a breaker stands at.
pub const BreakerKey := struct {
    name: String;
    state: BreakerState;
    failures: u32;
};

/// The key at `index` of `circuit_count`.
pub const Breaker.key_at := fn(breaker: *mut Breaker, index: u64) -> BreakerKey {
    let circuit := &mut breaker.circuits[index];
    let state := circuit.resolve(&breaker.options, context.clock.elapsed());
    return .{ name = circuit.key.name(), state, failures = circuit.failures };
};

pub const ReconnectOptions := struct {
    backoff: Backoff = .{ base = time.milliseconds(500) };
    /// `.none` tries for ever.
    attempts_max: ?u32 = .none;
};

/// When to connect again after a connection dropped. It holds no connection and reads no clock.
pub const Reconnect := struct {
    options: ReconnectOptions = .{};
    /// How many tries were scheduled since the last one that held.
    attempts: u32 = 0;
    /// When the next one is due, `.none` while nothing waits.
    retry_at: ?time.Duration = .none;
};

pub const Exhausted := union {
    /// All of this many tries are used up.
    exhausted: u32;
};

/// Schedules the next try, after the backoff's wait or after `wait` where the server named one.
pub const Reconnect.dropped := fn(
    reconnect: *mut Reconnect,
    now: time.Duration,
    wait: ?time.Duration = .none,
) -> Result(void, Exhausted) {
    if let .some(most) := reconnect.options.attempts_max and reconnect.attempts >= most {
        return .error(.exhausted(most));
    }
    let delay := switch wait {
        case .some(named): { named };
        case .none: { reconnect.options.backoff.delay(reconnect.attempts) };
    };
    reconnect.retry_at = .some(now.add_saturate(delay));
    reconnect.attempts += 1;
};

pub const Reconnect.is_due := fn(reconnect: *Reconnect, now: time.Duration) -> b8 {
    return switch reconnect.retry_at {
        case .some(at): { now >= at };
        case .none: { false };
    };
};

/// Zero when it is due or nothing waits.
pub const Reconnect.remaining := fn(reconnect: *Reconnect, now: time.Duration) -> time.Duration {
    return longer(reconnect.retry_at.or(now) - now, ZERO);
};

pub const Reconnect.connected := fn(reconnect: *mut Reconnect) {
    reconnect.attempts = 0;
    reconnect.retry_at = .none;
};

pub const RestartOptions := struct {
    /// How many restarts one `window` takes. A crash past that is one that restarting does not cure.
    restarts_max: u32 = 5;
    window: time.Duration = time.seconds(60);
    backoff: Backoff = .{ base = time.milliseconds(500) };
};

/// Whether to start a program again that crashed. `std/crash` asks it with the time of day, since it has to outlive the
/// process.
pub const Restart := struct {
    options: RestartOptions = .{};
    restarts: u32 = 0;
    window_start: time.Instant = time.EPOCH;
};

/// The wait before the restart it grants, or `.none` when the window's restarts are used up.
pub const Restart.next := fn(restart: *mut Restart, now: time.Instant) -> ?time.Duration {
    let is_old := now < restart.window_start or now - restart.window_start >= restart.options.window;
    if restart.restarts == 0 or is_old {
        restart.restarts = 0;
        restart.window_start = now;
    }
    if restart.restarts >= restart.options.restarts_max {
        return .none;
    }
    restart.restarts += 1;
    return .some(restart.options.backoff.delay(restart.restarts - 1));
};
