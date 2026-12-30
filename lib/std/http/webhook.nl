//! Deliveries another service sends, taken only from who holds its key.
//!
//! ```nya
//! const twitch := fn() -> ?*http.Sender { return context.state.twitch; };
//!
//! #http.Route.{ method = .post, path = "/hooks/twitch", statuses = .{ .no_content } }
//! #http.Webhook.{ sender = twitch }
//! const twitch_event := fn(exchange: *mut http.Exchange, delivery: http.Delivery) -> Result(http.Status, error.Error) { }
//! ```
//!
//! The signature is checked over the bytes as they arrived, before anything reads them. A client is told 401 and nothing
//! else; the log says which rule was broken.
//!
//! Senders sign the id, the timestamp and the body as one text with nothing between them, so whoever captured a delivery
//! can move digits from one to the next and the signature holds. So a delivery is known by the whole of what was signed,
//! which no such move changes, and the timestamp is judged as whole seconds, whatever number it became.
scope webhook;

const arena := scope "std/arena";
const convert := scope "std/convert";
const encoding := scope "std/encoding";
const error := scope "std/error";
const hash := scope "std/crypto/hash";
const http := scope "std/http";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const map := scope "std/map";
const memories := scope "std/memory";
const meta := scope "std/meta";
const route := scope "std/http/route";
const secrets := scope "std/crypto/secret";
const share := scope "std/http/share";
const signature := scope "std/crypto/signature";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";

pub const Proof := union {
    /// A shared secret over the id, the timestamp and the body, as Twitch sends.
    hmac_sha256: secrets.Sensitive;
    /// The sender's public key over the timestamp and the body, as Discord sends.
    ed25519: signature.PublicKey;
};

/// The rules of one sender. It outlives the server.
pub const Sender := struct {
    /// What the log calls it, and what keeps its deliveries apart from another sender's.
    name: String;
    proof: Proof;
    /// Carries the signature as hexadecimal digits.
    signature_header: String;
    /// What stands before the digits, `sha256=`.
    signature_prefix: String = "";
    /// Carries the timestamp, seconds since 1970 or RFC 3339. Without one nothing would bound how long a captured
    /// delivery can be sent again.
    timestamp_header: String;
    /// Carries the delivery's id, "" for a sender that names none.
    id_header: String = "";
    /// How far the sender's clock may be from this one, either way. Five minutes is what Twitch, Stripe and Discord
    /// document.
    tolerance: time.Duration = time.seconds(300);
    /// Remembers what came, so that a delivery sent twice runs once. `.none` says that running twice does no harm.
    deliveries: ?DeliveryStore;
};

/// A delivery that passed.
pub const Delivery := struct {
    sender: String;
    /// "" where the sender names none, or does not sign it, and then it proves nothing.
    id: String;
    sent: time.Instant;
};

pub const Webhook := struct {
    /// The sender's rules, `.none` while the program has no key for it, which refuses every delivery with a 503.
    sender: fn() -> ?*Sender;
};

pub const Webhook.Given := Delivery;

pub const Webhook.Takes := route.Body;

pub const Webhook.decides_caller: b8 = true;

pub const Webhook.statuses := fn(_: *Webhook) -> Slice(*http.Status) {
    return .{ .unauthorized, .service_unavailable, .no_content };
};

/// Attached while the handler runs, for `finish`.
const Pending := struct {
    store: DeliveryStore;
    keys: DeliveryKeys;
    expires: time.Instant;
};

