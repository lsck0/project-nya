//! A write sent twice happens once: a client that never heard the answer sends the request again under the same
//! `Idempotency-Key`, and gets the first answer.
//!
//! ```nya
//! #http.Route.{ method = .post, path = "/payments", request = PaymentNew, statuses = .{ .created } }
//! #auth.SignedIn.{}
//! #http.Once.{}
//! const payment_create := fn(exchange: *mut http.Exchange, input: PaymentNew) -> Result(http.Status, error.Error) { }
//! ```
//!
//! Every caller has keys of its own, so the tag stands below the one that decides who calls, or the build fails. The
//! requirements below it are asked for a kept answer too: whoever lost a right since gets the refusal and not the answer.
//!
//! What ran is known by its key and its status for as long as `StoreOptions.keep` says, and a second try in that time does
//! not run it again; only a body past `StoreOptions.body_bytes_max` goes missing from the second answer, which says so in
//! `Idempotency-Body: omitted`. What never reached the handler, or told the client to come back in another state, a 401,
//! 403, 408, 425, 429 or a 5xx, counts as not run, and the next try runs.
//!
//! A full store without `durable` lets go of the oldest answer of a route whose key is optional, and a retry of that one
//! does run again. An answer of a route with `is_required` always stays its time, and where a store holds nothing else a
//! new key is refused with a 503. So what must not happen twice has `is_required`, and more than `keys_max` of it within
//! `keep` need `durable`. Where strangers may call such a route, enough of them fill the store for everybody who
//! shares it, so give it a store of its own or `durable`.
//!
//! The answers are kept in memory; `std/http/table` keeps them in the database the handler writes to, in the same
//! transaction, so a crash between the write and the answer cannot run it twice either. There a refusal of any kind undoes
//! what the handler wrote.
scope idempotency;

const arena := scope "std/arena";
const error := scope "std/error";
const guard := scope "std/http/guard";
const hash := scope "std/crypto/hash";
const http := scope "std/http";
const live := scope "std/live";
const log := scope "std/log";
const memories := scope "std/memory";
const meta := scope "std/meta";
const route := scope "std/http/route";
const share := scope "std/http/share";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";
const .{ secret } := scope "std/text";

pub const KEY_HEADER := "Idempotency-Key";
/// The field of an HTML form that stands for the header, which a form cannot set.
pub const KEY_FIELD := "idempotency-key";
pub const KEY_BYTES_MAX: u64 = 199;
const LOCATION_BYTES_MAX: u64 = 1024;
const CALLER_BYTES_MAX: u64 = 64;

const Digest := hash.Digest(hash.SHA256_BYTES);

pub const Once := struct {
    /// For a write that must not happen twice while its answer is kept: refuses a request without a key, and its answers
    /// are never let go before `StoreOptions.keep`.
    is_required: b8 = false;
};

pub const Once.Given := void;

/// Two requests are the same one only if their bodies are.
pub const Once.Takes := route.Body;

pub const Once.decides_caller: b8 = false;

pub const Once.check := fn(_: *Once, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let .some(tagged) := meta.tag_find(target, route.Route) else {
        return .{};
    };
    let message := if tagged.method.is_safe() {
        f"{tagged.method.name()} changes nothing, so it may happen twice"
    } else if not route.is_caller_decided(target, Once) {
        "nothing above it decides who calls, and one caller's answer would go to another: put it below `#auth.SignedIn` or `#http.Anyone`"
    } else {
        return .{};
    };
    return meta.refused(target.span, message);
};

pub const Once.statuses := fn(_: *Once) -> Slice(*http.Status) {
    return .{ .bad_request, .conflict, .unprocessable_content, .too_many_requests, .service_unavailable };
};

/// What an exchange that runs under a key holds, attached to it.
const Claim := struct {
    store: Store;
    place: u64;
    /// Of the place when it was taken, so nothing is written to one that became somebody else's.
    generation: u64;
    request: Fingerprint;
};

