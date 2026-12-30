//! Websockets of a server: a GET route that upgrades, and a value that hears what the client says.
//!
//! ```nya
//! const Room := struct { id: RoomId; };
//!
//! const Room.open := fn(room: *mut Room, socket: *mut http.Socket) -> Result(void, error.Error) {
//!     socket.subscribe(f"room {room.id}")!;
//! };
//!
//! const Room.message := fn(room: *mut Room, socket: *mut http.Socket, message: http.Message) -> Result(void, error.Error) {
//!     _ = socket.publish(f"room {room.id}", message);
//! };
//!
//! #http.Route.{ method = .get, path = "/rooms/{id}/live", statuses = http.UPGRADE_STATUSES }
//! #auth.SignedIn.{}
//! const room_live := fn(exchange: *mut http.Exchange, id: RoomId) -> Result(http.Status, error.Error) {
//!     return http.upgrade(exchange, Room.{ id });
//! };
//! ```
//!
//! The route is one like any other, so its requirements, its path and its place in the OpenAPI document are too. The server
//! holds a `Hub` in its `Services`, and any thread sends through it: `hub.publish("/rooms/{id}/live", "room 7", ...)`.
//!
//! What a listener does runs on the server's own thread, one at a time, so it takes no lock and must not wait: work that
//! does goes to another thread, which answers through the hub.
//!
//! What has run out is shared by `std/http/share`, by account where the route knows one and otherwise by address. A
//! client past its own bound is refused a websocket, or loses its own oldest waiting stream. A full hub closes the one
//! that `share.Reason` names, or refuses the newcomer with a 503. An account's websocket that answers its pings never
//! goes to a stranger, while a stranger's goes to an account at once and to another stranger after 10 seconds, the
//! oldest first: a hub that has to stay open for its accounts under attack needs nothing more, and strangers there have
//! no such promise. A waiting stream always gives way, since its client may never come back.
//!
//! # When what let a socket in is over
//!
//! A socket's requirements are checked when it is opened and never again. With `VERIFIER` of `std/http/auth/routes` it
//! ends with the session that opened it, and the program writes nothing for that. For callers known otherwise, by a
//! signed token for one, `hub.disconnect(subject)` ends all they have. That cannot fail and is never lost, and an
//! upgrade that was under way when it came is refused. Each socket and waiting stream ended so is one log line,
//! `websocket disconnected`, with its `DisconnectReason`.
//!
//! A permission taken away ends nothing: the socket stays open, and its listener is still called. A listener that does
//! what needs a permission asks the table for each message, as a route is asked for each request. To cut the subject
//! off at once, take the permission away and then call `hub.disconnect(subject, .permission_taken)`: whoever comes back
//! is judged by the route's `#access.Needs` anew.
//!
//! # Streams that survive a lost connection
//!
//! With `is_resumable` every message has a number and is kept until the client says it came. A client that comes back
//! within the window goes on where it was, topics and all. `STREAM_SCRIPT` is the browser's end. The first letter of
//! each text is its kind: from the client `h` for a new stream, `r <token> <seen>` to go on with one, `m <number>
//! <text>` and `a <number>` for all up to it came; from the server `n <token>` for a new one, `s <token>` for a new one
//! because the old is gone, `r <token> <received>`, `m` and `a`.
scope sockets;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const cross_origin := scope "std/http/cross_origin";
const encoding := scope "std/encoding";
const error := scope "std/error";
const file := scope "std/file";
const guard := scope "std/http/guard";
const hash := scope "std/crypto/hash";
const http := scope "std/http";
const io := scope "std/io";
const iter := scope "std/iter";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const memories := scope "std/memory";
const meta := scope "std/meta";
const net := scope "std/net";
const routes := scope "std/http/route";
const secrets := scope "std/crypto/secret";
const share := scope "std/http/share";
const slice := scope "std/slice";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";
const tracing := scope "std/trace";
const websocket := scope "std/http/websocket";

pub const TOPIC_BYTES_MAX: u64 = 64;

/// `m `, a number and a space.
const ENVELOPE_BYTES_MAX: u64 = 23;
const DECIMAL_DIGITS: String = "0123456789";

const TOKEN_BYTES: u64 = 16;
const TOKEN_DIGITS: u64 = TOKEN_BYTES * 2;

/// How long a peer that was told goodbye has to say it back.
const CLOSE_WAIT: time.Duration = time.seconds(5);

/// How seldom the streams are looked at for one whose client did not come back.
const STREAMS_SWEEP: time.Duration = time.seconds(1);

/// How many disconnects are remembered, for the upgrades that were under way when they came.
const DEPARTURES_MAX: u64 = 1024;

/// The browser's end of a resumable stream, `nyaStreamOpen(path, handlers)`, for a program's bundle of static files.
pub const STREAM_SCRIPT := file.embed("stream.js");

/// What a route that upgrades states.
pub const UPGRADE_STATUSES: Slice(*http.Status) = .{
    .switching_protocols,
    .bad_request,
    .unauthorized,
    .forbidden,
    .upgrade_required,
    .too_many_requests,
    .service_unavailable,
};

// Listeners.

/// What a route does with its connection. The value is copied for it and is its own. An error from any of them is logged
/// and ends the connection with 1011.
pub const Listener := struct {};

pub const Listener.message: fn(
    listener: *mut Self,
    socket: *mut Socket,
    message: websocket.Message,
) -> Result(void, error.Error);

/// The connection stands. On a resumable one the client has just begun a new stream.
pub const Listener.open := fn(_: *mut Self, _: *mut Socket) -> Result(void, error.Error) {};

/// The client went on with its stream over this new connection. `open` is not called.
pub const Listener.resumed := fn(_: *mut Self, _: *mut Socket) -> Result(void, error.Error) {};

/// The connection joined or left a topic, on leaving because it ended too.
pub const Listener.presence := fn(_: *mut Self, _: *mut Socket, _: String, is_here: b8) -> Result(void, error.Error) {
    _ = is_here;
};

/// It is over and sends nothing more.
pub const Listener.close := fn(_: *mut Self, _: *mut Socket, _: websocket.CloseCode) -> Result(void, error.Error) {};

/// A listener of any type.
const Calls := struct {
    state: meta.Any;
    copy: fn(state: meta.Any, memory: *mut arena.Arena) -> Result(meta.Any, arena.OutOfMemory);
    open: fn(state: meta.Any, socket: *mut Socket) -> Result(void, error.Error);
    resumed: fn(state: meta.Any, socket: *mut Socket) -> Result(void, error.Error);
    message: fn(state: meta.Any, socket: *mut Socket, message: websocket.Message) -> Result(void, error.Error);
    presence: fn(state: meta.Any, socket: *mut Socket, topic: String, is_here: b8) -> Result(void, error.Error);
    close: fn(state: meta.Any, socket: *mut Socket, code: websocket.CloseCode) -> Result(void, error.Error);
};

const calls_of := fn(listener: *$L) -> Calls
requires L: Listener
{
    return .{
        state = meta.any(listener),
        copy = fn(state: meta.Any, memory: *mut arena.Arena) -> Result(meta.Any, arena.OutOfMemory) {
            let kept := memory.push(L)!;
            *kept = *listener_in(L, state);
            return .value(meta.any(kept));
        },
        open = fn(state: meta.Any, socket: *mut Socket) -> Result(void, error.Error) {
            return listener_in(L, state).open(socket);
        },
        resumed = fn(state: meta.Any, socket: *mut Socket) -> Result(void, error.Error) {
            return listener_in(L, state).resumed(socket);
        },
        message = fn(state: meta.Any, socket: *mut Socket, message: websocket.Message) -> Result(void, error.Error) {
            return listener_in(L, state).message(socket, message);
        },
        presence = fn(state: meta.Any, socket: *mut Socket, topic: String, is_here: b8) -> Result(void, error.Error) {
            return listener_in(L, state).presence(socket, topic, is_here);
        },
        close = fn(state: meta.Any, socket: *mut Socket, code: websocket.CloseCode) -> Result(void, error.Error) {
            return listener_in(L, state).close(socket, code);
        },
    };
};

/// The memory is the connection's own, so it may be written through.
const listener_in := fn(L: type, state: meta.Any) -> *mut L {
    let .some(held) := meta.cast(L, state) else {
        unreachable("`calls_of` made both for one type");
    };
    return meta.cast(*mut L, held);
};

// Upgrading.

pub const UpgradeOptions := struct {
    is_resumable: b8 = false;
};

/// What a handler that answered 101 left for the server.
pub const Upgrade := struct {
    calls: Calls;
    options: UpgradeOptions;
    site: meta.Location;
};