pub const Webhook.meet := fn(
    webhook: *Webhook,
    exchange: *mut http.Exchange,
    body: route.Body,
) -> Result(route.Met(Delivery), error.Error) {
    let .some(sender) := webhook.sender() else {
        return .value(route.refuse(exchange, .service_unavailable, "not ready", .{ reason = "the sender has no key" }));
    };
    let verified := @trace("http.webhook") { verify(sender, exchange.request, body.bytes, exchange.now) };
    let checked := switch verified {
        case .value(checked): { checked };
        case .error(refusal): {
            let reason := f"{sender.name}: {refusal}";
            return .value(route.refuse(exchange, .unauthorized, "the signature does not hold", .{ reason }));
        };
    };
    let .some(store) := sender.deliveries else {
        return .value(.given(checked.delivery));
    };
    // One second more, since the timestamp is judged by whole ones.
    let expires := checked.delivery.sent + sender.tolerance + time.seconds(1);
    return switch store.claim(exchange, sender.name, checked.keys, expires)! {
        case .fresh: {
            if let .error(failure) := exchange.attach(Pending.{ store, keys = checked.keys, expires }) {
                // Nobody else would end it, and the sender's next try would find it running for ever.
                store.drop(checked.keys);
                return .error(failure);
            }
            .value(.given(checked.delivery))
        };
        case .seen: {
            // A success, or the sender would send it for ever.
            log.count("http.webhook_repeated", 1);
            log.info(
                "a delivery came again",
                .{ request = exchange.id, sender = sender.name, id = checked.delivery.id },
            );
            .value(.answered(.no_content))
        };
        case .running: {
            let options := route.RefuseOptions.{ reason = "it is still running", retry_after = .some(time.seconds(5)) };
            .value(route.refuse(exchange, .service_unavailable, "this delivery is running already", options))
        };
        case .full: {
            let options := route.RefuseOptions.{
                reason = "every delivery it holds is running",
                retry_after = .some(time.seconds(60)),
            };
            .value(route.refuse(exchange, .service_unavailable, "too many deliveries, send it again later", options))
        };
    };
};

/// Remembers a delivery only once the handler dealt with it: after a refusal of a requirement below, a 5xx, a status that
/// says to come back or a crash, the sender's next try runs.
pub const Webhook.finish := fn(_: *Webhook, exchange: *mut http.Exchange, status: http.Status) -> http.Status {
    if let .some(pending) := exchange.attached(Pending) {
        if route.is_settled(exchange, status) {
            pending.store.keep(exchange, pending.keys, pending.expires);
        } else {
            pending.store.drop(pending.keys);
        }
    }
    return status;
};

pub const Refusal := union {
    signature_missing;
    signature_malformed;
    timestamp_missing;
    timestamp_malformed;
    header_repeated;
    /// Another key, or a changed body.
    forged;
    /// Signed by the right key and outside the tolerance: an old capture, or a clock that is wrong.
    out_of_time;
    out_of_memory;
};

pub const Checked := struct {
    delivery: Delivery;
    keys: DeliveryKeys;
};

/// Whether the holder of the sender's key sent this request, about now.
pub const verify := fn(
    sender: *Sender,
    request: *http.Request,
    body: Slice(*u8),
    now: time.Instant,
) -> Result(Checked, Refusal) {
    let written := header_single(request, sender.signature_header)!.or_error(.signature_missing)!;
    let stamp := header_single(request, sender.timestamp_header)!.or_error(.timestamp_missing)!;
    let id := if sender.id_header == "" { "" } else { header_single(request, sender.id_header)!.or("") };
    let .some(digits) := text.strip_prefix(written, sender.signature_prefix) else {
        return .error(.signature_malformed);
    };
    let received := switch encoding.hex_decode(context.temporary, digits) {
        case .value(received): { received };
        case .error(.malformed(_)): {
            return .error(.signature_malformed);
        };
        case .error(.out_of_memory): {
            return .error(.out_of_memory);
        };
    };

    // What the sender signed is the id where it signs one, the timestamp and the body, which are hashed in these pieces.
    let told := if sender.proof is .hmac_sha256(_) { id } else { "" };
    if not proves(&sender.proof, .{ id = told, stamp, body }, received)! {
        return .error(.forged);
    }

    // In seconds, where no two times are too far apart to subtract.
    let second := timestamp_read(stamp).or_error(.timestamp_malformed)!;
    let drift := second - second_of(now);
    let tolerance := sender.tolerance.nanoseconds() / 1000000000;
    if drift > tolerance or drift < -tolerance {
        return .error(.out_of_time);
    }
    let sent := time.EPOCH + time.seconds(second);
    let delivery := Delivery.{ sender = sender.name, id = told, sent };
    return .value(.{ delivery, keys = DeliveryKeys.of(sender.name, .{ id = told, stamp, body }) });
};

/// What a sender signs, in its pieces: no copy of them side by side is made for a scheme that hashes them in turn.
const Signed := struct {
    id: String;
    stamp: String;
    body: Slice(*u8);
};