pub const Once.meet := fn(
    once: *Once,
    exchange: *mut http.Exchange,
    body: route.Body,
) -> Result(route.Met(void), error.Error) {
    let .some(store) := guard.once_store(exchange) else {
        return .error(error.create(.once_store_missing, "no `Services.once`: this route cannot keep its answers"));
    };
    let key := switch key_read(exchange) {
        case .value(key): { key };
        case .error(.malformed): {
            let detail := f"an Idempotency-Key is 1 to {KEY_BYTES_MAX} printable characters without a space";
            return .value(route.refuse(exchange, .bad_request, detail));
        };
        case .error(.out_of_memory): {
            return .error(error.create(.out_of_memory, "no memory is left"));
        };
    };
    if key == "" {
        if once.is_required {
            return .value(route.refuse(exchange, .bad_request, "this route needs an Idempotency-Key"));
        }
        return .value(.given(.{}));
    }
    let request := Fingerprint.of(exchange, key, body.bytes);
    let asked := Asked.{
        route = exchange.route,
        caller = Caller.of(route.caller_key(exchange)),
        is_required = once.is_required,
    };
    return switch store.claim(&request, &asked, exchange.now) {
        case .fresh(place): { store.begin(
            exchange,
            .{ store, place = place.index, generation = place.generation, request },
        ) };
        case .answered(place): { store.replay(exchange, place) };
        case .running: {
            let detail := "a request with this Idempotency-Key is still running";
            .value(route.refuse(exchange, .conflict, detail, .{ retry_after = .some(time.seconds(1)) }))
        };
        case .other_request: { .value(refuse_reuse(exchange)) };
        case .caller_full(wait): {
            store.full_answer(exchange, &request, .too_many_requests, "you hold too many Idempotency-Keys", wait)
        };
        case .full(wait): {
            store.full_answer(exchange, &request, .service_unavailable, "no new Idempotency-Key can be kept now", wait)
        };
    };
};

const refuse_reuse := fn(exchange: *mut http.Exchange) -> route.Met(void) {
    return route.refuse(exchange, .unprocessable_content, "this Idempotency-Key was used for another request");
};

pub const Once.finish := fn(_: *Once, exchange: *mut http.Exchange, status: http.Status) -> http.Status {
    let .some(claim) := exchange.attached(Claim) else {
        return status;
    };
    return claim.store.settle(exchange, claim, status);
};

/// The header, or else the field of a form. "" for a client that did not ask.
const key_read := fn(exchange: *http.Exchange) -> Result(String, union { malformed; out_of_memory; }) {
    let request := exchange.request;
    if request.headers.count_of(KEY_HEADER) > 1 {
        return .error(.malformed);
    }
    let mut key := request.header(KEY_HEADER).or("");
    if key == "" and request.media_type is .some(.form) {
        key = switch request.form(exchange.memory, KEY_FIELD) {
            case .value(found): { found.or("") };
            case .error(.out_of_memory): {
                return .error(.out_of_memory);
            };
            case .error(_): {
                return .error(.malformed);
            };
        };
    }
    if key.count > KEY_BYTES_MAX {
        return .error(.malformed);
    }
    for byte in key.bytes() {
        if *byte < 0x21 or *byte > 0x7E {
            return .error(.malformed);
        }
    }
    return .value(key);
};

/// What tells one request from another, hashed, so no key and no body stays in the store's index.
pub const Fingerprint := struct {
    caller: Digest;
    /// The caller and its key.
    key: Digest;
    /// All the client sent that a handler may read: method, path, query, media type and body.
    content: Digest;
};

const Fingerprint.of := fn(exchange: *http.Exchange, key: String, body: Slice(*u8)) -> Fingerprint {
    let request := exchange.request;
    let caller := route.caller_key(exchange);
    let mut content := hash.Sha256.create();
    let media_type := request.media_type.map(fn(media_type) media_type.essence()).or("");
    // A line break is in none of the parts before the body, so no two requests write the same bytes.
    content.write(f"{request.method.name()}\n{request.target}\n{media_type}\n".bytes());
    content.write(body);
    return .{
        caller = hash.sha256(caller.bytes()),
        key = hash.sha256(f"{caller}\n{key}".bytes()),
        content = content.finish(),
    };
};

// The store.

const State := enum u8 {
    empty;
    running;
    answered;
};

/// Who asked, for the log.
const Caller := struct {
    bytes: u8[CALLER_BYTES_MAX] = .{};
    count: u64 = 0;
};