/// Checks the handshake and answers 101, after which the connection is `listener`'s. A page of another site is a 403
/// unless the route's `#http.CrossOrigin` names it.
pub const upgrade := fn(
    exchange: *mut http.Exchange,
    listener: $L,
    options: UpgradeOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(http.Status, error.Error)
requires L: Listener and L: Sendable
{
    let request := exchange.request;
    if guard.sockets_hub(exchange) is .none {
        return .error(error.create(.sockets_missing, "no `Services.sockets`: this route can hold no websocket"));
    }
    if not request.headers.lists("Connection", "upgrade") or not request.headers.lists("Upgrade", "websocket") {
        // The server writes `Upgrade: websocket` with every 426.
        return .value(routes.refused(exchange, .upgrade_required, "this path speaks websocket"));
    }
    if request.method != .get or request.version != .http_1_1 {
        return .value(routes.refused(exchange, .bad_request, "a websocket starts with a GET of HTTP/1.1"));
    }
    if header_once(request, "Sec-WebSocket-Version") != websocket.VERSION {
        let answered := routes.refused(exchange, .upgrade_required, "the websocket version has to be 13");
        routes.header_put(exchange, "Sec-WebSocket-Version", websocket.VERSION);
        return .value(answered);
    }
    let .some(accept) := websocket.accept_of(exchange.memory, header_once(request, "Sec-WebSocket-Key"))! else {
        return .value(routes.refused(exchange, .bad_request, "the Sec-WebSocket-Key is malformed"));
    };
    let policy := exchange.attached(routes.Routing).map(fn(routing) routing.route.cross_origin).or(.none);
    if let .some(reason) := cross_origin.socket_problem(policy, exchange) {
        let detail := "a page of another site may not open this websocket";
        return .value(routes.refused(exchange, .forbidden, detail, reason));
    }
    exchange.restart();
    exchange.response.header_set("Sec-WebSocket-Accept", accept)!;
    let kept := exchange.memory.push(L)!;
    *kept = listener;
    _ = exchange.attach(Upgrade.{ calls = calls_of(kept), options, site })!;
    return .value(.switching_protocols);
};

/// "" where the header is missing or stands twice.
const header_once := fn(request: *http.Request, name: String) -> String {
    return switch request.headers.find_single(name) {
        case .value(.some(value)): { value.reveal() };
        case .value(.none), .error(_): { "" };
    };
};

// The hub.

pub const HubOptions := struct {
    name: String = "http websockets";
    /// Each holds up to a message, its queue and its receive buffer. Past it the one that `share.Reason` names is
    /// closed with 1013, or the newcomer gets a 503 where nobody gives way.
    sockets_max: u32 = 256;
    /// Of one account. One more is a 429.
    per_account_max: u32 = 16;
    /// Of all strangers at one address, `net.Host.customer`, this machine itself excepted. A whole office may share one.
    per_address_max: u32 = 128;
    /// Resumable streams, waiting ones among them. Past it the client's own oldest that waits is let go.
    streams_per_account_max: u32 = 32;
    streams_per_address_max: u32 = 256;
    topics_per_socket_max: u64 = 8;
    limits: websocket.Limits = .{};
    /// What one connection may have handled before the next one's turn.
    messages_per_turn: u64 = 8;
    /// A peer not heard of for so long is gone. It is asked with a ping before.
    silence_max: time.Duration = time.seconds(30);
    ping_after: time.Duration = time.seconds(10);
    /// How long a resumable stream waits for its client, and what is kept for it to catch up with.
    resume_window: time.Duration = time.seconds(60);
    replay_messages_max: u64 = 64;
    replay_bytes_max: u64 = 65536;
    /// What other threads may have handed over and the server not taken yet.
    orders_max: u64 = 1024;
    order_bytes_max: u64 = 4194304;
};

const HUB_SOCKETS: u64 = 0;
const HUB_STREAMS: u64 = 1;
const HUB_REFUSED: u64 = 2;
const HUB_SKIPPED: u64 = 3;
const HUB_ORDERS: u64 = 4;
const HUB_EVICTED: u64 = 5;
const HUB: live.Kind = .{
    name = "http websocket hub",
    numbers = .{
        .{ name = "sockets", bound = .evicts },
        .{ name = "streams", bound = .evicts },
        .{ name = "refused" },
        .{ name = "messages skipped" },
        .{ name = "orders waiting", bound = .refuses },
        .{ name = "evicted" },
    },
};

const RECEIVED: u64 = 0;
const RECEIVED_BYTES: u64 = 1;
const SENT: u64 = 2;
const SENT_BYTES: u64 = 3;
const QUEUED_BYTES: u64 = 4;
const TOPICS: u64 = 5;
const OPEN: u64 = 0;
const CLOSING: u64 = 1;
const SOCKET: live.Kind = .{
    name = "http websocket",
    numbers = .{
        .{ name = "messages received" },
        .{ name = "received", unit = .bytes },
        .{ name = "messages sent" },
        .{ name = "sent", unit = .bytes },
        .{ name = "queued", unit = .bytes, bound = .refuses },
        .{ name = "topics", bound = .refuses },
    },
    states = .{ "open", "closing" },
    links = .{ "hub" },
};

/// A message another thread hands the server's.
const Dispatch := struct {
    route: String;
    /// `.none` for everybody on the route.
    topic: ?String;
    message: websocket.Message;
};

const Subject := hash.Digest(hash.SHA256_BYTES);

pub const DisconnectReason := enum u8 {
    signed_out;
    /// By its owner, by a new password or another change of the ways in, by an administrator, or to make room.
    session_ended;
    session_expired;
    /// The session or its account was deleted.
    session_gone;
    account_disabled;
    /// The session goes on under another token, and what was opened with the old one may be someone else's.
    token_replaced;
    permission_taken;
    /// Nobody could say for a while whether the session still holds.
    unconfirmed;
    /// More were disconnected at once than are remembered, so everybody was.
    too_many;
};

/// One `Hub.disconnect` or `Hub.session_disconnect`.
const Departure := struct {
    /// All of a subject, or `.none` for `session` alone.
    subject: ?Subject = .none;
    session: ?s64 = .none;
    reason: DisconnectReason = .signed_out;
    /// By `context.clock.elapsed()`.
    at: time.Duration = .{};
};

const Outbox := struct {
    /// The orders' texts stand in `memories[current]`, and the server's thread reads those of the other.
    memories: arena.Arena[2];
    current: u64 = 0;
    orders: Dispatch[];
    /// A ring of `DEPARTURES_MAX`, so there is always room for one more.
    departures: Slice(*mut Departure);
    /// How many there ever were.
    departed: u64 = 0;
    /// When the last one came that the ring does not hold any more.
    forgotten: ?time.Duration = .none;
};

/// What tells the hub, on a thread of its own, that a session is over. `stop` returns once that thread ended.
pub const SessionWatch := struct {
    state: meta.Any;
    stop: fn(state: meta.Any);
};

const Watching := struct {
    watch: ?SessionWatch = .none;
    /// Whether a server holds the hub.
    is_served: b8 = false;
};

const Shared := struct {
    options: HubOptions;
    object: live.Object;
    outbox: thread.Mutex(Outbox);
    has_orders: atomic.Atomic(b8) = .{};
    /// What ends the server's wait, set by the server that holds the hub.
    waker: thread.Mutex(?Waker);
    /// The session that opened each socket and then each stream, which only the server's thread writes.
    held: thread.Mutex(Slice(*mut ?s64));
    watching: thread.Mutex(Watching);
    // Below, the server's thread alone.
    sockets: Slice(*mut ?*mut Socket);
    streams: Slice(*mut ?*mut Stream);
    /// The sockets and the streams each client has.
    socket_shares: share.Clients;
    stream_shares: share.Clients;
    drained: Dispatch[];
    departures: Slice(*mut Departure);
    /// How many disconnects were carried out.
    departed: u64 = 0;
    watcher: ?*net.Watcher = .none;
    key_first: u64 = 0;
    /// How many sockets are open, kept by `adopt` and `remove` so that no turn counts them.
    open_count: u64 = 0;
    /// How many sockets hold messages that wait for their next turn, which `Socket.more_set` keeps.
    more_count: u64 = 0;
    /// The places of `sockets` and of `streams` that are free.
    socket_places: Places;
    stream_places: Places;
    socket_arenas: ArenaPool;
    stream_arenas: ArenaPool;
    /// When the streams were last looked at for one whose client did not come back.
    streams_swept: time.Duration = .{};
};

/// A stack of the free places of a table, the lowest on top at first, so that taking one is no search.
pub const Places := struct {
    free: Slice(*mut u64);
    count: u64 = 0;
};

pub const Places.create := fn(memory: *mut arena.Arena, places_count: u64) -> Result(Places, arena.OutOfMemory) {
    let free := memory.push_slice(u64, places_count)!;
    for index in 0 .. places_count {
        free[index] = places_count - 1 - index;
    }
    return .value(.{ free, count = places_count });
};

/// The free place that `take` gives next, `.none` where all are taken.
pub const Places.next := fn(places: *Places) -> ?u64 {
    if places.count == 0 {
        return .none;
    }
    return .some(places.free[places.count - 1]);
};

pub const Places.take := fn(places: *mut Places)
requires places.count > 0
{
    places.count -= 1;
};

pub const Places.give := fn(places: *mut Places, index: u64)
requires places.count < places.free.count
{
    places.free[places.count] = index;
    places.count += 1;
};

/// The arenas of the sockets or of the streams that ended, emptied and kept for the next ones: the reservation, the
/// system calls and the first touch of its pages are paid once per place and not once per connection.
pub const ArenaPool := struct {
    spare: Slice(*mut arena.Arena);
    count: u64 = 0;
};

pub const ArenaPool.create := fn(memory: *mut arena.Arena, places_count: u64) -> Result(ArenaPool, arena.OutOfMemory) {
    return .value(.{ spare = memory.push_uninitialized(arena.Arena, places_count)! });
};

/// The arena of an ended connection, `.none` where none waits.
pub const ArenaPool.take := fn(pool: *mut ArenaPool) -> ?arena.Arena {
    if pool.count == 0 {
        return .none;
    }
    pool.count -= 1;
    return .some(pool.spare[pool.count]);
};

/// Empties the arena of an ended connection and keeps it. There are never more than places, since an arena comes from
/// a place that was free.
pub const ArenaPool.give := fn(pool: *mut ArenaPool, ended: arena.Arena)
requires pool.count < pool.spare.count
{
    let mut emptied := ended;
    emptied.reset();
    pool.spare[pool.count] = emptied;
    pool.count += 1;
};

pub const ArenaPool.destroy := fn(pool: *mut ArenaPool) {
    while pool.count > 0 limit iterations pool.spare.count {
        pool.count -= 1;
        pool.spare[pool.count].destroy();
    }
};


/// Ends a wait of the server from any thread.
pub const Waker := struct {
    state: meta.Any;
    wake: fn(state: meta.Any);
};

/// All websockets of one server. `publish`, `broadcast` and `disconnect` are for any thread. It lives in the
/// `context.allocator` of `create`.
@synchronizes
pub const Hub := struct {
    shared: *mut Shared;
};

pub const Hub.create := fn(options: HubOptions = .{}, site: meta.Location = meta.caller()) -> Result(Hub, error.Error)
requires options.sockets_max > 0 and options.per_account_max > 0 and options.per_address_max > 0
    and options.streams_per_account_max > options.per_account_max
    and options.streams_per_address_max > options.per_address_max and options.replay_messages_max > 0
    and options.limits.message_bytes_max > ENVELOPE_BYTES_MAX
{
    let memory := context.allocator;
    let shared := memory.push(Shared, site)!;
    let sockets := memory.push_slice(?*mut Socket, options.sockets_max, site)!;
    let streams := memory.push_slice(?*mut Stream, options.sockets_max * 2, site)!;
    let socket_places := Places.create(memory, sockets.count)!;
    let stream_places := Places.create(memory, streams.count)!;
    let socket_arenas := ArenaPool.create(memory, sockets.count)!;
    let stream_arenas := ArenaPool.create(memory, streams.count)!;
    let socket_shares := share.Clients.create(memory, sockets.count, site)!;
    let stream_shares := share.Clients.create(memory, streams.count, site)!;
    let ring := memory.push_slice(Departure, DEPARTURES_MAX, site)!;
    let departures := memory.push_slice(Departure, DEPARTURES_MAX, site)!;
    let mut orders := list.DynamicArray(Dispatch).create(memory, site);
    orders.reserve(options.orders_max, site)!;
    let mut drained := list.DynamicArray(Dispatch).create(memory, site);
    drained.reserve(options.orders_max, site)!;
    let mut pair: arena.Arena[2] = .{};
    let bounds: arena.Options = .{ name = "http websocket orders", capacity_bytes = options.order_bytes_max };
    pair[0] = arena.Arena.create(bounds, site)!;
    pair[1] = switch arena.Arena.create(bounds, site) {
        case .value(second): { second };
        case .error(failure): {
            pair[0].destroy(site);
            return .error(failure);
        };
    };
    let empty := Outbox.{ memories = pair, orders, departures = ring };
    let outbox := thread.Mutex.create(Outbox, empty, .{ name = "http websocket orders" }, site)!;
    let waker := thread.Mutex.create(?Waker, .none, .{ name = "http websocket waker" }, site)!;
    let places := memory.push_slice(?s64, sockets.count + streams.count, site)!;
    let held := thread.Mutex.create(Slice(*mut ?s64), places, .{ name = "http websocket sessions" }, site)!;
    let watching := thread.Mutex.create(Watching, .{}, .{ name = "http websocket session watch" }, site)!;
    let object := context.live.open(&HUB, options.name, site);
    context.live.capacity_set(object, HUB_SOCKETS, options.sockets_max);
    context.live.capacity_set(object, HUB_STREAMS, streams.count);
    context.live.capacity_set(object, HUB_ORDERS, options.orders_max);
    *shared = .{
        options,
        object,
        outbox,
        waker,
        held,
        watching,
        sockets,
        streams,
        socket_shares,
        stream_shares,
        drained,
        departures,
        socket_places,
        stream_places,
        socket_arenas,
        stream_arenas,
    };
    return .value(.{ shared });
};

/// After its server stopped.
#resource.Release
pub const Hub.close := fn(hub: Hub, site: meta.Location = meta.caller()) {
    let shared := hub.shared;
    if not context.live.close(shared.object, site) {
        return;
    }
    hub.sessions_unwatch();
    for slot in shared.sockets {
        if let .some(socket) := *slot {
            hub.remove(socket, .going_away, "the hub closed");
        }
    }
    for slot in shared.streams {
        if let .some(stream) := *slot {
            hub.stream_free(stream);
        }
    }
    shared.socket_arenas.destroy();
    shared.stream_arenas.destroy();
    shared.outbox.locked(
        fn[site](outbox) {
            outbox.memories[0].destroy(site);
            outbox.memories[1].destroy(site);
        },
    );
    shared.outbox.destroy();
    shared.waker.destroy();
    shared.held.destroy();
    shared.watching.destroy();
};

pub const OrderError := union {
    /// The server is not keeping up, or is stopped. Nothing was sent.
    full;
};

/// Sends `message` to everybody of `route` who is on `topic`, from any thread. `route` is the path as its tag has it.
/// Whether a client got it is known to nobody but the client; one that reads too slowly is skipped, which the hub counts.
pub const Hub.publish := fn(
    hub: Hub,
    route: String,
    topic: String,
    message: websocket.Message,
) -> Result(void, OrderError) {
    return hub.order(.{ route, topic = .some(topic), message });
};

/// `publish` to everybody of `route`.
pub const Hub.broadcast := fn(hub: Hub, route: String, message: websocket.Message) -> Result(void, OrderError) {
    return hub.order(.{ route, topic = .none, message });
};

/// Ends every connection and every stream of one subject, from any thread, as a sign-out does once the session is gone.
/// It always succeeds: an upgrade whose request began before now is refused, however far it got.
pub const Hub.disconnect := fn(hub: Hub, subject: String, reason: DisconnectReason = .signed_out)
requires subject != ""
{
    hub.depart(.{ subject = subject_digest(subject), reason });
};

/// `disconnect` for what one session opened alone, its access tokens included.
pub const Hub.session_disconnect := fn(hub: Hub, session: s64, reason: DisconnectReason = .session_ended) {
    hub.depart(.{ session = .some(session), reason });
};

const Hub.depart := fn(hub: Hub, departure: Departure) {
    hub.shared.outbox.locked(
        fn[departure](outbox) {
            let place := &mut outbox.departures[outbox.departed % DEPARTURES_MAX];
            if outbox.departed >= DEPARTURES_MAX {
                outbox.forgotten = .some(place.at);
            }
            *place = departure;
            place.at = context.clock.elapsed();
            outbox.departed += 1;
        },
    );
    log.count("http.websocket_disconnects", 1);
    hub.wake();
};

/// Has `begin` start what watches the sessions, unless something does or no server holds the hub. Whoever lets a
/// session open a websocket calls it before looking at the session. The server that holds the hub stops it when it
/// closes.
pub const Hub.sessions_watch := fn(
    hub: Hub,
    $begin: fn() -> Result(SessionWatch, error.Error),
) -> Result(void, error.Error) {
    let mut begun: Result(void, error.Error) = .value(.{});
    hub.shared.watching.locked(
        fn[begin, mut begun](watching) {
            if not watching.is_served or watching.watch is .some(_) {
                return;
            }
            switch begin() {
                case .value(watch): { watching.watch = .some(watch); };
                case .error(failure): { begun = .error(failure); };
            }
        },
    );
    return begun;
};

/// Calls `tell` with the state of what watches the sessions, if anything does. It is not stopped meanwhile.
pub const Hub.sessions_watched := fn(hub: Hub, $tell: fn(state: meta.Any)) {
    hub.shared.watching.locked(
        fn[tell](watching) {
            if let .some(watch) := watching.watch {
                tell(watch.state);
            }
        },
    );
};

const Hub.sessions_unwatch := fn(hub: Hub) {
    let mut last: ?SessionWatch = .none;
    hub.shared.watching.locked(
        fn[mut last](watching) {
            last = watching.watch;
            *watching = .{};
        },
    );
    if let .some(watch) := last {
        (watch.stop)(watch.state);
    }
};

/// The most `sessions_held` gives.
pub const Hub.sessions_max := fn(hub: Hub) -> u64 {
    return hub.shared.sockets.count + hub.shared.streams.count;
};

/// The sessions that have a websocket or a waiting stream, each once, in ascending order, from any thread. The lock is
/// held for one copy of the places; the order and the repeats are dealt with after it, so a connect or a disconnect on the
/// server's thread never waits for more than that.
pub const Hub.sessions_held := fn(hub: Hub, out: Slice(*mut s64)) -> Slice(*s64)
requires out.count >= hub.sessions_max()
{
    let mut count: u64 = 0;
    hub.shared.held.locked(
        fn[out, mut count](held) {
            for place in *held {
                if let .some(session) := *place {
                    out[count] = session;
                    count += 1;
                }
            }
        },
    );
    slice.sort_unstable(out[0 .. count]);
    let mut kept: u64 = 0;
    for index in 0 .. count {
        if kept == 0 or out[kept - 1] != out[index] {
            out[kept] = out[index];
            kept += 1;
        }
    }
    return out[0 .. kept];
};

const Hub.held_set := fn(hub: Hub, place: u64, session: ?s64) {
    hub.shared.held.locked(
        fn[place, session](held) {
            (*held)[place] = session;
        },
    );
};

const Hub.order := fn(hub: Hub, order: Dispatch) -> Result(void, OrderError) {
    let shared := hub.shared;
    let mut is_taken := false;
    shared.outbox.locked(
        fn[order, shared, mut is_taken](outbox) {
            if outbox.orders.items.count < shared.options.orders_max {
                let memory := &mut outbox.memories[outbox.current];
                if let .value(kept) := order_copy(order, memory) {
                    is_taken = outbox.orders.push(kept) is .value(_);
                }
            }
        },
    );
    if not is_taken {
        context.live.add(shared.object, HUB_REFUSED);
        log.count("http.websocket_orders_refused", 1);
        return .error(.full);
    }
    context.live.add(shared.object, HUB_ORDERS);
    hub.wake();
};

/// Tells the server's thread that there is something to run.
const Hub.wake := fn(hub: Hub) {
    if not hub.shared.has_orders.exchange(true, .acquire_release) {
        hub.shared.waker.locked(
            fn(held) {
                if let .some(waker) := *held {
                    (waker.wake)(waker.state);
                }
            },
        );
    }
};

const order_copy := fn(order: Dispatch, memory: *mut arena.Arena) -> Result(Dispatch, arena.OutOfMemory) {
    let topic: ?String = if let .some(name) := order.topic { .some(name.copy(memory)!) } else { .none };
    let message: websocket.Message = switch order.message {
        case .text(words): { .text(words.copy(memory)!) };
        case .bytes(bytes): { .bytes(memory.copy(bytes)!) };
    };
    return .value(.{ route = order.route.copy(memory)!, topic, message });
};

const Hub.orders_run := fn(hub: Hub) {
    let shared := hub.shared;
    if not shared.has_orders.exchange(false, .acquire_release) {
        return;
    }
    let mut finished: u64 = 0;
    let mut departed: u64 = 0;
    shared.outbox.locked(
        fn[shared, mut finished, mut departed](outbox) {
            // The orders change hands as they stand: the server's empty array takes their place, nothing is copied.
            let taken := outbox.orders;
            outbox.orders = shared.drained;
            shared.drained = taken;
            finished = outbox.current;
            outbox.current = 1 - outbox.current;
            departed = outbox.departed - shared.departed;
            shared.departed = outbox.departed;
            // The newest first, and all that the ring holds where there were more.
            for index in 0 .. math.min(departed, DEPARTURES_MAX) {
                shared.departures[index] = outbox.departures[(outbox.departed - 1 - index) % DEPARTURES_MAX];
            }
        },
    );
    // First, so that whoever signed out hears nothing that was sent since.
    if departed > DEPARTURES_MAX {
        log.warn("more were disconnected at once than are remembered, so all are", .{ departed });
        hub.departed_remove(.none);
    } else if departed > 0 {
        hub.departed_remove(.some(shared.departures[0 .. departed]));
    }
    for order in shared.drained.items {
        _ = hub.send_all(order.route, order.topic, order.message);
    }
    context.live.subtract(shared.object, HUB_ORDERS, shared.drained.items.count);
    shared.drained.clear();
    // Nobody writes to it before the next swap, which only this thread does.
    shared.outbox.locked(
        fn[finished](outbox) {
            outbox.memories[finished].reset();
        },
    );
};

/// Ends what those have, or what anybody who is known has for `.none`.
const Hub.departed_remove := fn(hub: Hub, departures: ?Slice(*Departure)) {
    let reason_of := fn[departures](subject: ?Subject, session: ?s64) -> ?DisconnectReason {
        let .some(those) := departures else {
            return if subject is .some(_) { .some(.too_many) } else { .none };
        };
        for departure in those {
            if departure.is_of(subject, session) {
                return .some(departure.reason);
            }
        }
        return .none;
    };
    for slot in hub.shared.streams {
        if let .some(stream) := *slot and let .some(reason) := reason_of(stream.subject_digest, stream.session) {
            // One that has a socket is told of with it.
            if stream.socket is .none {
                disconnect_log("", stream.route, stream.subject, stream.session, reason);
            }
            hub.stream_free(stream);
        }
    }
    for slot in hub.shared.sockets {
        if let .some(socket) := *slot and let .some(reason) := reason_of(socket.subject_digest, socket.session) {
            // What is on its way out for another reason says nothing twice.
            if not socket.protocol.is_close_sent {
                disconnect_log(f"{socket.id}", socket.route, socket.subject, socket.session, reason);
            }
            socket.protocol.close(.policy, f"{reason}");
        }
    }
};

/// `request` is empty for a stream whose client was away.
const disconnect_log := fn(request: String, route: String, subject: String, session: ?s64, reason: DisconnectReason) {
    log.info("websocket disconnected", .{ request, route, subject, session, reason });
};

const Departure.is_of := fn(departure: *Departure, subject: ?Subject, session: ?s64) -> b8 {
    if departure.subject is .some(_) {
        return departure.subject == subject;
    }
    return departure.session is .some(_) and departure.session == session;
};

/// Whether the subject or the session of this request was disconnected since the request began, so that what let it
/// pass may be over.
const Hub.has_departed := fn(hub: Hub, exchange: *http.Exchange) -> b8 {
    let subject := subject_digest(exchange.subject);
    let session := exchange.session;
    if subject is .none and session is .none {
        return false;
    }
    let started := exchange.started;
    let mut has_departed := false;
    hub.shared.outbox.locked(
        fn[subject, session, started, mut has_departed](outbox) {
            // Of those that are forgotten any may have been this one.
            has_departed = outbox.forgotten.map(fn[started](last) last >= started).or(false)
                or outbox.departures[0 .. math.min(outbox.departed, DEPARTURES_MAX)]
                |> iter.any(fn[subject, session, started](left) left.at >= started and left.is_of(subject, session));
        },
    );
    return has_departed;
};

/// `.none` for nobody.
const subject_digest := fn(subject: String) -> ?Subject {
    return if subject == "" { .none } else { .some(hash.sha256(subject.bytes())) };
};

/// To every connection and every waiting stream of `route`, or those on `topic`. How many took it.
const Hub.send_all := fn(hub: Hub, route: String, topic: ?String, message: websocket.Message) -> u64 {
    let shared := hub.shared;
    let mut taken: u64 = 0;
    for slot in shared.sockets {
        if let .some(socket) := *slot and socket.route == route and socket.topics.has(topic) {
            if socket.send(message) is .value(_) {
                taken += 1;
            } else {
                context.live.add(shared.object, HUB_SKIPPED);
                log.count("http.websocket_skipped", 1);
            }
        }
    }
    let .text(words) := message else {
        return taken;
    };
    for slot in shared.streams {
        if let .some(stream) := *slot and stream.socket is .none and stream.route == route
            and stream.topics.has(topic) {
                _ = stream.replay.append(words);
                taken += 1;
            }
    }
    return taken;
};

/// The names of the topics one connection is on, in storage that is made once: one that joins and leaves for ever takes
/// no more memory for it.
const Topics := struct {
    /// `TOPIC_BYTES_MAX` for each name.
    storage: Slice(*mut u8);
    lengths: Slice(*mut u64);
    count: u64 = 0;
};

const Topics.create := fn(memory: *mut arena.Arena, count_max: u64) -> Result(Topics, arena.OutOfMemory) {
    let storage := memory.push_uninitialized(u8, count_max * TOPIC_BYTES_MAX)!;
    return .value(.{ storage, lengths = memory.push_slice(u64, count_max)! });
};

/// It stands until the topic at `index` is left.
const Topics.at := fn(topics: *Topics, index: u64) -> String {
    let start := index * TOPIC_BYTES_MAX;
    let .value(name) := text.from_utf8(topics.storage[start .. start + topics.lengths[index]]) else {
        unreachable("a text was kept");
    };
    return name;
};

/// Where `topic` stands among them, compared by its bytes: what `push` kept is whole text, so no check of it is made.
const Topics.index_of := fn(topics: *Topics, topic: String) -> ?u64 {
    let wanted: Slice(*u8) = topic.bytes();
    for index in 0 .. topics.count {
        if topics.lengths[index] != topic.count {
            continue;
        }
        let start := index * TOPIC_BYTES_MAX;
        if text.starts_with(topics.storage[start .. start + topic.count], wanted) {
            return .some(index);
        }
    }
    return .none;
};

/// Whether `topic` is among them, and true for `.none`, which asks for none.
const Topics.has := fn(topics: *Topics, topic: ?String) -> b8 {
    let .some(wanted) := topic else {
        return true;
    };
    return topics.index_of(wanted) is .some(_);
};

const Topics.push := fn(topics: *mut Topics, name: String)
requires topics.count < topics.lengths.count and name.count <= TOPIC_BYTES_MAX
{
    let start := topics.count * TOPIC_BYTES_MAX;
    memories.copy(topics.storage[start .. start + name.count], name.bytes());
    topics.lengths[topics.count] = name.count;
    topics.count += 1;
};

/// The last one takes its place.
const Topics.remove := fn(topics: *mut Topics, index: u64)
requires index < topics.count
{
    topics.count -= 1;
    let last := topics.count * TOPIC_BYTES_MAX;
    let length := topics.lengths[topics.count];
    memories.move(topics.storage, last .. last + length, index * TOPIC_BYTES_MAX);
    topics.lengths[index] = length;
};

// One connection.

/// One open websocket. Its functions are for the calls of a listener, which run on the server's thread.
pub const Socket := struct {
    hub: Hub;
    /// Its place in the hub.
    index: u64;
    memory: arena.Arena;
    /// The route's path as its tag has it.
    route: String;
    /// Who the upgrade identified, "" for nobody.
    subject: String;
    subject_digest: ?Subject;
    session: ?s64;
    client: ?net.Host;
    /// `subject` or else `client`.
    holder: share.Holder;
    /// The request that opened it, which its log lines go by, and the trace it stands in.
    id: http.RequestId;
    trace: tracing.Parent;
    calls: Calls;
    is_resumable: b8;
    stream: net.Stream;
    protocol: websocket.Protocol;
    /// The answer to the handshake, sent before any frame.
    head: Slice(*u8);
    /// What is in and not handled stands from `receive_start` to `receive_end`.
    receive: Slice(*mut u8);
    receive_start: u64 = 0;
    receive_end: u64 = 0;
    /// A whole frame may stand in `receive` although the socket has nothing to read.
    has_more: b8 = false;
    topics: Topics;
    resumed: ?*mut Stream = .none;
    /// The last number the client was told came.
    acknowledged: u64 = 0;
    opened: time.Duration;
    heard: time.Duration;
    is_pinged: b8 = false;
    /// The clock at which a time bound of the socket next falls, as `Socket.due_find` has it; the turn of a socket that has
    /// nothing else to do waits for it. Zero makes the next turn find it again.
    due: time.Duration = .{};
    closing_since: ?time.Duration = .none;
    is_watched_for_writing: b8 = true;
    /// The connection is gone and the listener's last calls run.
    is_gone: b8 = false;
    object: live.Object;
};

/// `/rooms/{id}/live 3f2a91c07be4d518`.
pub const Socket.format := fn(socket: *Socket, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{socket.route} {socket.id}")!;
};

/// Queues a message whole or not at all. On a resumable stream it is a text, kept until the client says it came, and one
/// the queue has no room for goes out after the client reconnects.
pub const Socket.send := fn(socket: *mut Socket, message: websocket.Message) -> Result(void, websocket.SendError) {
    if socket.is_gone {
        return .error(.closed);
    }
    if not socket.is_resumable {
        socket.protocol.send(message)!;
        context.live.add(socket.object, SENT);
        return .value(.{});
    }
    let (.some(stream), .text(words)) := (socket.resumed, message) else {
        return .error(.closed);
    };
    if words.count + ENVELOPE_BYTES_MAX > socket.hub.shared.options.limits.message_bytes_max {
        return .error(.too_long);
    }
    let number := stream.replay.append(words);
    if socket.numbered_send(number, words) is .value(_) {
        context.live.add(socket.object, SENT);
    } else {
        // What follows would leave a hole, so the client has to come back for all of it.
        socket.protocol.close(.try_later, "the client reads too slowly");
    }
};

pub const Socket.send_text := fn(socket: *mut Socket, words: String) -> Result(void, websocket.SendError) {
    return socket.send(.text(words));
};

/// `m <number> <words>`, written into the frame: the envelope is made on the stack, no string is made of the two.
const Socket.numbered_send := fn(socket: *mut Socket, number: u64, words: String) -> Result(void, websocket.SendError) {
    let digits := DECIMAL_DIGITS.bytes();
    let mut envelope: u8[ENVELOPE_BYTES_MAX] = .{};
    let mut place := ENVELOPE_BYTES_MAX - 1;
    envelope[place] = ' ';
    let mut rest := number;
    // A `u64` has at most 20 digits, and the envelope holds 20 and the two bytes before them.
    loop limit iterations 20 {
        place -= 1;
        envelope[place] = digits[rest % 10];
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    envelope[place - 1] = ' ';
    envelope[place - 2] = 'm';
    let .value(prefix) := text.from_utf8(envelope[(place - 2)..]) else {
        unreachable("digits and spaces are text");
    };
    return socket.protocol.send_text_prefixed(prefix, words);
};

/// Says goodbye after what is queued. `Listener.close` comes when it is over.
pub const Socket.close := fn(socket: *mut Socket, code: websocket.CloseCode = .normal, reason: String = "")
requires code.is_sendable()
{
    socket.protocol.close(code, reason);
};

pub const TopicError := union {
    closed;
    /// Empty, past `TOPIC_BYTES_MAX` or with a control character.
    malformed;
    /// Past `HubOptions.topics_per_socket_max`.
    too_many;
};

/// Joins a topic of this route. Joining twice is joining once.
pub const Socket.subscribe := fn(socket: *mut Socket, topic: String) -> Result(void, TopicError) {
    if socket.is_gone {
        return .error(.closed);
    }
    if topic == "" or topic.count > TOPIC_BYTES_MAX or topic.bytes()
        |> iter.any(fn(byte) *byte < 0x20 or *byte == 0x7F) {
            return .error(.malformed);
        }
    if socket.topics.has(.some(topic)) {
        return .value(.{});
    }
    if socket.topics.count >= socket.hub.shared.options.topics_per_socket_max {
        return .error(.too_many);
    }
    socket.topics.push(topic);
    context.live.set(socket.object, TOPICS, socket.topics.count);
    socket.presence_tell(topic, true);
};

pub const Socket.unsubscribe := fn(socket: *mut Socket, topic: String) {
    let .some(index) := socket.topics.index_of(topic) else {
        return;
    };
    socket.topics.remove(index);
    context.live.set(socket.object, TOPICS, socket.topics.count);
    socket.presence_tell(topic, false);
};

/// `Hub.publish` at once and to this socket's route, itself included where it is on the topic. How many took it.
pub const Socket.publish := fn(socket: *mut Socket, topic: String, message: websocket.Message) -> u64 {
    return socket.hub.send_all(socket.route, .some(topic), message);
};

/// Calls `visit` with every open connection of this route that is on `topic`: who is here.
pub const Socket.peers := fn(socket: *mut Socket, topic: String, $visit: fn(peer: *mut Socket)) {
    for slot in socket.hub.shared.sockets {
        if let .some(peer) := *slot and peer.route == socket.route and peer.topics.has(.some(topic)) {
            visit(peer);
        }
    }
};

const Socket.presence_tell := fn(socket: *mut Socket, topic: String, is_here: b8) {
    socket.told(@trace("websocket.presence") { (socket.calls.presence)(socket.calls.state, socket, topic, is_here) });
};

/// Ends the connection where its listener failed.
const Socket.told := fn(socket: *mut Socket, answered: Result(void, error.Error)) {
    if let .error(failure) := answered {
        context.live.failed(socket.object, failure.name);
        log.count("http.websocket_failures", 1);
        log.error(
            "a websocket's listener failed",
            .{ request = socket.id, route = socket.route, subject = socket.subject, reason = failure },
        );
        socket.protocol.close(.internal_error);
    }
};

// What the server calls, on its one thread.

/// Lets the hub watch its sockets with the server's watcher, under the keys from `key_first` on.
pub const Hub.serve := fn(hub: Hub, watcher: *net.Watcher, key_first: u64, waker: Waker) {
    hub.shared.watcher = .some(watcher);
    hub.shared.key_first = key_first;
    hub.shared.waker.locked(
        fn[waker](held) {
            *held = .some(waker);
        },
    );
    hub.shared.watching.locked(
        fn(watching) {
            watching.is_served = true;
        },
    );
};

/// Ends every connection that is left, before the server closes its watcher. Orders are still taken, and nothing wakes
/// for them.
pub const Hub.serve_end := fn(hub: Hub) {
    let shared := hub.shared;
    hub.sessions_unwatch();
    for slot in shared.sockets {
        if let .some(socket) := *slot {
            hub.remove(socket, .going_away, "the server closed");
        }
    }
    shared.waker.locked(
        fn(held) {
            *held = .none;
        },
    );
    shared.watcher = .none;
};

pub const Hub.sockets_max := fn(hub: Hub) -> u64 {
    return hub.shared.sockets.count;
};

pub const Hub.count := fn(hub: Hub) -> u64 {
    return hub.shared.open_count;
};

pub const HubRefusal := struct {
    status: http.Status;
    reason: String;
};

/// Whom a websocket of this request counts for.
const Hub.holder_of := fn(hub: Hub, exchange: *http.Exchange) -> share.Holder {
    let client := if exchange.is_client_proxy { .none } else { exchange.client };
    return hub.shared.socket_shares.holder_for(exchange.subject, client);
};

/// Why the websocket this request was granted is not taken, `.none` where it is, and then there is a place for it. The
/// server asks before it sends the 101.
pub const Hub.refusal := fn(hub: Hub, exchange: *http.Exchange) -> ?HubRefusal {
    let shared := hub.shared;
    let options := &shared.options;
    let holder := hub.holder_of(exchange);
    let bound: u64 = if exchange.subject == "" { options.per_address_max } else { options.per_account_max };
    let refusal: ?HubRefusal = if hub.has_departed(exchange) {
        .some(.{ status = .unauthorized, reason = "its session ended meanwhile" })
    } else if shared.socket_shares.count(holder) >= bound {
        .some(.{ status = .too_many_requests, reason = "the client holds all the websockets it may" })
    } else if hub.count() == shared.sockets.count and not hub.socket_evict(holder) {
        .some(.{ status = .service_unavailable, reason = "the hub is full, and nobody gives way to this client" })
    } else {
        .none
    };
    if let .some(refused) := refusal {
        // The server logs the reason with the request.
        @trace("websocket.refuse") {
            context.live.add(shared.object, HUB_REFUSED);
            context.live.failed(shared.object, refused.reason);
            log.count("http.websockets_refused", 1);
        }
    }
    return refusal;
};

/// Makes a place for one of `newcomer` in a full hub, as `share.Reason` has the others give way. False where none does.
const Hub.socket_evict := fn(hub: Hub, newcomer: share.Holder) -> b8 {
    let shared := hub.shared;
    let now := context.clock.elapsed();
    let given_up := shared.socket_shares.given_up(
        shared.sockets.count,
        newcomer,
        fn[shared, now](index) {
            let socket := shared.sockets[index]?;
            // Whoever wants to keep a place says something all the time, so a stranger's age counts and not its silence.
            let since := if socket.holder.is_account { socket.heard } else { socket.opened };
            return .some(
                share.Used.{ holder = socket.holder, since = since.nanoseconds(), is_stalled = socket.is_stalled(now) },
            );
        },
    );
    let .some(.{ index, reason }) := given_up else {
        return false;
    };
    let .some(socket) := shared.sockets[index] else {
        return false;
    };
    @trace("websocket.evict") {
        context.live.add(shared.object, HUB_EVICTED);
        log.count("http.websockets_evicted", 1);
        socket.protocol.close(.try_later, "the server is full");
        // As far as it goes at once.
        _ = socket.flush();
        hub.remove(socket, .try_later, f"the hub is full and it gave way: {reason}");
    }
    return true;
};

/// Whether its client only holds its place. A stranger does with any websocket older than `share.GRACE`: whoever wants
/// to keep others out also sends a byte now and then. An account does where it left a ping unanswered for so long.
const Socket.is_stalled := fn(socket: *Socket, now: time.Duration) -> b8 {
    if not socket.holder.is_account {
        return now - socket.opened > share.GRACE;
    }
    return socket.is_pinged and now - socket.heard > socket.hub.shared.options.ping_after + share.GRACE;
};

/// Takes a connection over from the server, with the head of its 101 still to send. On an error the stream is still the
/// server's.
pub const Hub.adopt := fn(
    hub: Hub,
    stream: net.Stream,
    exchange: *http.Exchange,
    head: String,
) -> Result(void, error.Error) {
    let shared := hub.shared;
    let options := &shared.options;
    let .some(wanted) := exchange.attached(Upgrade) else {
        return .error(error.create(.upgrade_missing, "a 101 that no `http.upgrade` answered"));
    };
    let .some(index) := shared.socket_places.next() else {
        return .error(error.create(.sockets_full, "no place for a websocket that was granted one"));
    };
    let frame_bytes := options.limits.frame_bytes_max();
    // The protocol keeps twice the queue's bound.
    let queue_bytes := options.limits.queue_bytes_max * 2;
    let capacity_bytes := options.limits.message_bytes_max + queue_bytes + frame_bytes + 65536;
    let bounds: arena.Options = .{ name = "http websocket", capacity_bytes };
    let mut memory := if let .some(spare) := shared.socket_arenas.take() { spare } else {
        arena.Arena.create(bounds, wanted.site)!
    };
    let made := socket_create(hub, index, &mut memory, stream, exchange, wanted, head);
    let socket := switch made {
        case .value(socket): { socket };
        case .error(failure): {
            memory.destroy();
            return .error(failure);
        };
    };
    if let .some(watcher) := shared.watcher {
        let interest: net.Interest = .{ readable = true, writable = true };
        if let .error(failure) := watcher.watch(stream.socket, shared.key_first + index, interest) {
            context.live.close(socket.object);
            let mut unused := socket.memory;
            unused.destroy();
            return .error(failure);
        }
    }
    shared.sockets[index] = .some(socket);
    shared.socket_places.take();
    shared.open_count += 1;
    hub.held_set(index, socket.session);
    shared.socket_shares.add(socket.holder);
    context.live.set(shared.object, HUB_SOCKETS, shared.open_count);
    log.count("http.websockets_opened", 1);
    log.info("websocket opened", .{ request = socket.id, route = socket.route, subject = socket.subject });
    if not socket.is_resumable {
        socket.told(@trace("websocket.open") { (socket.calls.open)(socket.calls.state, socket) });
    }
};

const socket_create := fn(
    hub: Hub,
    index: u64,
    memory: *mut arena.Arena,
    stream: net.Stream,
    exchange: *http.Exchange,
    wanted: *Upgrade,
    head: String,
) -> Result(*mut Socket, error.Error) {
    let limits := hub.shared.options.limits;
    let now := context.clock.elapsed();
    let mut calls := wanted.calls;
    calls.state = (wanted.calls.copy)(wanted.calls.state, memory)!;
    let protocol := websocket.Protocol.create(memory, .{ role = .server, limits })!;
    let receive := memory.push_uninitialized(u8, limits.frame_bytes_max())!;
    let topics := Topics.create(memory, hub.shared.options.topics_per_socket_max)!;
    let route_kept := exchange.route.copy(memory)!;
    let subject := exchange.subject.copy(memory)!;
    let head_kept := memory.copy(head.bytes())!;
    let socket := memory.push(Socket)!;
    let object := context.live.open(&SOCKET, route_kept, wanted.site);
    context.live.link_set(object, 0, hub.shared.object);
    context.live.capacity_set(object, QUEUED_BYTES, limits.queue_bytes_max);
    context.live.capacity_set(object, TOPICS, hub.shared.options.topics_per_socket_max);
    *socket = .{
        hub,
        index,
        memory = *memory,
        route = route_kept,
        subject,
        subject_digest = subject_digest(subject),
        session = exchange.session,
        client = exchange.client,
        holder = hub.holder_of(exchange),
        id = exchange.id,
        trace = exchange.trace,
        calls,
        is_resumable = wanted.options.is_resumable,
        stream,
        protocol,
        head = head_kept,
        receive,
        topics,
        opened = now,
        heard = now,
        object,
    };
    return .value(socket);
};

/// One of the hub's sockets is ready. `index` is its key without `key_first`.
pub const Hub.ready := fn(hub: Hub, index: u64, ready: net.Ready) {
    let .some(socket) := hub.shared.sockets[index] else {
        // It ended in the same turn the event was reported in.
        return;
    };
    socket.receive_pack();
    if (ready.readable or ready.closed) and socket.receive_end < socket.receive.count {
        switch socket.stream.receive(socket.receive[socket.receive_end..]) {
            case .value(.some(count)): {
                socket.receive_end += count;
                socket.heard = context.clock.elapsed();
                socket.is_pinged = false;
                socket.due = .{};
                context.live.add(socket.object, RECEIVED_BYTES, count);
            };
            case .value(.none): {};
            case .error(failure): {
                hub.remove(socket, socket.protocol.close_code().or(.abnormal), f"{failure}");
                return;
            };
        }
    }
    socket.messages_take();
};

/// Everything that is due: orders of other threads, messages still held, what is queued, pings, goodbyes and ends. A
/// socket that holds nothing, queues nothing and is not yet due is passed over without a look at its clock or its
/// counters; the streams are looked at once in `STREAMS_SWEEP`, since what they wait for is counted in `resume_window`.
pub const Hub.turn := fn(hub: Hub, is_draining: b8) {
    let shared := hub.shared;
    hub.orders_run();
    let now := context.clock.elapsed();
    for slot in shared.sockets {
        if let .some(socket) := *slot {
            if not is_draining and socket.is_idle(now) {
                continue;
            }
            if socket.has_more {
                socket.messages_take();
            }
            if is_draining {
                socket.protocol.close(.going_away, "the server is stopping");
            }
            if let .some((code, reason)) := socket.turn(now) {
                hub.remove(socket, code, reason);
            }
        }
    }
    if now - shared.streams_swept < STREAMS_SWEEP {
        return;
    }
    shared.streams_swept = now;
    for slot in shared.streams {
        if let .some(stream) := *slot and stream.is_expired(shared.options.resume_window, now) {
            hub.stream_free(stream);
        }
    }
};

/// Whether a socket holds messages that wait for its next turn.
pub const Hub.has_more := fn(hub: Hub) -> b8 {
    return hub.shared.more_count > 0;
};

/// Whether `Socket.turn` would change nothing: nothing is held or queued, no goodbye is under way, the interest in
/// writing is already off, no acknowledgement is owed and no time bound has passed.
const Socket.is_idle := fn(socket: *Socket, now: time.Duration) -> b8 {
    if socket.has_more or socket.is_watched_for_writing or socket.head.count > 0 {
        return false;
    }
    if socket.protocol.pending().count > 0 or socket.protocol.is_close_sent or socket.protocol.is_closed() {
        return false;
    }
    if let .some(stream) := socket.resumed and stream.received > socket.acknowledged {
        return false;
    }
    return now <= socket.due;
};

/// Keeps the hub's count of the sockets that hold messages.
const Socket.more_set := fn(socket: *mut Socket, has_more: b8) {
    if socket.has_more == has_more {
        return;
    }
    socket.has_more = has_more;
    let shared := socket.hub.shared;
    if has_more {
        shared.more_count += 1;
    } else {
        shared.more_count -= 1;
    }
};

/// Sends what is queued and says why the connection is over, `.none` where it goes on.
const Socket.turn := fn(socket: *mut Socket, now: time.Duration) -> ?(websocket.CloseCode, String) {
    let options := &socket.hub.shared.options;
    socket.acknowledge();
    let quiet := now - socket.heard;
    if quiet > options.ping_after and not socket.is_pinged {
        socket.is_pinged = true;
        socket.protocol.ping();
    }
    if let .error(failure) := socket.flush() {
        return .some((socket.protocol.close_code().or(.abnormal), f"{failure}"));
    }
    let pending := socket.head.count + socket.protocol.pending().count;
    if let .some(code) := socket.protocol.close_code() and pending == 0 {
        return .some((code, "said goodbye"));
    }
    if socket.protocol.is_close_sent and socket.closing_since is .none {
        socket.closing_since = .some(now);
        context.live.state_set(socket.object, CLOSING);
    }
    if let .some(since) := socket.closing_since and now - since > CLOSE_WAIT {
        return .some((.abnormal, "it never answered the goodbye"));
    }
    if quiet > options.silence_max {
        return .some((.abnormal, "it fell silent"));
    }
    if (pending > 0) != socket.is_watched_for_writing and let .some(watcher) := socket.hub.shared.watcher {
        socket.is_watched_for_writing = pending > 0;
        let key := socket.hub.shared.key_first + socket.index;
        let interest: net.Interest = .{ readable = true, writable = pending > 0 };
        if let .error(failure) := watcher.watch(socket.stream.socket, key, interest) {
            return .some((.abnormal, f"{failure}"));
        }
    }
    socket.due = socket.due_find();
    return .none;
};

/// When the next time bound of the socket falls: the ping, the silence and the wait for an answer to the goodbye.
const Socket.due_find := fn(socket: *Socket) -> time.Duration {
    let options := &socket.hub.shared.options;
    let mut due := socket.heard + options.silence_max;
    if not socket.is_pinged and socket.heard + options.ping_after < due {
        due = socket.heard + options.ping_after;
    }
    if let .some(since) := socket.closing_since and since + CLOSE_WAIT < due {
        due = since + CLOSE_WAIT;
    }
    return due;
};

const Socket.flush := fn(socket: *mut Socket) -> Result(void, net.Error) {
    if socket.head.count == 0 and socket.protocol.pending().count == 0 {
        return .value(.{});
    }
    while socket.head.count > 0 limit none {
        let .some(count) := socket.stream.send(socket.head)! else {
            return .value(.{});
        };
        socket.head = socket.head[count..];
    }
    while socket.protocol.pending().count > 0 limit none {
        let .some(count) := socket.stream.send(socket.protocol.pending())! else {
            break;
        };
        socket.protocol.sent(count);
        context.live.add(socket.object, SENT_BYTES, count);
    }
    context.live.set(socket.object, QUEUED_BYTES, socket.protocol.pending().count);
};

/// Moves what is held to the start of a buffer that ran full, not after each frame: the many small ones a client may send
/// would each move all the others.
const Socket.receive_pack := fn(socket: *mut Socket) {
    let is_worth_it := not socket.has_more or socket.receive_start >= socket.receive.count / 2;
    if socket.receive_end == socket.receive.count and socket.receive_start > 0 and is_worth_it {
        memories.move(socket.receive, socket.receive_start .. socket.receive_end, 0);
        socket.receive_end -= socket.receive_start;
        socket.receive_start = 0;
    }
};

/// Hands the listener what is in, up to one turn's worth, so that a client that sends without end leaves the others
/// theirs.
const Socket.messages_take := fn(socket: *mut Socket) {
    let mut turns := socket.hub.shared.options.messages_per_turn;
    socket.more_set(true);
    while turns > 0 and socket.has_more limit none {
        turns -= 1;
        let received := socket.protocol.receive(socket.receive[socket.receive_start .. socket.receive_end]);
        socket.receive_start += received.consumed;
        if socket.receive_start == socket.receive_end {
            socket.receive_start = 0;
            socket.receive_end = 0;
        }
        switch received.event {
            case .some(.message(message)): {
                context.live.add(socket.object, RECEIVED);
                socket.message_take(message);
            };
            case .some(.closed(_)): { socket.more_set(false); };
            case .none: { socket.more_set(received.consumed > 0 and socket.receive_end > 0); };
        }
    }
};

const Socket.message_take := fn(socket: *mut Socket, message: websocket.Message) {
    if socket.protocol.is_close_sent {
        // It was sent before the goodbye arrived there, and the listener is done.
        return;
    }
    with context.tracing.parent = .some(socket.trace) {
        if not socket.is_resumable {
            socket.told(@trace("websocket.message") { (socket.calls.message)(socket.calls.state, socket, message) });
        } else if let .text(words) := message {
            socket.stream_take(words);
        } else {
            socket.protocol.close(.unsupported, "a resumable stream carries text");
        }
    }
};

/// Ends the connection for good: the topics are left, the listener is told, and all it had is freed. A stream stays for
/// its client to come back to.
const Hub.remove := fn(hub: Hub, socket: *mut Socket, code: websocket.CloseCode, reason: String) {
    let shared := hub.shared;
    socket.is_gone = true;
    socket.more_set(false);
    if let .some(stream) := socket.resumed {
        stream.detach(socket, context.clock.elapsed());
    }
    while socket.topics.count > 0 limit none {
        let left := f"{socket.topics.at(socket.topics.count - 1)}";
        socket.topics.remove(socket.topics.count - 1);
        socket.presence_tell(left, false);
    }
    socket.told(@trace("websocket.close") { (socket.calls.close)(socket.calls.state, socket, code) });
    log.count("http.websockets_closed", 1);
    log.info(
        "websocket closed",
        .{
            request = socket.id,
            route = socket.route,
            subject = socket.subject,
            code,
            reason,
            open_for = context.clock.elapsed() - socket.opened,
        },
    );
    shared.sockets[socket.index] = .none;
    shared.socket_places.give(socket.index);
    shared.open_count -= 1;
    hub.held_set(socket.index, .none);
    shared.socket_shares.remove(socket.holder);
    context.live.set(shared.object, HUB_SOCKETS, shared.open_count);
    if let .some(watcher) := shared.watcher {
        watcher.unwatch(socket.stream.socket);
    }
    socket.stream.close();
    context.live.close(socket.object);
    // The socket itself stands in its memory, so that is taken out first.
    shared.socket_arenas.give(socket.memory);
};

// Resumable streams.

/// The messages a client may still ask for, the oldest first.
const Replay := struct {
    /// Room for twice `bytes_max`: the oldest message leaves by `bytes_start` moving on, and what is kept moves back to
    /// the start once, when the end is reached, not for each message that comes.
    bytes: Slice(*mut u8);
    bytes_max: u64;
    /// Where the oldest message begins, and how many bytes all that are kept make.
    bytes_start: u64 = 0;
    used: u64 = 0;
    /// Room for twice `messages_max`, laid out the same way.
    lengths: Slice(*mut u64);
    messages_max: u64;
    lengths_start: u64 = 0;
    count: u64 = 0;
    /// The number of the oldest that is kept.
    first: u64 = 1;
    /// The number of the last that was sent.
    sent: u64 = 0;
};

/// The lengths of the messages that are kept, the oldest first.
const Replay.lengths_kept := fn(replay: *Replay) -> Slice(*u64) {
    return replay.lengths[replay.lengths_start .. replay.lengths_start + replay.count];
};

/// Lets go of the `count` oldest at once. Nothing moves: the start of what is kept does.
const Replay.drop_first := fn(replay: *mut Replay, count: u64)
requires count <= replay.count
{
    let mut bytes: u64 = 0;
    for length in replay.lengths[replay.lengths_start .. replay.lengths_start + count] {
        bytes += *length;
    }
    replay.lengths_start += count;
    replay.bytes_start += bytes;
    replay.count -= count;
    replay.used -= bytes;
    replay.first += count;
    if replay.count == 0 {
        replay.lengths_start = 0;
        replay.bytes_start = 0;
    }
};

/// Moves what is kept back to the start of both arrays, for when one of them has no room at its end.
const Replay.pack := fn(replay: *mut Replay) {
    memories.move(replay.lengths, replay.lengths_start .. replay.lengths_start + replay.count, 0);
    memories.move(replay.bytes, replay.bytes_start .. replay.bytes_start + replay.used, 0);
    replay.lengths_start = 0;
    replay.bytes_start = 0;
};

/// Lets go all up to `number`, which the client has.
const Replay.trim := fn(replay: *mut Replay, number: u64) {
    if number >= replay.first {
        replay.drop_first(math.min(number - replay.first + 1, replay.count));
    }
};

/// Numbers a message and keeps it, the oldest giving way. One too long to keep leaves an empty window behind it, so that a
/// client that missed it begins anew and does not miss it unseen.
const Replay.append := fn(replay: *mut Replay, words: String) -> u64 {
    replay.sent += 1;
    let fits := words.count <= replay.bytes_max;
    let mut dropped: u64 = if replay.count == replay.messages_max { 1 } else { 0 };
    let mut left := replay.used;
    for (index, length) in replay.lengths_kept() |> iter.enumerate() {
        if index >= dropped and left + words.count <= replay.bytes_max {
            break;
        }
        left -= *length;
        dropped = index + 1;
    }
    replay.drop_first(dropped);
    if not fits {
        replay.first = replay.sent + 1;
        return replay.sent;
    }
    let has_length_room := replay.lengths_start + replay.count < replay.lengths.count;
    let has_byte_room := replay.bytes_start + replay.used + words.count <= replay.bytes.count;
    if not (has_length_room and has_byte_room) {
        replay.pack();
    }
    replay.lengths[replay.lengths_start + replay.count] = words.count;
    replay.count += 1;
    let end := replay.bytes_start + replay.used;
    memories.copy(replay.bytes[end .. end + words.count], words.bytes());
    replay.used += words.count;
    return replay.sent;
};

/// What outlives a connection.
const Stream := struct {
    index: u64;
    memory: arena.Arena;
    route: String;
    /// Whose it is. Only the same subject goes on with it, whoever has the token.
    subject: String;
    subject_digest: ?Subject;
    /// The one that went on with it last.
    session: ?s64;
    /// The client that began it or went on with it last.
    holder: share.Holder;
    token: http.SecretText;
    /// `.none` while its client is away, since `detached`.
    socket: ?*mut Socket;
    detached: time.Duration = .{};
    topics: Topics;
    replay: Replay;
    /// The number of the client's last message.
    received: u64 = 0;
};

const Stream.is_expired := fn(stream: *Stream, window: time.Duration, now: time.Duration) -> b8 {
    return stream.socket is .none and now - stream.detached > window;
};

/// Remembers the topics, so that what is published meanwhile is kept for the client.
const Stream.detach := fn(stream: *mut Stream, socket: *mut Socket, now: time.Duration) {
    stream.topics.count = 0;
    for index in 0 .. socket.topics.count {
        stream.topics.push(socket.topics.at(index));
    }
    stream.socket = .none;
    stream.detached = now;
    socket.resumed = .none;
};

const Hub.stream_free := fn(hub: Hub, stream: *mut Stream) {
    if let .some(socket) := stream.socket {
        socket.resumed = .none;
    }
    hub.shared.streams[stream.index] = .none;
    hub.shared.stream_places.give(stream.index);
    hub.held_set(hub.shared.sockets.count + stream.index, .none);
    hub.shared.stream_shares.remove(stream.holder);
    context.live.subtract(hub.shared.object, HUB_STREAMS);
    hub.shared.stream_arenas.give(stream.memory);
};

/// The waiting stream that gives way for one more of `holder`, as `share.Reason` has it, or the oldest of `holder`
/// alone.
const Hub.stream_evict := fn(hub: Hub, holder: share.Holder, is_own: b8) {
    let shared := hub.shared;
    let given_up := shared.stream_shares.given_up(
        shared.streams.count,
        holder,
        fn[shared, holder, is_own](index) {
            let stream := shared.streams[index]?;
            if stream.socket is .some(_) or (is_own and stream.holder != holder) {
                return .none;
            }
            // Its client is away, so nothing of it goes on.
            return .some(
                share.Used.{ holder = stream.holder, since = stream.detached.nanoseconds(), is_stalled = true },
            );
        },
    );
    if let .some(.{ index, reason }) := given_up and let .some(stream) := shared.streams[index] {
        @trace("websocket.stream_evict") {
            context.live.add(shared.object, HUB_EVICTED);
            log.count("http.websocket_streams_evicted", 1);
            log.info(
                "a waiting websocket stream gave its place to another",
                .{ route = stream.route, subject = stream.subject, is_own, reason },
            );
            hub.stream_free(stream);
        }
    }
};

/// Whether the client of `socket` may hold one stream more, for which its own oldest waiting one goes.
const Hub.stream_share_make := fn(hub: Hub, socket: *mut Socket) -> b8 {
    let shared := hub.shared;
    let options := &shared.options;
    let bound: u64 = if socket.subject == "" { options.streams_per_address_max } else { options.streams_per_account_max };
    if shared.stream_shares.count(socket.holder) >= bound {
        hub.stream_evict(socket.holder, true);
    }
    return shared.stream_shares.count(socket.holder) < bound;
};

const Hub.stream_place := fn(hub: Hub) -> ?u64 {
    return hub.shared.stream_places.next();
};

/// The client is told to come back, and finds the stream it asked for as it was.
const Hub.stream_refuse := fn(hub: Hub, socket: *mut Socket) {
    @trace("websocket.stream_refuse") {
        context.live.add(hub.shared.object, HUB_REFUSED);
        log.count("http.websocket_streams_refused", 1);
        log.info(
            "a websocket stream found no place",
            .{ request = socket.id, route = socket.route, subject = socket.subject },
        );
        socket.protocol.close(.try_later, "there is no place for another stream");
    }
};

/// Begins a stream on `socket`, `.none` where there is no place for one.
const Hub.stream_create := fn(hub: Hub, socket: *mut Socket) -> Result(?*mut Stream, error.Error) {
    let shared := hub.shared;
    let holder := socket.holder;
    if not hub.stream_share_make(socket) {
        return .value(.none);
    }
    if hub.stream_place() is .none {
        hub.stream_evict(holder, false);
    }
    let .some(index) := hub.stream_place() else {
        return .value(.none);
    };

    let mut drawn: u8[TOKEN_BYTES] = .{};
    secrets.entropy_fill(drawn[..])!;
    let options := &shared.options;
    let capacity_bytes := options.replay_bytes_max * 2 + 131072;
    let mut memory := if let .some(spare) := shared.stream_arenas.take() { spare } else {
        arena.Arena.create(.{ name = "http websocket stream", capacity_bytes })!
    };
    let made := stream_make(options, &mut memory, index, holder, socket, drawn[..]);
    secrets.wipe(drawn[..]);
    let stream := switch made {
        case .value(stream): { stream };
        case .error(failure): {
            memory.destroy();
            return .error(failure);
        };
    };
    shared.streams[index] = .some(stream);
    shared.stream_places.take();
    hub.held_set(shared.sockets.count + index, stream.session);
    shared.stream_shares.add(holder);
    context.live.add(shared.object, HUB_STREAMS);
    socket.resumed = .some(stream);
    socket.acknowledged = 0;
    return .value(.some(stream));
};

const stream_make := fn(
    options: *HubOptions,
    memory: *mut arena.Arena,
    index: u64,
    holder: share.Holder,
    socket: *mut Socket,
    drawn: Slice(*u8),
) -> Result(*mut Stream, arena.OutOfMemory) {
    let route_kept := socket.route.copy(memory)!;
    let subject := socket.subject.copy(memory)!;
    let token := encoding.hex_encode(memory, drawn)!;
    let bytes := memory.push_uninitialized(u8, options.replay_bytes_max * 2)!;
    let lengths := memory.push_slice(u64, options.replay_messages_max * 2)!;
    let topics := Topics.create(memory, options.topics_per_socket_max)!;
    let stream := memory.push(Stream)!;
    *stream = .{
        index,
        memory = *memory,
        route = route_kept,
        subject,
        subject_digest = socket.subject_digest,
        session = socket.session,
        holder,
        token = .{ text = token },
        socket = .some(socket),
        topics,
        replay = .{ bytes, lengths, bytes_max = options.replay_bytes_max, messages_max = options.replay_messages_max },
    };
    return .value(stream);
};

/// Begins a stream and tells the client its token, with `s` where it asked for one that is gone.
const Socket.stream_begin := fn(socket: *mut Socket, is_anew: b8) {
    let stream := switch socket.hub.stream_create(socket) {
        case .value(.some(stream)): { stream };
        case .value(.none): {
            socket.hub.stream_refuse(socket);
            return;
        };
        case .error(failure): {
            socket.told(.error(failure));
            return;
        };
    };
    let kind := if is_anew { "s" } else { "n" };
    if socket.protocol.send_text(f"{kind} {stream.token.reveal()}") is .error(_) {
        socket.protocol.close(.try_later);
        return;
    }
    socket.told(@trace("websocket.open") { (socket.calls.open)(socket.calls.state, socket) });
};

const Socket.stream_take := fn(socket: *mut Socket, words: String) {
    let .some(stream) := socket.resumed else {
        if words == "h" {
            socket.stream_begin(false);
        } else if let .some(rest) := text.strip_prefix(words, "r ") {
            socket.stream_resume(rest);
        } else {
            socket.protocol.close(.policy, "a stream starts with h or r");
        }
        return;
    };
    if let .some(rest) := text.strip_prefix(words, "a ") {
        let .value(number) := u64.parse(rest) else {
            socket.protocol.close(.policy, "an acknowledgement is a, a number");
            return;
        };
        if number > stream.replay.sent {
            socket.protocol.close(.policy, "that message was never sent");
            return;
        }
        stream.replay.trim(number);
        return;
    }
    let .some(rest) := text.strip_prefix(words, "m ") else {
        socket.protocol.close(.policy, "a stream carries m or a");
        return;
    };
    let .some((digits, content)) := text.cut(rest, " ") else {
        socket.protocol.close(.policy, "a message is m, a number and the text");
        return;
    };
    let .value(number) := u64.parse(digits) else {
        socket.protocol.close(.policy, "a message is m, a number and the text");
        return;
    };
    if number <= stream.received {
        // Sent again, since the client left before it heard that it came.
        return;
    }
    if number != stream.received + 1 {
        socket.protocol.close(.policy, "a message is missing before this one");
        return;
    }
    stream.received = number;
    socket.told(@trace("websocket.message") { (socket.calls.message)(socket.calls.state, socket, .text(content)) });
};

/// One acknowledgement a turn, whatever came in it.
const Socket.acknowledge := fn(socket: *mut Socket) {
    if let .some(stream) := socket.resumed and stream.received > socket.acknowledged {
        if socket.protocol.send_text(f"a {stream.received}") is .value(_) {
            socket.acknowledged = stream.received;
        }
    }
};

/// Goes on with the stream `<token> <seen>` names, or begins a new one where that is not to be had.
const Socket.stream_resume := fn(socket: *mut Socket, asked: String) {
    let hub := socket.hub;
    let parsed := text.cut(asked, " ").map(fn(parts) (parts.0, u64.parse(parts.1)));
    let .some((token, .value(seen))) := parsed else {
        socket.protocol.close(.policy, "a resume is r, a token and a number");
        return;
    };
    // Each is compared whatever matched before, so the time says nothing about a token that was guessed.
    let mut found: ?*mut Stream = .none;
    for slot in hub.shared.streams {
        if let .some(stream) := *slot and secrets.equal(
            secrets.sensitive(stream.token.reveal()),
            secrets.sensitive(token),
        ) {
            found = .some(stream);
        }
    }
    let .some(stream) := found else {
        socket.stream_begin(true);
        return;
    };
    if stream.route != socket.route or stream.subject != socket.subject {
        // Left alone: somebody who found a token cannot end the stream of whom it belongs to.
        log.warn(
            "a websocket stream was asked for by somebody else",
            .{ request = socket.id, route = socket.route, subject = socket.subject },
        );
        socket.stream_begin(true);
        return;
    }
    let now := context.clock.elapsed();
    let is_kept := seen <= stream.replay.sent and seen + 1 >= stream.replay.first;
    if not is_kept or stream.is_expired(hub.shared.options.resume_window, now) {
        hub.stream_free(stream);
        socket.stream_begin(true);
        return;
    }
    if stream.holder != socket.holder {
        // It counts for the address its client has now. Otherwise one client could begin streams without end and have
        // others take them over.
        if not hub.stream_share_make(socket) {
            hub.stream_refuse(socket);
            return;
        }
        hub.shared.stream_shares.remove(stream.holder);
        stream.holder = socket.holder;
        hub.shared.stream_shares.add(stream.holder);
    }
    if let .some(previous) := stream.socket {
        // The client is back before anyone noticed that it left.
        stream.detach(previous, now);
        previous.protocol.close(.policy, "the stream goes on over another connection");
    }
    stream.socket = .some(socket);
    stream.session = socket.session;
    hub.held_set(hub.shared.sockets.count + stream.index, stream.session);
    socket.resumed = .some(stream);
    socket.acknowledged = stream.received;
    stream.replay.trim(seen);
    socket.catch_up(stream);
    for index in 0 .. stream.topics.count {
        if let .error(failure) := socket.subscribe(stream.topics.at(index)) {
            log.warn("a stream could not join a topic again", .{ request = socket.id, reason = failure });
        }
    }
    socket.told(@trace("websocket.resumed") { (socket.calls.resumed)(socket.calls.state, socket) });
};

const Socket.catch_up := fn(socket: *mut Socket, stream: *mut Stream) {
    let mut is_sent := socket.protocol.send_text(f"r {stream.token.reveal()} {stream.received}") is .value(_);
    let mut start := stream.replay.bytes_start;
    for (index, length) in stream.replay.lengths_kept() |> iter.enumerate() {
        let .value(words) := text.from_utf8(stream.replay.bytes[start .. start + *length]) else {
            unreachable("a text was kept");
        };
        is_sent = is_sent and socket.numbered_send(stream.replay.first + index, words) is .value(_);
        start += *length;
    }
    if not is_sent {
        socket.protocol.close(.try_later, "the queue does not hold what was missed");
    }
};