const proves := fn(proof: *Proof, signed: Signed, received: Slice(*u8)) -> Result(b8, Refusal) {
    return switch *proof {
        case .hmac_sha256(key): {
            if key.bytes.count < 16 {
                return .value(false);
            }
            let mut running := hash.Hmac.create(key);
            running.write(signed.id.bytes());
            running.write(signed.stamp.bytes());
            running.write(signed.body);
            .value(running.finish().is(received))
        };
        case .ed25519(key): {
            let mut signature_read: signature.Signature = .{ bytes = .{} };
            if received.count != signature.SIGNATURE_BYTES {
                return .value(false);
            }
            memories.copy(signature_read.bytes[..], received);
            // The one scheme that takes the message whole.
            let head_count := signed.id.count + signed.stamp.count;
            let message := context.temporary.push_uninitialized(u8, head_count + signed.body.count)!;
            memories.copy(message[0 .. signed.id.count], signed.id.bytes());
            memories.copy(message[signed.id.count .. head_count], signed.stamp.bytes());
            memories.copy(message[head_count..], signed.body);
            .value(key.verify(message, &signature_read) is .value(_))
        };
    };
};

const header_single := fn(request: *http.Request, name: String) -> Result(?String, union { header_repeated; }) {
    return switch request.headers.find_single(name) {
        case .value(found): { .value(found.map(fn(value) value.reveal())) };
        case .error(_): { .error(.header_repeated) };
    };
};

/// The last second of the year 9999, past which a number is no time.
const SECOND_MAX: u64 = 253402300799;

/// Whole seconds since 1970. An `Instant` holds nanoseconds and ends in 2262, so none is made of it before it was judged.
const timestamp_read := fn(source: String) -> ?s64 {
    if let .value(second) := u64.parse(source) {
        return if second <= SECOND_MAX { .some(convert.exact(s64, second)) } else { .none };
    }
    return switch time.Instant.parse(source) {
        case .value(moment): { .some(second_of(moment)) };
        case .error(_): { .none };
    };
};

const second_of := fn(moment: time.Instant) -> s64 {
    return (moment - time.EPOCH).nanoseconds() / 1000000000;
};

// What came already.

/// What a delivery is known by. The signed bytes, whatever their split into id and timestamp and however the signature was
/// spelled: that no other signature holds for them is a promise of the scheme, and this needs none. And the id too where
/// the sender signs it, which a retry with a new timestamp keeps.
pub const DeliveryKeys := struct {
    message: hash.Digest(hash.SHA256_BYTES);
    id: ?hash.Digest(hash.SHA256_BYTES);
};

const DeliveryKeys.of := fn(sender: String, signed: Signed) -> DeliveryKeys {
    let mut running := hash.Sha256.create();
    running.write(f"message\n{sender.count}\n{sender}\n".bytes());
    running.write(signed.id.bytes());
    running.write(signed.stamp.bytes());
    running.write(signed.body);
    let id_key := if signed.id == "" {
        .none
    } else {
        .some(hash.sha256(f"id\n{sender.count}\n{sender}\n{signed.id}".bytes()))
    };
    return .{ message = running.finish(), id = id_key };
};

/// Where deliveries are remembered past a restart, for `DeliveryStoreOptions.durable`.
pub const DurableDeliveries := struct {
    state: meta.Any;
    is_known: fn(state: meta.Any, exchange: *mut http.Exchange, keys: *DeliveryKeys) -> Result(b8, error.Error);
    remember: fn(
        state: meta.Any,
        exchange: *mut http.Exchange,
        keys: *DeliveryKeys,
        expires: time.Instant,
    ) -> Result(void, error.Error);
};

pub const DeliveryStoreOptions := struct {
    name: String = "http deliveries";
    /// Each is held until its time is over, so 4096 is 13 a second at the usual tolerance. Past it the oldest delivery of
    /// the sender that has most is let go with a warning in the log, and could run a second time. `durable` holds it all
    /// the same.
    deliveries_max: u64 = 4096;
    durable: ?DurableDeliveries = .none;
};

const Seen := struct {
    keys: DeliveryKeys;
    /// The sender, as `share.Shares` counts.
    holder: u64;
    is_running: b8;
    expires: time.Instant;
};

const Digest := hash.Digest(hash.SHA256_BYTES);

/// How seldom the whole table is walked for deliveries whose time is over. One that is over and not yet let go is
/// never taken for a delivery that came: `Table.find_current` lets it go when it meets it.
const SWEEP_EVERY: time.Duration = time.seconds(1);