const Caller.of := fn(name: String) -> Caller {
    let mut caller: Caller = .{};
    let words := text.truncate(name, CALLER_BYTES_MAX);
    memories.copy(caller.bytes[0 .. words.count], words.bytes());
    caller.count = words.count;
    return caller;
};

const Caller.name := fn(caller: *Caller) -> String {
    return .{ start = &caller.bytes[0], count = caller.count };
};

/// What a place is taken for.
const Asked := struct {
    /// The route's path, which lives as long as the program.
    route: String = "";
    caller: Caller = .{};
    is_required: b8 = false;
};

const Kept := struct {
    state: State = .empty;
    generation: u64 = 0;
    /// Who holds it, as `share.Shares` counts.
    holder: u64 = 0;
    asked: Asked = .{};
    key: Digest = .{ bytes = .{} };
    content: Digest = .{ bytes = .{} };
    since: time.Instant = time.EPOCH;
    /// The next place of the same holder, newest first.
    holder_next: ?u64 = .none;
    /// The answered places in the order they were kept: the one kept just before this, and the one just after.
    older: ?u64 = .none;
    newer: ?u64 = .none;
    /// The next free place.
    free_next: ?u64 = .none;
    status: http.Status = .ok;
    media_type: ?http.MediaType = .none;
    is_whole: b8 = true;
    location: Slice(*mut u8) = .{};
    location_count: u64 = 0;
    body: Slice(*mut u8) = .{};
    body_count: u64 = 0;
};

/// Maps a hash code to a place of the table, by open addressing over twice as many slots as places, so a search ends soon.
/// The table's lock guards it.
const Index := struct {
    /// The place that stands in a slot, `.none` where it is free.
    slots: Slice(*mut ?u64);
};

/// The place stored under `code` that `is_match` accepts.
const Index.find := fn(index: *Index, code: u64, $is_match: fn(place: u64) -> b8) -> ?u64 {
    let count := index.slots.count;
    let mut slot := code % count;
    while let .some(place) := index.slots[slot] limit iterations count {
        if is_match(place) {
            return .some(place);
        }
        slot = (slot + 1) % count;
    }
    return .none;
};

/// The slot where exactly `place` stands.
const Index.slot_find := fn(index: *Index, code: u64, place: u64) -> ?u64 {
    let count := index.slots.count;
    let mut slot := code % count;
    while let .some(stored) := index.slots[slot] limit iterations count {
        if stored == place {
            return .some(slot);
        }
        slot = (slot + 1) % count;
    }
    return .none;
};

const Index.insert := fn(index: *mut Index, code: u64, place: u64) {
    let count := index.slots.count;
    let mut slot := code % count;
    while index.slots[slot] is .some(_) limit iterations count {
        slot = (slot + 1) % count;
    }
    index.slots[slot] = .some(place);
};

/// Puts `after` where `before` stood, which has the same hash.
const Index.replace := fn(index: *mut Index, code: u64, before: u64, after: u64) {
    let .some(slot) := index.slot_find(code, before) else {
        return;
    };
    index.slots[slot] = .some(after);
};

/// Takes `place` out. `code_of` tells the code of any other place stored, so that those behind it move up and a search
/// still finds them without a gap.
const Index.remove := fn(index: *mut Index, code: u64, place: u64, $code_of: fn(place: u64) -> u64) {
    let count := index.slots.count;
    let .some(first) := index.slot_find(code, place) else {
        return;
    };
    let mut hole := first;
    index.slots[hole] = .none;
    let mut next := (hole + 1) % count;
    while let .some(moved) := index.slots[next] limit iterations count {
        let home := code_of(moved) % count;
        let distance_now := (next + count - home) % count;
        let distance_hole := (next + count - hole) % count;
        if distance_now >= distance_hole {
            index.slots[hole] = index.slots[next];
            index.slots[next] = .none;
            hole = next;
        }
        next = (next + 1) % count;
    }
};

/// The places of one table, found by key, by holder, by age and by being free, none of them by a scan of all.
const Table := struct {
    places: Slice(*mut Kept);
    shares: share.Shares;
    /// Key to place.
    keys: Index;
    /// Holder to the newest of its places, the others following by `Kept.holder_next`.
    holders: Index;
    held: u64 = 0;
    /// The free places, one after the other by `Kept.free_next`.
    free_first: ?u64 = .none;
    /// The answered places by the time they were kept: the oldest expires first.
    answered_oldest: ?u64 = .none;
    answered_newest: ?u64 = .none;
    eviction_notice: share.Notice = .{};
};

/// The first eight bytes of a digest, which are as good a hash as all of them.
const key_hash := fn(key: *Digest) -> u64 {
    let mut word: u64 = 0;
    memories.copy(meta.bytes_mut(&mut word), key.bytes[0 .. 8]);
    return word;
};

const Table.place_find := fn(table: *Table, key: *Digest) -> ?u64 {
    let places := table.places;
    return table.keys.find(key_hash(key), fn[places, key](place) places[place].key == *key);
};

const Table.holder_find := fn(table: *Table, holder: u64) -> ?u64 {
    let places := table.places;
    return table.holders.find(holder, fn[places, holder](place) places[place].holder == holder);
};

/// Makes a place found by its key and by its holder.
const Table.place_link := fn(table: *mut Table, index: u64) {
    let kept := &mut table.places[index];
    table.keys.insert(key_hash(&kept.key), index);
    let head := table.holder_find(kept.holder);
    kept.holder_next = head;
    let .some(before) := head else {
        table.holders.insert(kept.holder, index);
        return;
    };
    table.holders.replace(kept.holder, before, index);
};

const Table.place_unlink := fn(table: *mut Table, index: u64) {
    let places := table.places;
    let kept := &places[index];
    table.keys.remove(key_hash(&kept.key), index, fn[places](place) key_hash(&places[place].key));
    let .some(head) := table.holder_find(kept.holder) else {
        return;
    };
    if head == index {
        let .some(following) := kept.holder_next else {
            table.holders.remove(kept.holder, index, fn[places](place) places[place].holder);
            return;
        };
        table.holders.replace(kept.holder, index, following);
        return;
    }
    let mut before := head;
    while let .some(following) := places[before].holder_next limit iterations places.count {
        if following == index {
            places[before].holder_next = kept.holder_next;
            return;
        }
        before = following;
    }
};

const Table.answered_append := fn(table: *mut Table, index: u64) {
    let kept := &mut table.places[index];
    kept.older = table.answered_newest;
    kept.newer = .none;
    if let .some(newest) := table.answered_newest {
        table.places[newest].newer = .some(index);
    } else {
        table.answered_oldest = .some(index);
    }
    table.answered_newest = .some(index);
};

const Table.answered_unlink := fn(table: *mut Table, index: u64) {
    let kept := &mut table.places[index];
    if let .some(older) := kept.older {
        table.places[older].newer = kept.newer;
    } else {
        table.answered_oldest = kept.newer;
    }
    if let .some(newer) := kept.newer {
        table.places[newer].older = kept.older;
    } else {
        table.answered_newest = kept.older;
    }
    kept.older = .none;
    kept.newer = .none;
};

const Table.free_take := fn(table: *mut Table) -> ?u64 {
    let .some(index) := table.free_first else {
        return .none;
    };
    table.free_first = table.places[index].free_next;
    return .some(index);
};

/// Lets go of the answers kept for `keep`. What still runs stays however long it takes, or a retry would run beside it.
const Table.answers_expire := fn(table: *mut Table, now: time.Instant, keep: time.Duration) {
    while let .some(index) := table.answered_oldest limit iterations table.places.count {
        if now - table.places[index].since < keep {
            return;
        }
        table.release(index);
    }
};

const Table.release := fn(table: *mut Table, index: u64) {
    let kept := &mut table.places[index];
    if kept.state == .empty {
        return;
    }
    if kept.state == .answered {
        table.answered_unlink(index);
    }
    table.place_unlink(index);
    table.shares.remove(kept.holder);
    table.held -= 1;
    kept.state = .empty;
    kept.generation += 1;
    kept.free_next = table.free_first;
    table.free_first = .some(index);
};

/// What is kept of an answer. No other header is, and no cookie above all: the first answer set it, and who sends the key
/// again has to have it already.
pub const Answer := struct {
    status: http.Status;
    media_type: ?http.MediaType;
    location: String = "";
    #secret
    body: Slice(*u8) = .{};
    /// Whether the first answer had no more than this.
    is_whole: b8 = true;
};