const Table := struct {
    /// Without gaps: a delivery let go gives its place to the last one.
    seen: Seen[];
    shares: share.Shares;
    /// Where each delivery stands in `seen`, by what was signed and by its id.
    by_message: map.Map(Digest, u64);
    by_id: map.Map(Digest, u64);
    sweep_after: time.Instant = time.EPOCH;
};

/// Where the delivery stands in `seen`: the one with the same signed bytes, else the one with the same id.
const Table.find := fn(table: *Table, keys: *DeliveryKeys) -> ?u64 {
    if let .some(position) := table.by_message.get(keys.message) {
        return .some(position);
    }
    let id := keys.id?;
    return table.by_id.get(id);
};

/// Like `find`, but a delivery whose time is over is let go and not found. Two deliveries at most can meet the keys, one
/// by each of them, so two looks end it.
const Table.find_current := fn(table: *mut Table, keys: *DeliveryKeys, now: time.Instant) -> ?u64 {
    for _ in 0 .. 2 {
        let position := table.find(keys)?;
        let known := &table.seen.items[position];
        if known.is_running or known.expires >= now {
            return .some(position);
        }
        table.remove(position);
    }
    return .none;
};

/// Files a delivery under both its keys. On failure the table is as it was.
const Table.add := fn(table: *mut Table, known: Seen) -> Result(void, arena.OutOfMemory) {
    let position := table.seen.items.count;
    _ = table.seen.push(known)!;
    if let .error(failure) := table.by_message.put(known.keys.message, position) {
        table.seen.truncate(position);
        return .error(failure);
    }
    if let .some(id) := known.keys.id {
        if let .error(failure) := table.by_id.put(id, position) {
            _ = table.by_message.remove(known.keys.message);
            table.seen.truncate(position);
            return .error(failure);
        }
    }
    table.shares.add(known.holder);
};

/// Lets go of the delivery at `position`; the last one takes its place.
const Table.remove := fn(table: *mut Table, position: u64) {
    let known := table.seen.remove_swap(position);
    _ = table.by_message.remove(known.keys.message);
    if let .some(id) := known.keys.id {
        _ = table.by_id.remove(id);
    }
    table.shares.remove(known.holder);
    if position == table.seen.items.count {
        return;
    }
    let moved := &table.seen.items[position];
    if let .some(place) := table.by_message.get_pointer(moved.keys.message) {
        *place = position;
    }
    if let .some(id) := moved.keys.id and let .some(place) := table.by_id.get_pointer(id) {
        *place = position;
    }
};

/// Lets go of every delivery that is over and not running. The last is looked at first, since it is the one that takes
/// the place of what is let go.
const Table.expire := fn(table: *mut Table, now: time.Instant) {
    table.sweep_after = now + SWEEP_EVERY;
    let count := table.seen.items.count;
    let mut position := count;
    while position > 0 limit iterations count {
        position -= 1;
        let known := &table.seen.items[position];
        if not known.is_running and known.expires < now {
            table.remove(position);
        }
    }
};

const Shared := struct {
    options: DeliveryStoreOptions;
    table: thread.Mutex(Table);
};

const HELD: u64 = 0;
const REPEATED: u64 = 1;
const REFUSED: u64 = 2;
const EVICTED: u64 = 3;
const STORE: live.Kind = .{
    name = "http delivery store",
    numbers = .{ .{ name = "held" }, .{ name = "repeated" }, .{ name = "refused" }, .{ name = "evicted" } },
};

/// Shared by every worker. It lives in the `context.allocator` of `create`.
@synchronizes
pub const DeliveryStore := struct {
    shared: *Shared;
    object: live.Object;
};