/// Keeps answers where a restart leaves them, for `StoreOptions.durable`. Every function runs on the thread of the
/// request, and `end` follows each `begin` that gave `.none`.
pub const Durable := struct {
    state: meta.Any;
    /// The answer kept for the request, its bytes in the exchange's memory.
    find: fn(state: meta.Any, exchange: *mut http.Exchange, request: *Fingerprint) -> Result(?Found, error.Error);
    /// `find`, and where it finds nothing, begins the transaction the handler's writes belong to.
    begin: fn(state: meta.Any, exchange: *mut http.Exchange, request: *Fingerprint) -> Result(?Found, error.Error);
    /// Commits the answer, with the handler's writes or, unless `keeps_writes`, once they are undone. `.none` undoes them
    /// and keeps nothing. An error is a commit that did not happen.
    end: fn(
        state: meta.Any,
        exchange: *mut http.Exchange,
        request: *Fingerprint,
        answer: ?Answer,
        keeps_writes: b8,
    ) -> Result(void, error.Error);
};

pub const Found := union {
    answer: Answer;
    /// The key belongs to another request.
    other_request;
};

pub const StoreOptions := struct {
    name: String = "http once";
    /// How long an answer is kept, and so how long a client may try again.
    keep: time.Duration = time.seconds(300);
    /// Past it the oldest answer of the caller that holds most is let go before its time, with a warning in the log that
    /// names the route and the caller: what it answered would run again. One of a route with `is_required` stays instead,
    /// and a new key is refused where nothing else is left. With `durable` any may go, since that keeps it all the same.
    keys_max: u64 = 4096;
    /// How many of them one caller may hold. Past it that caller is told 429, and with `durable` its oldest goes.
    keys_per_caller: u64 = 64;
    /// Of a larger answer the status is kept and the body not. Memory is taken as answers come.
    body_bytes_max: u64 = 2048;
    durable: ?Durable = .none;
};

const Shared := struct {
    options: StoreOptions;
    table: thread.Mutex(Table);
};

const KEYS: u64 = 0;
const KEPT: u64 = 1;
const REPLAYED: u64 = 2;
const REFUSED: u64 = 3;
const CUT: u64 = 4;
const EVICTED: u64 = 5;
const STORE: live.Kind = .{
    name = "http once store",
    numbers = .{
        .{ name = "keys" },
        .{ name = "kept" },
        .{ name = "replayed" },
        .{ name = "refused" },
        .{ name = "kept without body" },
        .{ name = "evicted" },
    },
};

/// The answers of a server, shared by its workers. It lives in the `context.allocator` of `create`.
@synchronizes
pub const Store := struct {
    shared: *Shared;
    object: live.Object;
};

pub const Store.create := fn(
    options: StoreOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Store, error.Error)
requires options.keys_max > 0 and options.keys_per_caller > 0 and options.body_bytes_max > 0
    and options.keep > time.seconds(0)
{
    let memory := context.allocator;
    let places := memory.push_slice(Kept, options.keys_max, site)!;
    // Left unwritten, so that a page of them costs memory once an answer lies there.
    let bodies := memory.push_uninitialized(u8, options.keys_max * options.body_bytes_max, site)!;
    let locations := memory.push_uninitialized(u8, options.keys_max * LOCATION_BYTES_MAX, site)!;
    for index in 0 .. places.count {
        places[index] = .{
            body = bodies[index * options.body_bytes_max .. (index + 1) * options.body_bytes_max],
            location = locations[index * LOCATION_BYTES_MAX .. (index + 1) * LOCATION_BYTES_MAX],
            free_next = if index + 1 < places.count { .some(index + 1) } else { .none },
        };
    }
    let shares := share.Shares.create(memory, options.keys_max, site)!;
    let keys: Index = .{ slots = memory.push_slice(?u64, options.keys_max * 2, site)! };
    let holders: Index = .{ slots = memory.push_slice(?u64, options.keys_max * 2, site)! };
    let shared := memory.push(Shared, site)!;
    let first: Table = .{ places, shares, keys, holders, free_first = .some(0) };
    let table := thread.Mutex.create(Table, first, .{ name = "http once store" }, site)!;
    *shared = .{ options, table };
    let object := context.live.open(&STORE, options.name, site);
    context.live.capacity_set(object, KEYS, options.keys_max);
    return .value(.{ shared, object });
};

#resource.Release
pub const Store.close := fn(store: Store, site: meta.Location = meta.caller()) {
    if context.live.close(store.object, site) {
        store.shared.table.destroy();
    }
};

const Place := struct {
    index: u64;
    generation: u64;
};

const Claimed := union {
    fresh: Place;
    answered: Place;
    running;
    other_request;
    /// The caller holds all it may, and how long until its first key expires.
    caller_full: time.Duration;
    /// No place is left and none may be taken, and when to come back.
    full: time.Duration;
};

/// An answer that made room, and how many before it were not logged.
const Evicted := struct {
    asked: Asked;
    unsaid: ?u64;
};

/// Finds the key, or takes a place for it. A clock that went back keeps a key longer.
const Store.claim := fn(store: Store, request: *Fingerprint, asked: *Asked, now: time.Instant) -> Claimed {
    let options := &store.shared.options;
    let mut claimed: Claimed = .running;
    let mut held: u64 = 0;
    let mut evicted: ?Evicted = .none;
    store.shared.table.locked(
        fn[options, request, asked, now, mut claimed, mut held, mut evicted](table) {
            claimed = table.claim(request, asked, options, now, &mut evicted);
            held = table.held;
        },
    );
    context.live.set(store.object, KEYS, held);
    if let .some(gone) := &evicted {
        @trace("http.once_evict") {
            context.live.add(store.object, EVICTED);
            log.count("http.once_evicted", 1);
            if options.durable is .none and let .some(unsaid) := gone.unsaid {
                log.warn(
                    "an answer was let go before its time, and a retry of it runs again",
                    .{ route = gone.asked.route, caller = gone.asked.caller.name(), held, unsaid },
                );
            }
        }
    }
    return claimed;
};

/// What the oldest place of a holder is, and which of its answers goes first.
const Own := struct {
    oldest: time.Instant;
    answered: ?u64;
};

const Table.own_find := fn(table: *Table, holder: u64, now: time.Instant) -> Own {
    let places := table.places;
    let mut own: Own = .{ oldest = now, answered = .none };
    let mut cursor := table.holder_find(holder);
    while let .some(index) := cursor limit iterations places.count {
        let kept := &places[index];
        if kept.since < own.oldest {
            own.oldest = kept.since;
        }
        let is_older := own.answered.map(fn[places, kept](known) kept.since < places[known].since).or(true);
        if kept.state == .answered and is_older {
            own.answered = .some(index);
        }
        cursor = kept.holder_next;
    }
    return own;
};

/// When to come back to a table where every place is a request that still runs or an answer that has to stay.
const Table.full_wait := fn(table: *Table, now: time.Instant, keep: time.Duration) -> time.Duration {
    let mut oldest := now;
    let mut is_any_running := false;
    for index in 0 .. table.places.count {
        let kept := &table.places[index];
        if kept.state == .empty {
            continue;
        }
        is_any_running = is_any_running or kept.state == .running;
        if kept.since < oldest {
            oldest = kept.since;
        }
    }
    return if is_any_running { time.seconds(1) } else { oldest + keep - now };
};

const Table.claim := fn(
    table: *mut Table,
    request: *Fingerprint,
    asked: *Asked,
    options: *StoreOptions,
    now: time.Instant,
    evicted: *mut ?Evicted,
) -> Claimed {
    table.answers_expire(now, options.keep);
    if let .some(index) := table.place_find(&request.key) {
        let kept := &table.places[index];
        if kept.state == .running {
            return .running;
        }
        if kept.content != request.content {
            return .other_request;
        }
        return .answered(.{ index, generation = kept.generation });
    }

    let holder := table.shares.holder_of(request.caller.bytes[..]);
    if table.shares.count(holder) >= options.keys_per_caller {
        let own := table.own_find(holder, now);
        // The durable store answers for a key that is let go here, so only what still runs holds a place.
        let .some(index) := own.answered else {
            return .caller_full(own.oldest + options.keep - now);
        };
        if options.durable is .none {
            return .caller_full(own.oldest + options.keep - now);
        }
        table.release(index);
    }
    let mut free := table.free_take();
    if free is .none {
        let places := table.places;
        let given_up := table.shares.given_up(
            places.count,
            holder,
            fn[places, options](index) {
                let kept := &places[index];
                let has_to_stay := kept.asked.is_required and options.durable is .none;
                return if kept.state == .answered and not has_to_stay {
                    .some(share.Held.{ holder = kept.holder, since = (kept.since - time.EPOCH).nanoseconds() })
                } else {
                    .none
                };
            },
        );
        if let .some(index) := given_up {
            *evicted = .some(.{ asked = places[index].asked, unsaid = table.eviction_notice.take() });
            table.release(index);
            free = table.free_take();
        }
    }
    let .some(index) := free else {
        return .full(table.full_wait(now, options.keep));
    };
    let kept := &mut table.places[index];
    kept.state = .running;
    kept.holder = holder;
    kept.asked = *asked;
    kept.key = request.key;
    kept.content = request.content;
    kept.since = now;
    table.place_link(index);
    table.shares.add(holder);
    table.held += 1;
    return .fresh(.{ index, generation = kept.generation });
};