pub const DeliveryStore.create := fn(
    options: DeliveryStoreOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(DeliveryStore, error.Error)
requires options.deliveries_max > 0
{
    let mut seen := list.DynamicArray(Seen).create(context.allocator, site);
    // All at once, so that a full store is the only way for a delivery to find no place.
    seen.reserve(options.deliveries_max, site)!;
    let shared := context.allocator.push(Shared, site)!;
    let shares := share.Shares.create(context.allocator, options.deliveries_max, site)!;
    // All at once too, so that filing a delivery does not grow them.
    let mut by_message := map.Map(Digest, u64).create(context.allocator, site);
    by_message.reserve(options.deliveries_max, site)!;
    let mut by_id := map.Map(Digest, u64).create(context.allocator, site);
    by_id.reserve(options.deliveries_max, site)!;
    let table := thread.Mutex.create(
        Table,
        .{ seen, shares, by_message, by_id },
        .{ name = "http delivery store" },
        site,
    )!;
    *shared = .{ options, table };
    let object := context.live.open(&STORE, options.name, site);
    context.live.capacity_set(object, HELD, options.deliveries_max);
    return .value(.{ shared, object });
};

#resource.Release
pub const DeliveryStore.close := fn(store: DeliveryStore, site: meta.Location = meta.caller()) {
    if context.live.close(store.object, site) {
        store.shared.table.destroy();
    }
};

const Claimed := enum {
    fresh;
    seen;
    running;
    full;
};

const DeliveryStore.claim := fn(
    store: DeliveryStore,
    exchange: *mut http.Exchange,
    sender: String,
    keys: DeliveryKeys,
    expires: time.Instant,
) -> Result(Claimed, error.Error) {
    let now := exchange.now;
    let deliveries_max := store.shared.options.deliveries_max;
    let mut claimed: Claimed = .fresh;
    let mut held: u64 = 0;
    let mut is_evicting := false;
    store.shared.table.locked(
        fn[sender, keys, expires, now, deliveries_max, mut claimed, mut held, mut is_evicting](table) {
            if now > table.sweep_after or table.seen.items.count >= deliveries_max {
                table.expire(now);
            }
            if let .some(position) := table.find_current(&keys, now) {
                claimed = if table.seen.items[position].is_running { .running } else { .seen };
                held = table.seen.items.count;
                return;
            }
            let holder := table.shares.holder_of(sender.bytes());
            if table.seen.items.count >= deliveries_max {
                let given_up := table.shares.given_up(
                    table.seen.items.count,
                    holder,
                    fn[table](index) {
                        let known := &table.seen.items[index];
                        let since := (known.expires - time.EPOCH).nanoseconds();
                        return if known.is_running { .none } else { .some(
                            share.Held.{ holder = known.holder, since },
                        ) };
                    },
                );
                if let .some(index) := given_up {
                    table.remove(index);
                    is_evicting = true;
                }
            }
            let is_full := table.seen.items.count >= deliveries_max;
            if is_full or table.add(.{ keys, holder, is_running = true, expires }) is .error(_) {
                claimed = .full;
            }
            held = table.seen.items.count;
        },
    );
    context.live.set(store.object, HELD, held);
    if claimed == .fresh and let .some(durable) := store.shared.options.durable {
        switch durable.is_known(durable.state, exchange, &keys) {
            case .value(false): {};
            case .value(true): {
                store.settle(keys);
                claimed = .seen;
            };
            case .error(failure): {
                store.drop(keys);
                return .error(failure);
            };
        }
    }
    if claimed == .full {
        context.live.add(store.object, REFUSED);
        log.warn("every delivery of the store is running", .{ deliveries_max });
    }
    if is_evicting {
        context.live.add(store.object, EVICTED);
        log.count("http.webhook_evicted", 1);
        if store.shared.options.durable is .none {
            log.warn("a delivery was let go before its time and could run twice", .{ sender, deliveries_max });
        }
    }
    if claimed == .seen {
        context.live.add(store.object, REPEATED);
    }
    return .value(claimed);
};

const DeliveryStore.settle := fn(store: DeliveryStore, keys: DeliveryKeys) {
    store.shared.table.locked(
        fn[keys](table) {
            if let .some(position) := table.by_message.get(keys.message) {
                table.seen.items[position].is_running = false;
            }
        },
    );
};

const DeliveryStore.keep := fn(
    store: DeliveryStore,
    exchange: *mut http.Exchange,
    keys: DeliveryKeys,
    expires: time.Instant,
) {
    store.settle(keys);
    if let .some(durable) := store.shared.options.durable {
        if let .error(failure) := durable.remember(durable.state, exchange, &keys, expires) {
            // It was dealt with, so the answer stands; only a restart within its time could let it run again.
            log.error("a delivery could not be remembered", .{ request = exchange.id, reason = failure });
        }
    }
};

const DeliveryStore.drop := fn(store: DeliveryStore, keys: DeliveryKeys) {
    store.shared.table.locked(
        fn[keys](table) {
            if let .some(position) := table.by_message.get(keys.message) {
                table.remove(position);
            }
        },
    );
};