const Store.begin := fn(
    store: Store,
    exchange: *mut http.Exchange,
    claim: Claim,
) -> Result(route.Met(void), error.Error) {
    if let .some(durable) := store.shared.options.durable {
        let found := switch durable.begin(durable.state, exchange, &claim.request) {
            case .value(found): { found };
            case .error(failure): {
                store.drop(&claim);
                return .value(store_unavailable(exchange, failure));
            };
        };
        if let .some(before) := found {
            return .value(store.found_answer(exchange, &claim, before));
        }
    }
    if exchange.attach(claim) is .error(_) {
        store.drop(&claim);
        if let .some(durable) := store.shared.options.durable {
            _ = durable.end(durable.state, exchange, &claim.request, .none, false);
        }
        return .error(error.create(.out_of_memory, "no memory is left"));
    }
    return .value(.given(.{}));
};

const store_unavailable := fn(exchange: *mut http.Exchange, failure: error.Error) -> route.Met(void) {
    let detail := "the answers to earlier requests cannot be read now; try again with the same Idempotency-Key";
    return route.refuse(exchange, .service_unavailable, detail, .{ reason = f"{failure}" });
};

/// The durable store knew the key and memory did not, as after a restart.
const Store.found_answer := fn(
    store: Store,
    exchange: *mut http.Exchange,
    claim: *Claim,
    found: Found,
) -> route.Met(void) {
    switch found {
        case .other_request: {
            store.drop(claim);
            return refuse_reuse(exchange);
        };
        case .answer(answer): {
            store.keep(claim, answer, exchange.now);
            return store.answer_write(exchange, answer);
        };
    }
};

const Store.full_answer := fn(
    store: Store,
    exchange: *mut http.Exchange,
    request: *Fingerprint,
    status: http.Status,
    detail: String,
    wait: time.Duration,
) -> Result(route.Met(void), error.Error) {
    if let .some(durable) := store.shared.options.durable {
        switch durable.find(durable.state, exchange, request) {
            case .value(.some(.answer(answer))): {
                return .value(store.answer_write(exchange, answer));
            };
            case .value(.some(.other_request)): {
                return .value(refuse_reuse(exchange));
            };
            case .value(.none): {};
            case .error(failure): {
                return .value(store_unavailable(exchange, failure));
            };
        }
    }
    context.live.add(store.object, REFUSED);
    log.count("http.once_refused", 1);
    return .value(route.refuse(exchange, status, detail, .{ retry_after = .some(wait) }));
};

/// Copies the kept answer out under the lock, since its place is another key's once it expires.
const Store.replay := fn(
    store: Store,
    exchange: *mut http.Exchange,
    place: Place,
) -> Result(route.Met(void), error.Error) {
    let memory := exchange.memory;
    let mut copied: Result(?Answer, arena.OutOfMemory) = .value(.none);
    store.shared.table.locked(
        fn[place, memory, mut copied](table) {
            let kept := &table.places[place.index];
            if kept.generation == place.generation {
                copied = answer_of(kept, memory);
            }
        },
    );
    let .some(answer) := copied! else {
        let detail := "the answer kept for this Idempotency-Key just expired";
        return .value(route.refuse(exchange, .conflict, detail, .{ retry_after = .some(time.seconds(1)) }));
    };
    return .value(store.answer_write(exchange, answer));
};

const answer_of := fn(kept: *Kept, memory: *mut arena.Arena) -> Result(?Answer, arena.OutOfMemory) {
    let location: String = .{ start = kept.location.start, count = kept.location_count };
    return .value(
        .some(
            .{
                status = kept.status,
                media_type = kept.media_type,
                location = location.copy(memory)!,
                body = memory.copy(kept.body[0 .. kept.body_count])!,
                is_whole = kept.is_whole,
            },
        ),
    );
};

const Store.answer_write := fn(store: Store, exchange: *mut http.Exchange, answer: Answer) -> route.Met(void) {
    exchange.restart();
    if let .some(media_type) := answer.media_type {
        if let .error(failure) := exchange.response.view(answer.body, media_type) {
            return store_unavailable(exchange, failure);
        }
    }
    if answer.location != "" {
        route.header_put(exchange, "Location", answer.location);
    }
    route.header_put(exchange, "Idempotency-Replayed", "true");
    if not answer.is_whole {
        route.header_put(exchange, "Idempotency-Body", "omitted");
    }
    context.live.add(store.object, REPLAYED);
    log.count("http.replayed", 1);
    log.info("an answer was replayed", .{ request = exchange.id, route = exchange.route, status = answer.status });
    return .instead(answer.status);
};

/// Ends a request that ran.
const Store.settle := fn(
    store: Store,
    exchange: *mut http.Exchange,
    claim: *Claim,
    status: http.Status,
) -> http.Status {
    let options := &store.shared.options;
    let response := &exchange.response;
    let location := response.headers.find("Location").or("");
    let is_kept := route.is_settled(exchange, status);
    let mut answer := Answer.{ status, media_type = response.media_type, location, body = response.body };
    if response.body.count > options.body_bytes_max {
        answer.media_type = .none;
        answer.body = .{};
        answer.is_whole = false;
    }
    if location.count > LOCATION_BYTES_MAX {
        answer.location = "";
        answer.is_whole = false;
    }
    if is_kept and not answer.is_whole {
        context.live.add(store.object, CUT);
        let bytes := response.body.count;
        let bytes_max := options.body_bytes_max;
        log.warn(
            "an answer is too large to keep whole",
            .{ request = exchange.id, route = exchange.route, bytes, bytes_max },
        );
    }
    if let .some(durable) := options.durable {
        let kept: ?Answer = if is_kept { .some(answer) } else { .none };
        let keeps_writes := status.code() < 400;
        let committed := durable.end(durable.state, exchange, &claim.request, kept, keeps_writes);
        if let .error(failure) := committed {
            store.drop(claim);
            log.error("an answer could not be made durable", .{ request = exchange.id, reason = failure });
            return exchange.problem(
                .service_unavailable,
                "nothing was changed; try again with the same Idempotency-Key",
            );
        }
    }
    if is_kept {
        store.keep(claim, answer, exchange.now);
    } else {
        store.drop(claim);
    }
    return status;
};

const Store.keep := fn(store: Store, claim: *Claim, answer: Answer, now: time.Instant) {
    store.shared.table.locked(
        fn[claim, answer, now](table) {
            let kept := &mut table.places[claim.place];
            if kept.generation != claim.generation {
                return;
            }
            if kept.state == .answered {
                table.answered_unlink(claim.place);
            }
            kept.state = .answered;
            kept.since = now;
            table.answered_append(claim.place);
            kept.status = answer.status;
            kept.media_type = answer.media_type;
            // A durable store may hold more than this one was made for.
            let fits := answer.body.count <= kept.body.count and answer.location.count <= kept.location.count;
            kept.is_whole = answer.is_whole and fits;
            kept.location_count = if fits { answer.location.count } else { 0 };
            kept.body_count = if fits { answer.body.count } else { 0 };
            if fits {
                memories.copy(kept.location[0 .. kept.location_count], answer.location.bytes());
                memories.copy(kept.body[0 .. kept.body_count], answer.body);
            }
        },
    );
    context.live.add(store.object, KEPT);
};

const Store.drop := fn(store: Store, claim: *Claim) {
    let mut held: u64 = 0;
    store.shared.table.locked(
        fn[claim, mut held](table) {
            if table.places[claim.place].generation == claim.generation {
                table.release(claim.place);
            }
            held = table.held;
        },
    );
    context.live.set(store.object, KEYS, held);
};
