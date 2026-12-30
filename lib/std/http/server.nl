//! The server: it takes connections, reads requests, has a router answer them and writes the answers.
//!
//! ```nya
//! pub const main := fn() -> Result(void, error.Error) {
//!     http.serve(&API, .{ port = 8080, workers = 4, stops_on_signal = true })!;
//! };
//! ```
//!
//! One thread, the one that calls `run` or `step`, owns every socket. Handlers run on `workers` threads, or on that one
//! thread with none, where a seed gives the same bytes in the same order every time. It speaks HTTP/1.1 without TLS, so
//! what faces the network is a proxy, and a server that is not on loopback names it or says that there is none.
//!
//! # What bounds a client
//!
//! Each phase of a request has its time, `Times`, counted from its start, so bytes that trickle in win nothing. Heads,
//! bodies, connections and what a handler may allocate have their sizes. Past a bound the client gets the status that
//! says so and is closed.
//!
//! A request is let in on its head: its route's requirements run, all but those that read the body, and only then is the
//! client told to go on and a buffer taken for what its route allows. Until then a connection has room for a head and a
//! few KiB, so whoever may not call costs no more than that.
//!
//! Connections are shared as `std/http/share` says. A client holds `ServerOptions.connections_per_client_max` at most, and
//! past it its own oldest idle one gives way. Where all are taken, the oldest idle one of whoever holds most does. Only
//! where none is idle does a request under way lose its place, one that waits for a client that holds more than the
//! newcomer would. Where there is none either, the newcomer is refused.
//!
//! The bodies that did not fit behind their heads share `ServerOptions.bodies_bytes_max`. Past it the largest one still
//! coming is refused with a 503.
//!
//! What is refused or given up is counted in `context.live` and in the metrics, and is a span of its own.
//!
//! # What a developer sees
//!
//! Every request is one line, `http request`, with its id, route, status, sizes and the time of each phase, in the trace
//! its client sent. A request that got no answer, or not all of it, is a warning that says why. `context.live` lists the
//! server, and each connection with its phase, its route while it is answered, and its numbers.
//!
//! # What its tests have to show, once they run
//!
//! 1. Fuzz `RequestParser` beside a small reference parser, the input split at every byte: the same result, the same
//!    `consumed`, no trap.
//! 2. A corpus of pipelined smuggling attempts against the whole server: the answers are counted, and nothing after a
//!    refusal is ever handled.
//! 3. Simulate 1024 slow clients of one address and of one /64, a byte at a time, beside an honest one: it is served, and
//!    memory stays below a ceiling.
//! 4. Simulate workers with overtime, resets, places taken again and a drain: no answer on another connection, no read of
//!    what was never written.
//! 5. Simulate `Once`: two equal requests at once, a crash between the write and the kept answer, an answer past its
//!    bound, a full store, each status of a refusal. The write happens once, and other callers are served.
//! 6. Fuzz every header the server and the client read, `traceparent`, `Range`, `If-None-Match`, `Cookie`,
//!    `X-Forwarded-For`, `Retry-After` and those of rate limits, with any UTF-8 and with extreme dates and numbers: no
//!    trap.
//! 7. Webhooks as a property: digits moved between id and timestamp, extreme timestamps, replays, an `attach` that fails.
//!    No trap, never run twice, never stuck.
//! 8. Fuzz and simulate websockets: frames, a resume among disconnects, a sign-out during the upgrade with every order
//!    taken, and `stream.js` with a message past the bound.
//! 9. Simulate the client with a hostile server and resolver: redirects, rebinding, internal addresses. No connection is
//!    made, not only no request sent.
//! 10. Over all routes and methods as a property: no handler runs and no body is read unless every requirement above
//!     gave. With it a model of `std/permission`, where no change by a bound actor takes from a higher subject, and a
//!     budget of instructions for a form of 64 KiB of distinct names.
scope server;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const contexts := scope "std/context";
const convert := scope "std/convert";
const error := scope "std/error";
const guard := scope "std/http/guard";
const http := scope "std/http";
const iter := scope "std/iter";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const memories := scope "std/memory";
const meta := scope "std/meta";
const net := scope "std/net";
const route := scope "std/http/route";
const router := scope "std/http/router";
const share := scope "std/http/share";
const signal := scope "std/platform/signal";
const sockets := scope "std/http/sockets";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";

pub const WORKERS_MAX: u32 = 64;

/// What a connection has room for behind the longest head, so that a small body needs no buffer of its own.
const BODY_START_BYTES: u64 = 4096;

/// The largest body that is copied behind the head of its answer, `Shared.answer_join`.
const ANSWER_JOIN_BYTES_MAX: u64 = 16384;

/// The bytes one read of a connection that is being closed takes, and throws away.
const LINGER_READ_BYTES: u64 = 4096;

/// So long after it last read a part, a client that does not read its answer may lose its place to another.
const WRITE_PATIENCE: time.Duration = time.seconds(5);

/// What has to come of a request before it counts as going on: a client that sends a byte now and then only holds its
/// place.
const PROGRESS_BYTES: u64 = 16384;

/// How often time bounds are looked at while nothing else happens.
const SWEEP: time.Duration = time.milliseconds(250);

/// One turn takes no more, so that a flood of connections leaves those that are open their time.
const ACCEPTS_PER_TURN: u64 = 64;

const EVENTS_PER_TURN: u64 = 256;

/// How many proxies that name no client are remembered, so that each is warned of once.
const SILENT_PROXIES_MAX: u64 = 64;

/// For a client the server has no memory or no patience left to answer properly.
const BARE_ANSWER: String =
    "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nRetry-After: 1\r\nConnection: close\r\n\r\n";

const LOOPBACK_NAMES: Slice(*String) = .{ "localhost", "127.0.0.1", "::1" };

const KEY_PUBLIC: u64 = 0;
const KEY_INTERNAL: u64 = 1;
const KEY_WAKE: u64 = 2;
const KEYS_FIRST: u64 = 16;

/// How long each phase may take.
pub const Times := struct {
    /// Between two requests of a connection, and before its first.
    idle: time.Duration = time.seconds(5);
    /// From a request's first byte to the end of its head.
    head: time.Duration = time.seconds(5);
    /// From there to the end of its body.
    body: time.Duration = time.seconds(30);
    /// The wait for a worker and the handler. No handler can be stopped, so with workers the client is answered and the
    /// handler runs on, its connection's place taken until it returns. Without workers the bound is only logged.
    handler: time.Duration = time.seconds(30);
    write: time.Duration = time.seconds(30);
    /// How long a client that was answered early may go on sending what nobody reads. Closing at once would reset the
    /// connection, and the client would never see the answer.
    linger: time.Duration = time.milliseconds(500);
    /// What a stop leaves the requests and websockets there are.
    drain: time.Duration = time.seconds(5);
    /// How long `close` waits for handlers that still run.
    grace: time.Duration = time.seconds(10);
};

/// A second port, for what must never be public.
pub const Internal := struct {
    /// Everything it answers: `http.routers("internal", .{ METRICS, API })` serves the public routes there too.
    router: *router.Router;
    host: net.Host = net.Host.loopback_v4;
    port: u16;
};

pub const ServerOptions := struct {
    name: String = "http";
    host: net.Host = net.Host.loopback_v4;
    /// 0 lets the host pick one, which `Server.address` tells.
    port: u16 = 0;
    internal: ?Internal = .none;
    /// The proxies in front. Only from them is `X-Forwarded-For` or `X-Forwarded-Proto` believed.
    trusted_proxies: Slice(*http.Network) = .{};
    /// Allows an address that is not loopback without a proxy in front, where nothing speaks TLS.
    is_exposed_directly: b8 = false;
    /// The names it serves, in lower case and without a port. Any other gets a 421. Empty on loopback means loopback's
    /// names, so a page whose name was pointed at this machine reaches nothing. Elsewhere it means every name.
    hosts: Slice(*String) = .{};
    /// `http.SecurityHeaders.without(...)` for what the proxy writes.
    security: http.SecurityHeaders = .{};
    services: guard.Services = .{};
    /// A route may bound its body otherwise, `Route.body_bytes_max`.
    limits: http.RequestLimits = .{};
    times: Times = .{};
    /// A full server closes an idle one, or one that waits for its client as `share.Reason` says. That does not hold off
    /// an attacker with addresses in as many networks as this, a /48 or an IPv4 address each, who begins a request on
    /// every one again and again: a head may take `Times.head`, less than `share.GRACE`. A proxy in front has to.
    connections_max: u32 = 1024;
    /// Of one client, `net.Host.customer`, or requests at once of one behind a trusted proxy. This machine itself is not
    /// counted, and neither is a proxy. For one more the client's oldest idle one is closed, and without one it gets a
    /// 503, or a 429 behind a proxy.
    connections_per_client_max: u32 = 64;
    /// Those that find no place get a 503. This many are told so at a time, and of more the first ones are closed before they may have read it.
    refusals_max: u32 = 64;
    /// What all bodies together hold that did not fit behind their heads. Past it the client that holds most of it
    /// loses its largest one still coming, with a 503. A route that allows a larger one than this never gets it.
    bodies_bytes_max: u64 = 268435456;
    /// What one exchange may allocate, its answer among it.
    exchange_bytes_max: u64 = 67108864;
    /// At most `WORKERS_MAX`.
    workers: u32 = 0;
    /// What the workers' handlers find in `context`, `context.for_thread(.{ ... })`. `.none` is the caller's effects and
    /// nothing else. Its `allocator` is not taken: each worker has an arena of its own, `worker_bytes_max`, since only one
    /// thread may push into one. A container that handlers on several workers grow under a `Mutex` is given an arena made
    /// for it, which is used under that lock alone.
    context: ?contexts.Context = .none;
    /// The capacity of each worker's `context.allocator`. It is emptied when the server closes and never before, so what a
    /// handler keeps for its thread stays, and what it makes for one request belongs in `exchange.memory`.
    worker_bytes_max: u64 = 268435456;
    /// Ctrl and C or a SIGTERM drains the server and ends `run`. Only the first server of a program may, before its
    /// other threads start.
    stops_on_signal: b8 = false;
};

// What `context.live` shows.

const CONNECTIONS: u64 = 0;
const REQUESTS: u64 = 1;
const REFUSED: u64 = 2;
const UNANSWERED: u64 = 3;
const EVICTED: u64 = 4;
const REQUESTS_REFUSED: u64 = 5;
const BODY_BYTES: u64 = 6;
const BODIES_REFUSED: u64 = 7;
const UNNAMED: u64 = 8;
const RUNNING: u64 = 0;
const DRAINING: u64 = 1;
const STOPPED: u64 = 2;
const SERVER: live.Kind = .{
    name = "http server",
    numbers = .{
        .{ name = "connections", bound = .evicts },
        .{ name = "requests" },
        .{ name = "connections refused" },
        .{ name = "requests unanswered" },
        .{ name = "connections evicted" },
        .{ name = "requests refused by the server" },
        .{ name = "bodies held", unit = .bytes, bound = .refuses },
        .{ name = "bodies refused for room" },
        .{ name = "requests whose proxy named no client" },
    },
    states = .{ "running", "draining", "stopped" },
};

const ANSWERED: u64 = 0;
const RECEIVED_BYTES: u64 = 1;
const SENT_BYTES: u64 = 2;
const CONNECTION: live.Kind = .{
    name = "http connection",
    numbers = .{
        .{ name = "requests answered" },
        .{ name = "received", unit = .bytes },
        .{ name = "sent", unit = .bytes },
    },
    states = .{ "idle", "reading a head", "reading a body", "handling", "held back", "writing", "abandoned" },
    links = .{ "server" },
};

/// As `CONNECTION.states` counts them.
const Phase := enum u8 {
    idle = 0;
    head = 1;
    body = 2;
    handling = 3;
    /// Answered, until `Exchange.release_at`.
    held = 4;
    writing = 5;
    /// The client is gone, and the handler that has its request still runs.
    abandoned = 6;
};

// Whose a request is while it is handled: the server's thread may take it back until a worker took it.
const JOB_NONE: u32 = 0;
const JOB_QUEUED: u32 = 1;
const JOB_RUNNING: u32 = 2;
const JOB_DONE: u32 = 3;

/// What is asked of the router.
const Step := enum {
    /// All of it: the request came in one piece.
    whole;
    /// Whether the body may come.
    admit;
    /// The rest, now that it came.
    handle;
};

const Connection := struct {
    index: u64;
    /// Holds this and `head_receive`.
    kept: arena.Arena;
    /// The exchange's, reset after each.
    memory: arena.Arena;
    /// `.none` once it is somebody else's or closed.
    stream: ?net.Stream;
    peer: net.Host;
    is_internal: b8;
    /// The client: the peer, or behind a proxy whom its request is from while there is one.
    holder: share.Holder = .{};
    is_from_proxy: b8;
    object: live.Object;
    phase: Phase = .idle;
    /// When the phase began.
    since: time.Duration;
    /// The clock before which `Shared.time_check` finds nothing to do for this phase, zero where it has to look.
    due: time.Duration = .{};
    /// When the client last took a part of the answer, or sent `PROGRESS_BYTES` more of its request.
    progressed: time.Duration = .{};
    /// What came since then.
    arrived: u64 = 0;
    /// The connection's own, with room for a head, or the one in `body_memory`.
    receive: Slice(*mut u8);
    head_receive: Slice(*mut u8);
    /// Taken for a body that does not fit behind its head, once its caller was let in, until the request ends.
    body_memory: ?arena.Arena = .none;
    /// What of it is used, as `Shared.body_bytes` counts it.
    body_held: u64 = 0;
    received: u64 = 0;
    parser: http.RequestParser;
    /// The head passed `head_take`.
    is_head_taken: b8 = false;
    /// The bytes of `receive` the request took.
    consumed: u64 = 0;
    request: http.Request;
    exchange: ?http.Exchange = .none;
    status: http.Status = .ok;
    /// Why it was refused, for the log.
    reason: String = "";
    keeps_alive: b8 = true;
    job: atomic.Atomic(u32) = .{};
    step: Step = .whole;
    /// The requirements that need the head alone let it pass, and nothing told them yet how it ends.
    is_admitted: b8 = false;
    /// Which worker has it, `WORKERS_MAX` for none.
    worker: atomic.Atomic(u32) = .{ value = WORKERS_MAX };
    head_rest: Slice(*u8) = .{};
    body_rest: Slice(*u8) = .{};
    answer_bytes: u64 = 0;
    interest: net.Interest = .{ readable = true };
    /// There may be a whole request in `receive` although the socket has nothing to read.
    has_more: b8 = false;
    /// `context.clock.elapsed()` at each step of the request.
    begun: time.Duration;
    /// How long its requirements took before its body was read.
    admitting: time.Duration = .{};
    read: time.Duration = .{};
    taken: time.Duration = .{};
    handled: time.Duration = .{};
    is_overtime_logged: b8 = false;
};

/// A connection that was answered and closed for sending, and is read until its client leaves or its time is up.
const Linger := struct {
    stream: net.Stream;
    until: time.Duration;
};

@synchronizes
const Shared := struct {
    options: ServerOptions;
    table: *router.Router;
    object: live.Object;
    queue: ?thread.Channel(u64);
    threads: thread.Thread[];
    /// The `context.allocator` of each worker.
    worker_memories: Slice(*mut arena.Arena);
    waker: net.Datagram;
    waker_address: net.Address;
    is_woken: atomic.Atomic(b8) = .{};
    is_stopping: atomic.Atomic(b8) = .{};
    is_closed: atomic.Atomic(b8) = .{};
    // Below, the server's own thread alone.
    watcher: net.Watcher;
    listener: ?net.Listener;
    listener_internal: ?net.Listener;
    address: net.Address;
    address_internal: ?net.Address;
    signals: ?signal.Watch;
    connections: Slice(*mut ?*mut Connection);
    /// The places of `connections` that are free.
    connection_places: sockets.Places;
    /// The arenas of connections that ended, emptied for the next ones: a connection costs no system call for its memory.
    kept_arenas: sockets.ArenaPool;
    memory_arenas: sockets.ArenaPool;
    /// How many connections have a request in `receive` that nothing read yet, which `Shared.more_set` keeps, and how
    /// many are in the phase `.held`, which `Shared.phase_set` keeps: neither is counted by a turn.
    more_count: u64 = 0;
    held_count: u64 = 0;
    clients: share.Clients;
    /// The bytes all `body_memory` hold.
    body_bytes: u64 = 0;
    /// What of them each client has, by `share.Holder.number`.
    body_shares: share.Shares;
    silent_proxies: list.Fixed(net.Host, SILENT_PROXIES_MAX) = .{};
    refusal_notice: share.Notice = .{};
    lingers: Slice(*mut ?Linger);
    events: Slice(*mut net.Event);
    /// When the drain began.
    draining: ?time.Duration = .none;
    /// The listeners are let be until then, since the system has no socket left to give.
    accepts_from: ?time.Duration = .none;
};

/// A server that listens. `stop` and `address` are for any thread, all else for the one that runs it.
@synchronizes
pub const Server := struct {
    shared: *mut Shared;
};

/// Listens, answers until it is stopped, and closes. The error `handlers_running` says that a handler did not end within
/// `Times.grace`; what a program must then leave alone is told at `Server.close`.
pub const serve := fn(
    table: *router.Router,
    options: ServerOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(void, error.Error) {
    let running := Server.create(table, options, site)!;
    let ended := running.run();
    let running_still := running.close(site);
    ended!;
    if running_still.view().count > 0 {
        return .error(error.create(.handlers_running, "a handler still runs after the server closed"));
    }
};

/// Binds the ports and starts the workers. `table` and the lists in `options` are constants or outlive the server.
pub const Server.create := fn(
    table: *router.Router,
    options: ServerOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Server, error.Error)
requires options.connections_max > 0 and options.connections_per_client_max > 0 and options.refusals_max > 0
    and options.worker_bytes_max > 0 and options.workers <= WORKERS_MAX and options.bodies_bytes_max >= options.limits.request_bytes_max()
{
    if not share.is_loopback(options.host) and options.trusted_proxies.count == 0 and not options.is_exposed_directly {
        let words := "a server off loopback names its proxy in `trusted_proxies` or sets `is_exposed_directly`";
        return .error(error.create(.exposed_unguarded, words));
    }
    let memory := context.allocator;
    let hub_places := options.services.sockets.map(fn(hub) hub.sockets_max()).or(0);
    let places: u64 = KEYS_FIRST + options.connections_max + options.refusals_max + hub_places;
    _ = net.socket_limit_raise(places + 64, site)!;

    // Whatever was opened is closed again where a later step fails.
    let shared := memory.push(Shared, site)!;
    let connections := memory.push_slice(?*mut Connection, options.connections_max, site)!;
    let connection_places := sockets.Places.create(memory, connections.count)!;
    let kept_arenas := sockets.ArenaPool.create(memory, connections.count)!;
    let memory_arenas := sockets.ArenaPool.create(memory, connections.count)!;
    let clients := share.Clients.create(memory, options.connections_max, site)!;
    let body_shares := share.Shares.create(memory, options.connections_max, site)!;
    let lingers := memory.push_slice(?Linger, options.refusals_max, site)!;
    let events := memory.push_uninitialized(net.Event, EVENTS_PER_TURN, site)!;
    let mut opening: Opening = .{};
    defer opening.undo(site);

    let backlog := options.connections_max + options.refusals_max;
    let name := options.name;
    let listener := net.Listener.open(.{ name, host = .some(options.host), port = options.port, backlog }, site)!;
    opening.listener = .some(listener);
    let mut address_internal: ?net.Address = .none;
    if let .some(internal) := options.internal {
        let wanted: net.ListenOptions = .{
            name = "http internal",
            host = .some(internal.host),
            port = internal.port,
            backlog,
        };
        let second := net.Listener.open(wanted, site)!;
        opening.listener_internal = .some(second);
        address_internal = .some(second.address()!);
    }
    let waker := net.Datagram.open(.{ name = "http waker", host = .some(net.Host.loopback_v4) }, site)!;
    opening.waker = .some(waker);
    let watcher := net.Watcher.open(convert.exact(u32, places), name, site)!;
    opening.watcher = .some(watcher);
    watcher.watch(listener.socket, KEY_PUBLIC, .{ readable = true })!;
    if let .some(second) := opening.listener_internal {
        watcher.watch(second.socket, KEY_INTERNAL, .{ readable = true })!;
    }
    watcher.watch(waker.socket, KEY_WAKE, .{ readable = true })!;
    // Before the first worker starts, which a signal would otherwise find.
    if options.stops_on_signal {
        opening.signals = .some(signal.Watch.create(.{}, site)!);
    }
    if options.workers > 0 {
        // Each connection has one request at a time, so there is always room.
        opening.queue = .some(thread.Channel.create(u64, options.connections_max, .{ name = "http requests" }, site)!);
    }

    let mut threads := list.DynamicArray(thread.Thread).create(memory, site);
    threads.reserve(options.workers, site)!;
    let worker_memories := memory.push_uninitialized(arena.Arena, options.workers, site)!;
    let mut kept_options := options;
    kept_options.name = name.copy(memory, site)!;
    let address := listener.address()!;
    let waker_address := waker.address()!;

    let object := context.live.open(&SERVER, name, site);
    context.live.capacity_set(object, CONNECTIONS, options.connections_max);
    context.live.capacity_set(object, BODY_BYTES, options.bodies_bytes_max);
    *shared = .{
        options = kept_options,
        table,
        object,
        queue = opening.queue,
        threads,
        worker_memories,
        waker,
        waker_address,
        watcher,
        listener = .some(listener),
        listener_internal = opening.listener_internal,
        address,
        address_internal,
        signals = opening.signals,
        connections,
        connection_places,
        kept_arenas,
        memory_arenas,
        clients,
        body_shares,
        lingers,
        events,
    };
    let made: Server = .{ shared };
    opening = .{};
    if let .error(failure) := made.workers_start(site) {
        _ = made.close(site);
        return .error(failure);
    }
    if let .some(hub) := options.services.sockets {
        let first: u64 = KEYS_FIRST + options.connections_max + options.refusals_max;
        hub.serve(&shared.watcher, first, .{ state = meta.any(shared), wake = wake_erased });
    }
    log.info(
        "http server listening",
        .{
            name = shared.options.name,
            address = shared.address,
            internal = shared.address_internal,
            routes = table.entries.count,
            workers = options.workers,
        },
    );
    return .value(made);
};

/// What `create` opened so far.
const Opening := struct {
    listener: ?net.Listener = .none;
    listener_internal: ?net.Listener = .none;
    waker: ?net.Datagram = .none;
    watcher: ?net.Watcher = .none;
    signals: ?signal.Watch = .none;
    queue: ?thread.Channel(u64) = .none;
};

const Opening.undo := fn(opening: *mut Opening, site: meta.Location) {
    if let .some(queue) := opening.queue {
        queue.destroy();
    }
    if let .some(signals) := &mut opening.signals {
        signals.close();
    }
    if let .some(watcher) := &mut opening.watcher {
        watcher.close(site);
    }
    if let .some(waker) := &mut opening.waker {
        waker.close(site);
    }
    for listener in .{ &mut opening.listener_internal, &mut opening.listener } {
        if let .some(opened) := listener {
            opened.close(site);
        }
    }
};

/// Where it listens, with the port the host picked.
pub const Server.address := fn(running: Server) -> net.Address {
    return running.shared.address;
};

pub const Server.internal_address := fn(running: Server) -> ?net.Address {
    return running.shared.address_internal;
};

/// Begins the end, from any thread: nothing new is taken, the requests that are in are answered, websockets are told
/// goodbye, and `run` returns within `Times.drain`.
pub const Server.stop := fn(running: Server) {
    running.shared.is_stopping.store(true, .release);
    running.shared.wake();
};

/// Answers until the server was stopped and is drained.
pub const Server.run := fn(running: Server) -> Result(void, error.Error) {
    while running.step()! limit none {}
};

/// One turn: waits until something is due, `timeout` at most, does it, and says whether there will be more. A program
/// with a loop of its own calls it there, with a timeout of zero.
pub const Server.step := fn(running: Server, timeout: ?time.Duration = .none) -> Result(b8, error.Error) {
    let shared := running.shared;
    let count := shared.watcher.wait(shared.events, .some(shared.wait_time(timeout)))!;
    let started := context.clock.elapsed();
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    @trace("http.turn") {
        shared.stop_begin(started);
        for event in shared.events[..count] {
            shared.event_take(event);
        }
        let now := context.clock.elapsed();
        for slot in shared.connections {
            if let .some(connection) := *slot {
                shared.connection_turn(connection, now);
            }
        }
        for (index, slot) in shared.lingers |> iter.enumerate() {
            if let .some(lingering) := *slot and now >= lingering.until {
                shared.linger_end(index);
            }
        }
        if let .some(hub) := shared.options.services.sockets {
            hub.turn(shared.draining is .some(_));
        }
        shared.accept_resume(started);
    }
    log.histogram("http.turn_nanoseconds", (context.clock.elapsed() - started).nanoseconds());
    return .value(not shared.is_drained());
};

/// How long nothing has to be looked at but what an event brings. Signals and time bounds are, every `SWEEP`.
const Shared.wait_time := fn(shared: *mut Shared, timeout: ?time.Duration) -> time.Duration {
    let mut longest := math.min(timeout.or(SWEEP), SWEEP);
    if shared.more_count > 0 {
        return .{};
    }
    if shared.held_count > 0 {
        let now := context.clock.elapsed();
        for slot in shared.connections {
            if let .some(connection) := *slot {
                if connection.phase == .held and let .some(exchange) := &connection.exchange {
                    longest = math.min(longest, exchange.release_at.or(now) - now);
                }
            }
        }
    }
    if let .some(hub) := shared.options.services.sockets and hub.has_more() {
        return .{};
    }
    return math.max(longest, .{});
};

const Shared.event_take := fn(shared: *mut Shared, event: *net.Event) {
    let connections_first := KEYS_FIRST + shared.lingers.count;
    let sockets_first := connections_first + shared.connections.count;
    if event.key == KEY_WAKE {
        // Before anything is looked at, so what comes after it wakes again.
        shared.is_woken.store(false, .sequential);
        let mut unread: u8[8] = .{};
        while shared.waker.receive(unread[..]) is .value(.some(_)) limit none {}
    } else if event.key == KEY_PUBLIC {
        shared.accept_all(&shared.listener, false);
    } else if event.key == KEY_INTERNAL {
        shared.accept_all(&shared.listener_internal, true);
    } else if event.key < connections_first {
        shared.linger_read(event.key - KEYS_FIRST);
    } else if event.key < sockets_first {
        if let .some(connection) := shared.connections[event.key - connections_first] {
            shared.connection_event(connection, event.ready);
        }
    } else if let .some(hub) := shared.options.services.sockets {
        hub.ready(event.key - sockets_first, event.ready);
    }
};

/// Ends the server thread's wait, from any thread. One datagram does for all that ask before it is read, and one that is
/// lost costs no more than `SWEEP`.
const Shared.wake := fn(shared: *mut Shared) {
    if not shared.is_woken.exchange(true, .sequential) {
        if shared.waker.send(shared.waker_address, "w".bytes()) is .error(_) {
            shared.is_woken.store(false, .sequential);
        }
    }
};

const wake_erased := fn(state: meta.Any) {
    let .some(shared) := meta.cast(Shared, state) else {
        unreachable("`Server.create` made it of one");
    };
    meta.cast(*mut Shared, shared).wake();
};

// Taking connections.

const Shared.accept_all := fn(shared: *mut Shared, listener: *?net.Listener, is_internal: b8) {
    let .some(listening) := listener else {
        return;
    };
    for _ in 0 .. ACCEPTS_PER_TURN {
        switch listening.accept("http") {
            case .value(.some((stream, address))): { shared.connection_take(stream, address.host, is_internal); };
            case .value(.none): { return; };
            case .error(failure): {
                // The listener stays ready, so it is let be for a while: the next try would fail the same way at once.
                log.count("http.accepts_failed", 1);
                log.warn("no http connection could be taken", .{ reason = failure });
                shared.watcher.unwatch(listening.socket);
                shared.accepts_from = .some(context.clock.elapsed() + SWEEP);
                return;
            };
        }
    }
};

const Shared.accept_resume := fn(shared: *mut Shared, now: time.Duration) {
    let .some(from) := shared.accepts_from else {
        return;
    };
    if now < from {
        return;
    }
    shared.accepts_from = .none;
    for (listener, key) in .{ (&shared.listener, KEY_PUBLIC), (&shared.listener_internal, KEY_INTERNAL) } {
        if let .some(listening) := listener
            and let .error(failure) := shared.watcher.watch(listening.socket, key, .{ readable = true }) {
                log.warn("an http listener could not be watched", .{ reason = failure });
                shared.accepts_from = .some(now + SWEEP);
            }
    }
};

const Shared.connection_take := fn(shared: *mut Shared, stream: net.Stream, peer: net.Host, is_internal: b8) {
    let is_from_proxy := shared.is_proxy(peer);
    let holder: share.Holder = if is_from_proxy { .{} } else { shared.clients.holder_at(.some(peer)) };
    let is_at_bound := shared.clients.count(holder) >= shared.options.connections_per_client_max;
    if is_at_bound and shared.connection_evict(holder, .own_idle) is .none {
        shared.connection_refuse(stream, "the client holds all the connections it may");
        return;
    }
    let mut free := shared.connection_places.next();
    if free is .none and shared.connection_evict(holder, .idle) is .some(_) {
        // The place it gave up is the one that was freed last.
        free = shared.connection_places.next();
    }
    if free is .none and shared.connection_evict(holder, .waiting) is .some(_) {
        free = shared.connection_places.next();
    }
    let .some(index) := free else {
        shared.connection_refuse(stream, "every connection is in use, and none gives way to this client");
        return;
    };
    if let .error(failure) := shared.connection_open(index, stream, peer, is_internal, holder, is_from_proxy) {
        log.warn("an http connection could not be opened", .{ peer, reason = failure });
        shared.connection_refuse(stream, "no memory for a connection");
    }
};

/// Which connections may be given up.
const Candidates := enum {
    /// The newcomer's own that carry no request.
    own_idle;
    /// All that carry none: their clients open another one when they need it.
    idle;
    /// Those with a request that waits for its client, as `share.Reason` has them give way.
    waiting;
};

/// Takes the place of a connection among `candidates`, for one of `newcomer`.
const Shared.connection_evict := fn(shared: *mut Shared, newcomer: share.Holder, candidates: Candidates) -> ?u64 {
    let now := context.clock.elapsed();
    let mut reason := "it was idle";
    let index := if candidates == .waiting {
        let given_up := shared.clients.given_up(
            shared.connections.count,
            newcomer,
            fn[shared, now](index) {
                let connection := shared.connections[index]?;
                let used := share.Used.{
                    holder = connection.holder,
                    since = connection.progressed.nanoseconds(),
                    is_stalled = now - connection.progressed > share.GRACE,
                };
                return if connection.is_waiting(now) { .some(used) } else { .none };
            },
        )?;
        reason = f"{given_up.reason}";
        given_up.index
    } else {
        shared.clients.each.given_up(
            shared.connections.count,
            newcomer.number,
            fn[shared, newcomer, candidates](index) {
                let connection := shared.connections[index]?;
                let is_candidate := connection.is_idle()
                    and (candidates == .idle or connection.holder.number == newcomer.number);
                let held := share.Held.{ holder = connection.holder.number, since = connection.since.nanoseconds() };
                return if is_candidate { .some(held) } else { .none };
            },
        )?
    };
    let connection := shared.connections[index]?;
    @trace("http.connection_evict") {
        context.live.add(shared.object, EVICTED);
        log.count("http.connections_evicted", 1);
        log.debug(
            "an http connection gave its place to another",
            .{ peer = connection.peer, phase = connection.phase, reason },
        );
        let is_asking := connection.phase == .head or connection.phase == .body;
        let is_told := is_asking and connection.stream.map(fn(stream) is_sent_whole(stream, BARE_ANSWER)).or(false);
        if connection.phase != .idle {
            shared.request_unanswered(connection, f"its place went to another client: {reason}");
        }
        shared.connection_close(connection, is_told);
    }
    return if shared.connections[index] is .none { .some(index) } else { .none };
};

/// Whether no part of a request is in.
const Connection.is_idle := fn(connection: *Connection) -> b8 {
    return connection.phase == .idle and not connection.has_more;
};

/// Whether what the client sends is read.
const Connection.is_reading := fn(connection: *Connection) -> b8 {
    return connection.phase == .idle or connection.phase == .head or connection.phase == .body;
};

/// Whether a request is under way and nothing but its client holds it up.
const Connection.is_waiting := fn(connection: *Connection, now: time.Duration) -> b8 {
    return switch connection.phase {
        case .head, .body: { true };
        case .writing: { now - connection.progressed > WRITE_PATIENCE };
        case .idle, .handling, .held, .abandoned: { false };
    };
};

const Shared.connection_refuse := fn(shared: *mut Shared, stream: net.Stream, reason: String) {
    @trace("http.connection_refuse") {
        context.live.add(shared.object, REFUSED);
        context.live.failed(shared.object, reason);
        log.count("http.connections_refused", 1);
        if let .some(unsaid) := shared.refusal_notice.take() {
            log.warn("http connection refused", .{ peer = stream.peer.host, reason, unsaid });
        }
        let is_told := is_sent_whole(stream, BARE_ANSWER);
        shared.linger_begin(stream, is_told);
    }
};

/// Sends a few bytes at once, to a client that has nothing else on its way.
const is_sent_whole := fn(stream: net.Stream, words: String) -> b8 {
    return if let .value(.some(count)) := stream.send(words) { count == words.count } else { false };
};

const Shared.connection_open := fn(
    shared: *mut Shared,
    index: u64,
    stream: net.Stream,
    peer: net.Host,
    is_internal: b8,
    holder: share.Holder,
    is_from_proxy: b8,
) -> Result(void, error.Error) {
    let bytes_max := shared.options.exchange_bytes_max;
    let kept_bytes := shared.head_receive_bytes() + meta.size_of(Connection) + 65536;
    let mut kept := if let .some(spare) := shared.kept_arenas.take() { spare } else {
        arena.Arena.create(.{ name = "http connection", capacity_bytes = kept_bytes })!
    };
    let spare_memory := shared.memory_arenas.take();
    let mut memory := if let .some(spare) := spare_memory { spare } else {
        switch arena.Arena.create(.{ name = "http exchange", capacity_bytes = bytes_max }) {
            case .value(made): { made };
            case .error(failure): {
                kept.destroy();
                return .error(failure);
            };
        }
    };
    let made := connection_make(shared, index, &mut kept, &mut memory, stream, peer, is_internal);
    let is_watched := if made is .value(_) {
        shared.watcher.watch(stream.socket, shared.connection_key(index), .{ readable = true })
    } else {
        .value(.{})
    };
    let connection := switch (made, is_watched) {
        case (.value(connection), .value(_)): { connection };
        case (.error(failure), _): {
            memory.destroy();
            kept.destroy();
            return .error(failure);
        };
        case (.value(_), .error(failure)): {
            memory.destroy();
            kept.destroy();
            return .error(failure);
        };
    };
    // An answer is written whole, so there is nothing to wait for.
    _ = stream.set_no_delay(true);
    connection.object = context.live.open(&CONNECTION, f"{peer}");
    context.live.link_set(connection.object, 0, shared.object);
    connection.holder = holder;
    connection.is_from_proxy = is_from_proxy;
    shared.connections[index] = .some(connection);
    shared.connection_places.take();
    shared.clients.add(holder);
    context.live.add(shared.object, CONNECTIONS);
};

const Shared.head_receive_bytes := fn(shared: *Shared) -> u64 {
    return shared.options.limits.head_bytes_max + BODY_START_BYTES;
};

const connection_make := fn(
    shared: *mut Shared,
    index: u64,
    kept: *mut arena.Arena,
    memory: *mut arena.Arena,
    stream: net.Stream,
    peer: net.Host,
    is_internal: b8,
) -> Result(*mut Connection, error.Error) {
    let now := context.clock.elapsed();
    // From the arena as it stands here: the connection has none before all of it is written.
    let request := http.Request.create(memory, .get, "/")!;
    let receive := kept.push_uninitialized(u8, shared.head_receive_bytes())!;
    let connection := kept.push_uninitialized(Connection, 1)!.start;
    *connection = .{
        index,
        kept = *kept,
        memory = *memory,
        stream = .some(stream),
        peer,
        is_internal,
        is_from_proxy = false,
        object = .{},
        since = now,
        receive,
        head_receive = receive,
        // It keeps the address and reads nothing there yet.
        parser = http.RequestParser.create(&mut connection.memory, shared.options.limits),
        request,
        begun = now,
    };
    return .value(connection);
};

const Shared.connection_key := fn(shared: *mut Shared, index: u64) -> u64 {
    return KEYS_FIRST + shared.lingers.count + index;
};

// Reading a request.

const Shared.phase_set := fn(shared: *mut Shared, connection: *mut Connection, phase: Phase) {
    if connection.phase == .held {
        shared.held_count -= 1;
    }
    if phase == .held {
        shared.held_count += 1;
    }
    connection.phase = phase;
    connection.since = context.clock.elapsed();
    connection.progressed = connection.since;
    connection.arrived = 0;
    // What a phase waits for is looked at again by the next turn.
    connection.due = .{};
    context.live.state_set(connection.object, meta.enum_value(phase));
};

/// Keeps the count of the connections that have a request waiting in their buffer.
const Shared.more_set := fn(shared: *mut Shared, connection: *mut Connection, has_more: b8) {
    if connection.has_more == has_more {
        return;
    }
    connection.has_more = has_more;
    if has_more {
        shared.more_count += 1;
    } else {
        shared.more_count -= 1;
    }
};

/// Watches for what the phase waits for. While a handler runs that is nothing, so a client's next requests wait in the
/// system's buffer and not in the server's.
const Shared.connection_watch := fn(shared: *mut Shared, connection: *mut Connection) {
    let .some(stream) := connection.stream else {
        return;
    };
    let wanted: net.Interest = switch connection.phase {
        case .idle, .head, .body: { .{ readable = true } };
        case .writing: { .{ writable = true } };
        case .handling, .held, .abandoned: { .{} };
    };
    if wanted == connection.interest {
        return;
    }
    connection.interest = wanted;
    let key := shared.connection_key(connection.index);
    if let .error(failure) := shared.watcher.watch(stream.socket, key, wanted) {
        shared.connection_lost(connection, f"{failure}");
    }
};

const Shared.connection_event := fn(shared: *mut Shared, connection: *mut Connection, ready: net.Ready) {
    let .some(stream) := connection.stream else {
        return;
    };
    if connection.phase == .writing {
        shared.connection_write(connection);
        return;
    }
    if not connection.is_reading() or not (ready.readable or ready.closed) or connection.received == connection.receive.count {
        return;
    }
    let mut room := connection.receive[connection.received..];
    if connection.body_memory is .some(_) {
        if not shared.body_space(connection, 1) {
            return;
        }
        room = room[0 .. math.min(room.count, shared.options.bodies_bytes_max - shared.body_bytes)];
    }
    switch stream.receive(room) {
        case .value(.some(count)): {
            connection.received += count;
            connection.arrived += count;
            if connection.arrived >= PROGRESS_BYTES {
                connection.arrived = 0;
                connection.progressed = context.clock.elapsed();
            }
            if connection.body_memory is .some(_) {
                shared.body_hold(connection, count);
            }
            context.live.add(connection.object, RECEIVED_BYTES, count);
            shared.more_set(connection, true);
        };
        case .value(.none): {};
        case .error(failure): { shared.connection_lost(connection, f"{failure}"); };
    }
};

/// Whatever is due on one connection. At most one request, so one that sends many at once waits its turn for each.
const Shared.connection_turn := fn(shared: *mut Shared, connection: *mut Connection, now: time.Duration) {
    // Each step may end the connection, and its memory with it.
    let index := connection.index;
    if connection.has_more and connection.is_reading() {
        shared.more_set(connection, false);
        shared.request_read(connection);
        if shared.connections[index] is .none {
            return;
        }
    }
    let job := connection.job.load(.acquire);
    if job == JOB_DONE {
        connection.job.store(JOB_NONE, .relaxed);
        if connection.phase == .abandoned {
            shared.connection_free(connection);
            return;
        }
        shared.request_stepped(connection);
    }
    if shared.connections[index] is .some(_) {
        shared.time_check(connection, now);
    }
};

/// What a connection's phase has to meet in its time, with `now` read once for the whole turn. A phase whose bound is
/// not reached is not looked at again before `connection.due`.
const Shared.time_check := fn(shared: *mut Shared, connection: *mut Connection, now: time.Duration) {
    if shared.draining is .none and now <= connection.due {
        return;
    }
    let times := &shared.options.times;
    let spent := now - connection.since;
    switch connection.phase {
        case .idle: {
            if shared.draining is .some(_) or spent > times.idle {
                shared.connection_close(connection, false);
                return;
            }
            connection.due = connection.since + times.idle;
        };
        case .head: {
            if spent > times.head {
                shared.request_refuse(connection, .request_timeout, "the head did not come in time");
                return;
            }
            connection.due = connection.since + times.head;
        };
        case .body: {
            if spent > times.body {
                shared.request_refuse(connection, .request_timeout, "the body did not come in time");
                return;
            }
            connection.due = connection.since + times.body;
        };
        case .handling: {
            if spent > times.handler {
                shared.handler_overtime(connection);
                return;
            }
            connection.due = connection.since + times.handler;
        };
        case .held: {
            if connection.exchange.map(fn[now](exchange) exchange.release_at.or(now) <= now).or(true) {
                shared.write_begin(connection);
            }
        };
        case .writing: {
            if spent > times.write {
                shared.connection_lost(connection, "the client did not read the answer in time");
                return;
            }
            connection.due = connection.since + times.write;
        };
        case .abandoned: {};
    }
};

const Shared.request_read := fn(shared: *mut Shared, connection: *mut Connection) {
    if connection.received == 0 {
        return;
    }
    if connection.phase == .idle {
        shared.phase_set(connection, .head);
        connection.begun = connection.since;
    }
    let bytes := connection.receive[0 .. connection.received];
    let head := switch connection.parser.head_parse(bytes) {
        case .value(.some(head)): { head };
        case .value(.none): { return; };
        case .error(failure): {
            shared.request_unparsed(connection, failure);
            return;
        };
    };
    let is_first := not connection.is_head_taken;
    if is_first {
        connection.is_head_taken = true;
        connection.request = *head;
        shared.phase_set(connection, .body);
        if not shared.head_take(connection) {
            return;
        }
    }
    switch connection.parser.parse(bytes) {
        case .value(.some(parsed)): {
            // In place, since the exchange of a request that was let in points at it.
            connection.request = parsed.request;
            connection.consumed = parsed.consumed;
            connection.read = context.clock.elapsed();
            shared.request_step(connection, if is_first { .whole } else { .handle });
        };
        case .value(.none): {
            if is_first {
                shared.request_step(connection, .admit);
            } else {
                shared.body_room(connection);
            }
        };
        case .error(failure): { shared.request_unparsed(connection, failure); };
    }
};

const Shared.request_unparsed := fn(shared: *mut Shared, connection: *mut Connection, failure: http.ParseError) {
    if let .some(head) := connection.parser.head() {
        connection.request = *head;
    }
    switch failure {
        case .refused(refusal): {
            shared.request_refuse(connection, refusal.status, f"{refusal.rule.text()}, at byte {refusal.offset}");
        };
        case .out_of_memory: { shared.request_refuse(connection, .service_unavailable, "no memory to read it"); };
    }
};

/// Looks at the head before anything of the program does. False where the request was refused.
const Shared.head_take := fn(shared: *mut Shared, connection: *mut Connection) -> b8 {
    let request := &connection.request;
    if shared.draining is .some(_) {
        shared.request_refuse(connection, .service_unavailable, "the server is stopping");
        return false;
    }
    if not shared.is_served(request.host, connection) {
        shared.request_refuse(connection, .misdirected_request, "that host is not served here");
        return false;
    }
    if connection.is_from_proxy {
        let client := shared.client_of(connection);
        if client.is_proxy {
            shared.proxy_note(connection.peer);
        }
        let holder: share.Holder = if client.is_proxy { .{} } else { shared.clients.holder_at(.some(client.host)) };
        if shared.clients.count(holder) >= shared.options.connections_per_client_max {
            shared.request_refuse(connection, .too_many_requests, "the client has all the requests at once it may");
            return false;
        }
        shared.clients.add(holder);
        connection.holder = holder;
    }
    let mut parts: String[route.PARTS_MAX] = .{};
    if let .entry(entry) := shared.table_of(connection).find(request.method, request.path, &mut parts)
        and let .some(bytes_max) := entry.information.body_bytes_max {
            connection.parser.body_bytes_max_set(bytes_max);
        }
    return true;
};

/// Waits for the body of a request that was let in.
const Shared.body_await := fn(shared: *mut Shared, connection: *mut Connection) {
    shared.phase_set(connection, .body);
    if connection.parser.awaits_continue() and let .some(stream) := connection.stream {
        // Nothing was sent since the last answer was read, so there is room for these few bytes, or the client is gone.
        if not is_sent_whole(stream, http.CONTINUE) {
            shared.connection_lost(connection, "the client takes no `100 Continue`");
            return;
        }
    }
    let index := connection.index;
    shared.body_room(connection);
    if shared.connections[index] is .some(_) {
        shared.connection_watch(connection);
    }
};

/// Takes a buffer for all the route allows once the first one is full. Its memory is used as the bytes come.
const Shared.body_room := fn(shared: *mut Shared, connection: *mut Connection) {
    if connection.received < connection.receive.count {
        return;
    }
    let bytes_max := connection.parser.limits.request_bytes_max();
    if connection.body_memory is .some(_) or bytes_max <= connection.received {
        shared.request_refuse(connection, .payload_too_large, "the body does not end within its bound");
        return;
    }
    if not shared.body_space(connection, connection.received) {
        return;
    }
    let options: arena.Options = .{ name = "http body", capacity_bytes = bytes_max + 4096 };
    let mut memory := switch arena.Arena.create(options) {
        case .value(made): { made };
        case .error(_): {
            shared.request_refuse(connection, .service_unavailable, "no memory for the body");
            return;
        };
    };
    let .value(larger) := memory.push_uninitialized(u8, bytes_max) else {
        memory.destroy();
        shared.request_refuse(connection, .service_unavailable, "no memory for the body");
        return;
    };
    // The parser goes by offsets, which stay. What it made of the head points into the first buffer, which stays too.
    memories.copy(larger[0 .. connection.received], connection.receive[0 .. connection.received]);
    connection.receive = larger;
    connection.body_memory = .some(memory);
    shared.body_hold(connection, connection.received);
};

/// Makes room for `needed` bytes more among all bodies. For that the client that holds most of them loses its largest
/// one still coming, so that neither one large body nor many middling ones keep the others out. False where it was this
/// one, whose connection may be gone.
const Shared.body_space := fn(shared: *mut Shared, connection: *mut Connection, needed: u64) -> b8 {
    while shared.options.bodies_bytes_max - shared.body_bytes < needed limit iterations shared.connections.count + 1 {
        let mut largest := connection;
        let mut largest_bytes := connection.body_held + needed;
        let mut client_bytes := shared.body_share(connection) + needed;
        for slot in shared.connections {
            let .some(other) := *slot else {
                continue;
            };
            if other.index == connection.index or other.phase != .body or other.body_held == 0 {
                continue;
            }
            let is_same_client := other.holder.number != 0 and other.holder.number == connection.holder.number;
            let other_bytes := shared.body_share(other) + (if is_same_client { needed } else { 0 });
            if other_bytes > client_bytes or (other_bytes == client_bytes and other.body_held > largest_bytes) {
                largest = other;
                largest_bytes = other.body_held;
                client_bytes = other_bytes;
            }
        }
        let is_own := largest.index == connection.index;
        context.live.add(shared.object, BODIES_REFUSED);
        log.count("http.bodies_refused", 1);
        shared.body_free(largest);
        shared.request_refuse(largest, .service_unavailable, "the server holds all the bodies it may");
        if is_own {
            return false;
        }
    }
    return true;
};

/// The bytes of all bodies of the connection's client. One that is not counted stands for itself.
const Shared.body_share := fn(shared: *mut Shared, connection: *Connection) -> u64 {
    let number := connection.holder.number;
    return if number == 0 { connection.body_held } else { shared.body_shares.count(number) };
};

const Shared.body_hold := fn(shared: *mut Shared, connection: *mut Connection, count: u64) {
    connection.body_held += count;
    shared.body_bytes += count;
    shared.body_shares.add(connection.holder.number, count);
    context.live.set(shared.object, BODY_BYTES, shared.body_bytes);
};

/// Back to the first buffer, with what of the request stands there: its head, which the log and the requirements still
/// read.
const Shared.body_free := fn(shared: *mut Shared, connection: *mut Connection) {
    if let .some(memory) := &mut connection.body_memory {
        memory.destroy();
        shared.body_bytes -= connection.body_held;
        shared.body_shares.remove(connection.holder.number, connection.body_held);
        context.live.set(shared.object, BODY_BYTES, shared.body_bytes);
    }
    connection.body_memory = .none;
    connection.body_held = 0;
    connection.receive = connection.head_receive;
    connection.received = math.min(connection.received, connection.receive.count);
    connection.consumed = math.min(connection.consumed, connection.received);
};

const Shared.table_of := fn(shared: *mut Shared, connection: *Connection) -> *router.Router {
    if connection.is_internal and let .some(internal) := shared.options.internal {
        return internal.router;
    }
    return shared.table;
};

/// Whether a request for `host` is answered: a page of another name that was pointed at this address is not.
const Shared.is_served := fn(shared: *mut Shared, host: String, connection: *Connection) -> b8 {
    let name := text.strip_suffix(host, ".").or(host);
    let is_local_name := LOOPBACK_NAMES |> iter.any(fn[name](known) *known == name);
    // A health check on the machine itself knows no other name.
    if is_local_name and share.is_loopback(connection.peer) {
        return true;
    }
    let options := &shared.options;
    let bound := if connection.is_internal { shared.address_internal.or(shared.address) } else { shared.address };
    if options.hosts.count == 0 or connection.is_internal {
        return not share.is_loopback(bound.host);
    }
    return options.hosts |> iter.any(fn[name](known) *known == name);
};

const Shared.is_proxy := fn(shared: *Shared, host: net.Host) -> b8 {
    return shared.options.trusted_proxies |> iter.any(fn[host](known) known.contains(host));
};

/// Tells the developer once of each proxy that hides whom it asks for.
const Shared.proxy_note := fn(shared: *mut Shared, proxy: net.Host) {
    context.live.add(shared.object, UNNAMED);
    log.count("http.requests_without_client", 1);
    let is_known := shared.silent_proxies.view() |> iter.any(fn[proxy](known) *known == proxy);
    if not is_known and shared.silent_proxies.push(proxy) is .value(_) {
        log.warn(
            "a trusted proxy sent a request without a client in X-Forwarded-For, so its clients are not bounded each",
            .{ proxy },
        );
    }
};

/// Who asks, as far as it is known.
const Client := struct {
    host: net.Host;
    is_from_proxy: b8 = false;
    /// Whether `host` is a trusted proxy itself, since none named a client.
    is_proxy: b8 = false;
    is_encrypted: b8 = false;
};

/// `X-Forwarded-For` is read from its end, where the nearest proxy wrote, and only as far as proxies are trusted: all
/// before that is what the client claims. Walked forwards, that is the last entry that is no proxy, or the first one
/// after a malformed entry.
const Shared.client_of := fn(shared: *mut Shared, connection: *Connection) -> Client {
    if not shared.is_proxy(connection.peer) {
        return .{ host = connection.peer };
    }
    let mut named: ?net.Host = .none;
    for header in connection.request.headers {
        if text.equal_ignore_ascii_case(header.name, "x-forwarded-for") {
            for entry in text.split(header.reveal(), ',') {
                if let .value(host) := net.Host.parse(text.trim(entry)) {
                    named = if shared.is_proxy(host) and named is .some(_) { named } else { .some(host) };
                } else {
                    named = .none;
                }
            }
        }
    }
    let protocol := connection.request.headers.find_single("X-Forwarded-Proto");
    let is_encrypted := if let .value(.some(value)) := protocol {
        text.equal_ignore_ascii_case(value.reveal(), "https")
    } else {
        false
    };
    let host := named.or(connection.peer);
    return .{ host, is_from_proxy = true, is_proxy = shared.is_proxy(host), is_encrypted };
};

// Answering.

const Shared.exchange_begin := fn(shared: *mut Shared, connection: *mut Connection) {
    let client := shared.client_of(connection);
    let mut exchange := http.Exchange.create(
        .{
            request = &connection.request,
            memory = &mut connection.memory,
            // A request that is refused after it was handled keeps its id.
            id = connection.exchange.map(fn(before) before.id),
            peer = .some(connection.peer),
            client = .some(client.host),
            is_from_trusted_proxy = client.is_from_proxy,
            is_client_proxy = client.is_proxy,
            is_encrypted = client.is_encrypted,
            object = connection.object,
        },
    );
    exchange.started = connection.begun;
    // One that is refused after its handler granted it is still the same request.
    if let .some(before) := &connection.exchange {
        exchange.route = before.route;
        exchange.subject = before.subject;
        exchange.trace = before.trace;
        // A renewed session's among them.
        exchange.response.headers = before.response.headers;
        exchange.response.headers.keep_only("set-cookie");
    }
    connection.exchange = .some(exchange);
};

/// Has the router do `step`, on a worker or here.
const Shared.request_step := fn(shared: *mut Shared, connection: *mut Connection, step: Step) {
    connection.step = step;
    if step != .handle {
        shared.exchange_begin(connection);
        context.live.add(shared.object, REQUESTS);
        log.count("http.requests", 1);
        let .some(exchange) := &mut connection.exchange else {
            return;
        };
        let .value(services) := exchange.attach(shared.options.services) else {
            shared.request_refuse(connection, .service_unavailable, "no memory to answer it");
            return;
        };
        exchange.services = .some(services);
    }
    shared.phase_set(connection, .handling);
    connection.is_overtime_logged = false;
    if let .some(queue) := shared.queue {
        connection.worker.store(WORKERS_MAX, .relaxed);
        connection.job.store(JOB_QUEUED, .release);
        shared.connection_watch(connection);
        if queue.send(connection.index) is .error(_) {
            connection.job.store(JOB_NONE, .relaxed);
            shared.request_refuse(connection, .service_unavailable, "the server is closed");
        }
        return;
    }
    shared.request_run(connection);
    shared.request_stepped(connection);
};

/// Runs the step, on whatever thread this is.
const Shared.request_run := fn(shared: *mut Shared, connection: *mut Connection) {
    let .some(exchange) := &mut connection.exchange else {
        return;
    };
    let table := shared.table_of(connection);
    connection.taken = context.clock.elapsed();
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    with context.tracing.parent = .some(exchange.trace) {
        @trace("http.request") {
            switch connection.step {
                case .whole: { connection.status = table.answer(exchange); };
                case .admit: {
                    let refused := table.admit(exchange);
                    connection.is_admitted = refused is .none;
                    connection.status = refused.or(connection.status);
                };
                case .handle: {
                    // From here on the router tells the requirements itself.
                    connection.is_admitted = false;
                    connection.status = table.handle(exchange);
                };
            }
        }
    }

    connection.handled = context.clock.elapsed();
};

/// Goes on where a step was done.
const Shared.request_stepped := fn(shared: *mut Shared, connection: *mut Connection) {
    if connection.is_admitted {
        connection.admitting = connection.handled - connection.taken;
        shared.body_await(connection);
        return;
    }
    if connection.step == .admit {
        // The rest of the body is not read, so nothing behind it is a request.
        connection.read = connection.taken;
        connection.consumed = connection.received;
        connection.request.keeps_alive = false;
    }
    shared.request_answered(connection);
};

/// Tells the requirements that let a request in how it ended, where its body never came.
const Shared.admission_end := fn(shared: *mut Shared, connection: *mut Connection, status: http.Status) {
    if not connection.is_admitted {
        return;
    }
    connection.is_admitted = false;
    if let .some(exchange) := &mut connection.exchange {
        with context.tracing.parent = .some(exchange.trace) {
            shared.table_of(connection).give_up(exchange, status);
        }
    }
};

const Server.workers_start := fn(running: Server, site: meta.Location) -> Result(void, error.Error) {
    let shared := running.shared;
    for index in 0 .. shared.options.workers {
        let memory := &mut shared.worker_memories[index];
        *memory = arena.Arena.create(
            .{ name = "http worker", capacity_bytes = shared.options.worker_bytes_max },
            site,
        )!;
        let mut its := shared.options.context.or(context.for_thread(.{}));
        its.allocator = memory;
        let started := thread.start(
            .{ name = f"http worker {index}", context = its },
            fn[running, index]() {
                running.shared.worker_run(index);
            },
            site,
        );
        switch started {
            // There is room for all of them.
            case .value(worker): { shared.threads.push(worker)!; };
            case .error(failure): {
                memory.destroy(site);
                return .error(failure);
            };
        }
    }
};

const Shared.worker_run := fn(shared: *mut Shared, worker: u32) {
    let .some(queue) := shared.queue else {
        return;
    };
    while let .some(index) := queue.receive() limit none {
        // Its place is not given to another before the job is done.
        if let .some(connection) := shared.connections[index] {
            if connection.job.compare_exchange(JOB_QUEUED, JOB_RUNNING, .acquire_release, .acquire) is .value(_) {
                connection.worker.store(worker, .release);
                shared.request_run(connection);
            }
            connection.job.store(JOB_DONE, .release);
            shared.wake();
        }
    }
};

/// The handler, or the wait for a worker, took too long.
const Shared.handler_overtime := fn(shared: *mut Shared, connection: *mut Connection) {
    let job := connection.job.load(.acquire);
    if job == JOB_DONE or connection.is_overtime_logged {
        return;
    }
    connection.is_overtime_logged = true;
    let was_queued := connection.job.compare_exchange(JOB_QUEUED, JOB_RUNNING, .acquire_release, .acquire) is .value(_);
    let reason := if was_queued { "no worker was free in time" } else { "its handler runs past its time" };
    // The exchange is the handler's, so the client is told without it. A worker that comes for a request that was taken
    // back only says that it is done.
    shared.request_unanswered(connection, reason);
    if let .some(stream) := connection.stream {
        shared.watcher.unwatch(stream.socket);
        let is_told := is_sent_whole(stream, BARE_ANSWER);
        shared.linger_begin(stream, is_told);
        connection.stream = .none;
    }
    shared.phase_set(connection, .abandoned);
};

/// Refuses what is not handled any more, or never was. The client reads the status and nothing else, the log says why.
const Shared.request_refuse := fn(
    shared: *mut Shared,
    connection: *mut Connection,
    status: http.Status,
    reason: String,
) {
    context.live.add(shared.object, REQUESTS_REFUSED);
    log.count("http.requests_refused_by_server", 1);
    shared.admission_end(connection, status);
    // What came is not read any more.
    shared.more_set(connection, false);
    connection.reason = reason.copy(&mut connection.memory).or("refused, with no memory left to say why");
    connection.keeps_alive = false;
    connection.consumed = connection.received;
    let now := context.clock.elapsed();
    connection.read = now;
    connection.taken = now;
    connection.handled = now;
    shared.exchange_begin(connection);
    if let .some(exchange) := &mut connection.exchange {
        with context.tracing.parent = .some(exchange.trace) {
            @trace("http.refuse") {
                connection.status = exchange.problem(status, status.reason());
                if status == .service_unavailable {
                    route.retry_after_put(exchange, time.seconds(1));
                }
            }
        }
    }
    shared.answer_send(connection);
};

const Shared.request_answered := fn(shared: *mut Shared, connection: *mut Connection) {
    let handling := connection.handled - connection.taken;
    if handling > shared.options.times.handler {
        log.count("http.handlers_overtime", 1);
        log.warn(
            "an http handler ran past its time",
            .{ request = connection.exchange.map(fn(exchange) exchange.id), handling },
        );
    }
    // What came behind a long body has to fit where the next head is read.
    let has_room := connection.received - connection.consumed <= connection.head_receive.count;
    connection.keeps_alive = connection.request.keeps_alive and shared.draining is .none and has_room;
    if connection.status == .switching_protocols {
        shared.request_upgrade(connection);
        return;
    }
    shared.answer_send(connection);
};

/// Lays the answer out and begins to send it.
const Shared.answer_send := fn(shared: *mut Shared, connection: *mut Connection) {
    let .some(exchange) := &mut connection.exchange else {
        return;
    };
    let options: http.HeadOptions = .{
        status = connection.status,
        keeps_alive = connection.keeps_alive,
        date = exchange.now,
        id = .some(exchange.id),
        security = shared.options.security,
        upgrade = if connection.status == .upgrade_required { .some("websocket") } else { .none },
    };
    let has_body := connection.request.method != .head and connection.status.has_body();
    connection.body_rest = if has_body { exchange.response.body } else { .{} };
    connection.head_rest = switch exchange.response.head(&mut connection.memory, options) {
        case .value(head): { head.bytes() };
        case .error(_): {
            connection.reason = "no memory to write the answer's head";
            connection.status = .service_unavailable;
            connection.keeps_alive = false;
            connection.body_rest = .{};
            BARE_ANSWER.bytes()
        };
    };
    connection.answer_bytes = connection.head_rest.count + connection.body_rest.count;
    shared.answer_join(connection);
    if exchange.release_at.map(fn(release) release > context.clock.elapsed()).or(false) {
        shared.phase_set(connection, .held);
        shared.connection_watch(connection);
        return;
    }
    shared.write_begin(connection);
};

/// A small body is copied behind its head, so that the answer leaves in one `send` and one segment, where the stream has
/// no delay: two sends would put a head of a few hundred bytes on the wire alone. A body past `ANSWER_JOIN_BYTES_MAX`
/// costs more to copy than the second send does, and a full arena leaves the two sends as they were.
const Shared.answer_join := fn(shared: *mut Shared, connection: *mut Connection) {
    let body := connection.body_rest;
    if body.count == 0 or body.count > ANSWER_JOIN_BYTES_MAX {
        return;
    }
    let head := connection.head_rest;
    let .value(whole) := connection.memory.push_uninitialized(u8, head.count + body.count) else {
        return;
    };
    memories.copy(whole[0 .. head.count], head);
    memories.copy(whole[head.count..], body);
    connection.head_rest = whole;
    connection.body_rest = .{};
};

const Shared.write_begin := fn(shared: *mut Shared, connection: *mut Connection) {
    shared.phase_set(connection, .writing);
    shared.connection_write(connection);
};

const Shared.connection_write := fn(shared: *mut Shared, connection: *mut Connection) {
    let .some(stream) := connection.stream else {
        return;
    };
    for rest in .{ &mut connection.head_rest, &mut connection.body_rest } {
        while rest.count > 0 limit none {
            switch stream.send(*rest) {
                case .value(.some(count)): {
                    *rest = (*rest)[count..];
                    connection.progressed = context.clock.elapsed();
                    context.live.add(connection.object, SENT_BYTES, count);
                };
                case .value(.none): {
                    shared.connection_watch(connection);
                    return;
                };
                case .error(failure): {
                    shared.connection_lost(connection, f"{failure}");
                    return;
                };
            }
        }
    }
    shared.request_end(connection);
};

/// The answer is out, and the next request may begin.
const Shared.request_end := fn(shared: *mut Shared, connection: *mut Connection) {
    connection.log_answered();
    context.live.add(connection.object, ANSWERED);
    if not connection.keeps_alive {
        shared.connection_close(connection, true);
        return;
    }
    let left := connection.received - connection.consumed;
    if connection.body_memory is .some(_) {
        memories.copy(
            connection.head_receive[0 .. left],
            connection.receive[connection.consumed .. connection.received],
        );
        shared.body_free(connection);
    } else {
        memories.move(connection.receive, connection.consumed .. connection.received, 0);
    }
    if connection.is_from_proxy {
        shared.clients.remove(connection.holder);
        connection.holder = .{};
    }
    connection.received = left;
    connection.consumed = 0;
    connection.exchange = .none;
    connection.reason = "";
    connection.is_head_taken = false;
    connection.admitting = .{};
    connection.memory.reset();
    connection.parser = http.RequestParser.create(&mut connection.memory, shared.options.limits);
    // The last one's texts went with the memory.
    connection.request = http.Request.blank();
    context.live.rename(connection.object, f"{connection.peer}");
    shared.phase_set(connection, .idle);
    shared.more_set(connection, connection.received > 0);
    shared.connection_watch(connection);
};

/// Hands the connection to the hub, or refuses what the route granted.
const Shared.request_upgrade := fn(shared: *mut Shared, connection: *mut Connection) {
    let (.some(hub), .some(stream), .some(exchange)) := (
        shared.options.services.sockets,
        connection.stream,
        &mut connection.exchange,
    ) else {
        shared.request_refuse(connection, .internal_error, "a 101 without a websocket hub");
        return;
    };
    if shared.draining is .some(_) {
        shared.request_refuse(connection, .service_unavailable, "the server is stopping");
        return;
    }
    if connection.received > connection.consumed {
        // They would be frames of a client that did not wait, or a request smuggled behind this one.
        shared.request_refuse(connection, .bad_request, "bytes came before the websocket stood");
        return;
    }
    if let .some(refusal) := hub.refusal(exchange) {
        shared.request_refuse(connection, refusal.status, refusal.reason);
        return;
    }
    let options: http.HeadOptions = .{
        status = .switching_protocols,
        keeps_alive = true,
        date = exchange.now,
        id = .some(exchange.id),
        security = shared.options.security,
        upgrade = .some("websocket"),
    };
    let .value(head) := exchange.response.head(&mut connection.memory, options) else {
        shared.request_refuse(connection, .service_unavailable, "no memory to write the answer's head");
        return;
    };
    shared.watcher.unwatch(stream.socket);
    connection.interest = .{};
    if let .error(failure) := hub.adopt(stream, exchange, head) {
        shared.request_refuse(connection, .service_unavailable, f"{failure}");
        return;
    }
    connection.answer_bytes = head.count;
    connection.log_answered();
    connection.stream = .none;
    shared.connection_free(connection);
};

// Ending a connection.

/// The line every request ends with.
const Connection.log_answered := fn(connection: *Connection) {
    let .some(exchange) := &connection.exchange else {
        return;
    };
    let now := context.clock.elapsed();
    log.histogram("http.request_nanoseconds", (now - connection.begun).nanoseconds());
    with context.tracing.parent = .some(exchange.trace) {
        log.info(
            "http request",
            .{
                request = exchange.id,
                method = connection.request.method,
                route = exchange.route,
                status = connection.status,
                reason = connection.reason,
                client = exchange.client,
                subject = exchange.subject,
                received = connection.consumed,
                sent = connection.answer_bytes,
                media_type = exchange.response.media_type,
                reading = connection.read - connection.begun,
                admitting = connection.admitting,
                waiting = connection.taken - connection.read,
                handling = connection.handled - connection.taken,
                writing = now - connection.handled,
            },
        );
    }
};

/// A request that came, whole or in part, and whose client never had an answer from its route.
const Shared.request_unanswered := fn(shared: *mut Shared, connection: *mut Connection, reason: String) {
    context.live.add(shared.object, UNANSWERED);
    context.live.failed(connection.object, reason);
    log.count("http.requests_unanswered", 1);
    // While a handler has the exchange only what is set before it ran may be read here.
    log.warn(
        "http request not answered",
        .{
            request = connection.exchange.map(fn(exchange) exchange.id),
            method = connection.request.method,
            peer = connection.peer,
            phase = connection.phase,
            after = context.clock.elapsed() - connection.begun,
            received = connection.received,
            unsent = connection.head_rest.count + connection.body_rest.count,
            reason,
        },
    );
};

/// The connection broke, or is given up.
const Shared.connection_lost := fn(shared: *mut Shared, connection: *mut Connection, reason: String) {
    if connection.phase != .idle and connection.phase != .abandoned {
        shared.request_unanswered(connection, reason);
    }
    shared.connection_close(connection, false);
};

/// Ends the connection. `is_told` says that an answer is on its way, which the client gets the time to read. The place
/// is free unless a handler still has the request.
const Shared.connection_close := fn(shared: *mut Shared, connection: *mut Connection, is_told: b8) {
    if let .some(stream) := connection.stream {
        shared.watcher.unwatch(stream.socket);
        shared.linger_begin(stream, is_told);
        connection.stream = .none;
    }
    if connection.job.load(.acquire) == JOB_NONE {
        shared.connection_free(connection);
    } else if connection.phase != .abandoned {
        shared.phase_set(connection, .abandoned);
    }
};

const Shared.connection_free := fn(shared: *mut Shared, connection: *mut Connection) {
    shared.admission_end(connection, .request_timeout);
    shared.connections[connection.index] = .none;
    shared.connection_places.give(connection.index);
    shared.more_set(connection, false);
    if connection.phase == .held {
        shared.held_count -= 1;
    }
    shared.body_free(connection);
    shared.clients.remove(connection.holder);
    context.live.subtract(shared.object, CONNECTIONS);
    context.live.close(connection.object);
    // The connection itself stands in `kept`, so that is given back last, and `memory` before it.
    shared.memory_arenas.give(connection.memory);
    shared.kept_arenas.give(connection.kept);
};

/// Closes `stream`, at once or after its client had the time to read the answer. Where all the places to wait are taken,
/// the one that waited longest is over.
const Shared.linger_begin := fn(shared: *mut Shared, stream: net.Stream, is_told: b8) {
    let mut closing := stream;
    if not is_told {
        closing.close();
        return;
    }
    let mut chosen: u64 = 0;
    let mut ends_first := time.Duration.{};
    for (index, slot) in shared.lingers |> iter.enumerate() {
        let .some(lingering) := *slot else {
            chosen = index;
            break;
        };
        if index == 0 or lingering.until < ends_first {
            chosen = index;
            ends_first = lingering.until;
        }
    }
    if shared.lingers[chosen] is .some(_) {
        log.count("http.lingers_shortened", 1);
        shared.linger_end(chosen);
    }
    if shared.watcher.watch(stream.socket, KEYS_FIRST + chosen, .{ readable = true }) is .error(_) {
        closing.close();
        return;
    }
    stream.close_send();
    let until := context.clock.elapsed() + shared.options.times.linger;
    shared.lingers[chosen] = .some(.{ stream, until });
};

const Shared.linger_read := fn(shared: *mut Shared, index: u64) {
    let .some(lingering) := shared.lingers[index] else {
        return;
    };
    // What is read is thrown away, so it is not made zero first.
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let .value(unread) := context.temporary.push_uninitialized(u8, LINGER_READ_BYTES) else {
        shared.linger_end(index);
        return;
    };
    if lingering.stream.receive(unread) is .error(_) {
        shared.linger_end(index);
    }
};

const Shared.linger_end := fn(shared: *mut Shared, index: u64) {
    if let .some(lingering) := &mut shared.lingers[index] {
        shared.watcher.unwatch(lingering.stream.socket);
        lingering.stream.close();
    }
    shared.lingers[index] = .none;
};

// Stopping.

const Shared.stop_begin := fn(shared: *mut Shared, now: time.Duration) {
    if let .some(signals) := &mut shared.signals and let .some(found) := signals.next(.some(.{})) {
        log.info("http server asked to stop", .{ signal = found });
        shared.is_stopping.store(true, .release);
    }
    if shared.draining is .some(_) or not shared.is_stopping.load(.acquire) {
        return;
    }
    shared.draining = .some(now);
    context.live.state_set(shared.object, DRAINING);
    let open := shared.connections |> iter.filter(fn(slot) *slot is .some(_)) |> iter.count();
    log.info("http server draining", .{ name = shared.options.name, connections = open });
    shared.listeners_close();
};

const Shared.listeners_close := fn(shared: *mut Shared) {
    for slot in .{ &mut shared.listener, &mut shared.listener_internal } {
        if let .some(listener) := slot {
            shared.watcher.unwatch(listener.socket);
            listener.close();
        }
        *slot = .none;
    }
    shared.accepts_from = .none;
};

/// Whether a stopped server has nothing left to do, or no time.
const Shared.is_drained := fn(shared: *mut Shared) -> b8 {
    let .some(since) := shared.draining else {
        return false;
    };
    if context.clock.elapsed() - since > shared.options.times.drain {
        return true;
    }
    let has_connections := shared.connections |> iter.any(fn(slot) *slot is .some(_));
    let has_lingers := shared.lingers |> iter.any(fn(slot) *slot is .some(_));
    let has_sockets := shared.options.services.sockets.map(fn(hub) hub.count() > 0).or(false);
    return not has_connections and not has_lingers and not has_sockets;
};

/// A worker whose handler did not end before its server did.
pub const StillRunning := struct {
    /// Its thread is called `http worker <worker>`.
    worker: u32;
    /// What it answers, `.none` where it was done at the last moment.
    request: ?http.RequestId;
    /// Since the request's first byte came.
    age: time.Duration;
};

/// Ends the server at once, or what `run` left of it: each request that was not answered is logged. It waits for the
/// handlers that run, `Times.grace` at most, and gives those that still do then. Their threads cannot be stopped.
///
/// Where it gives any, the program has to leave alone all that a handler may reach, for as long as it lives: the router
/// and the `options` with their lists, everything in `Services`, the hub and the stores among them, the
/// `context.allocator` of `Server.create`, and whatever of its own the handlers use. Ending the process is what is safe.
/// Where it gives none, all of that may be freed. A second call gives none and says nothing.
#resource.Release
pub const Server.close := fn(
    running: Server,
    site: meta.Location = meta.caller(),
) -> list.Fixed(StillRunning, WORKERS_MAX) {
    let mut left: list.Fixed(StillRunning, WORKERS_MAX) = .{};
    let shared := running.shared;
    if shared.is_closed.exchange(true, .acquire_release) {
        return left;
    }
    shared.listeners_close();
    for slot in shared.connections {
        if let .some(connection) := *slot {
            shared.connection_lost(connection, "the server closed");
        }
    }
    shared.workers_end(&mut left, site);
    if let .some(hub) := shared.options.services.sockets {
        hub.serve_end();
    }
    for index in 0 .. shared.lingers.count {
        shared.linger_end(index);
    }
    shared.watcher.close(site);
    if let .some(signals) := &mut shared.signals {
        signals.close();
    }
    if left.count == 0 {
        // Those a handler had when the loop above came by, or that no worker took any more.
        for slot in shared.connections {
            if let .some(connection) := *slot {
                shared.connection_free(connection);
            }
        }
        if let .some(queue) := shared.queue {
            queue.destroy();
        }
        shared.kept_arenas.destroy();
        shared.memory_arenas.destroy();
        // A handler that still runs wakes the server through it.
        shared.waker.close(site);
    }
    context.live.state_set(shared.object, STOPPED);
    context.live.close(shared.object, site);
    log.info("http server closed", .{ name = shared.options.name });
    return left;
};

/// Waits for the workers and notes those that did not end.
const Shared.workers_end := fn(
    shared: *mut Shared,
    left: *mut list.Fixed(StillRunning, WORKERS_MAX),
    site: meta.Location,
) {
    let .some(queue) := shared.queue else {
        return;
    };
    queue.close();
    let until := context.clock.elapsed() + shared.options.times.grace;
    for (index, worker) in shared.threads.items |> iter.enumerate() {
        while not worker.is_finished() and context.clock.elapsed() < until limit none {
            context.clock.sleep(time.milliseconds(1));
        }
        if worker.is_finished() {
            worker.join(site);
            shared.worker_memories[index].destroy(site);
            continue;
        }
        let known := shared.still_running(convert.exact(u32, index));
        log.count("http.workers_abandoned", 1);
        log.error("an http handler never returned, so its thread and memory are lost", known);
        if left.push(known) is .error(_) {
            unreachable("there are no more workers than that");
        }
        worker.abandon();
    }
};

const Shared.still_running := fn(shared: *mut Shared, worker: u32) -> StillRunning {
    for slot in shared.connections {
        if let .some(connection) := *slot and connection.worker.load(.acquire) == worker
            and connection.job.load(.acquire) == JOB_RUNNING {
                // Only what was set before the handler ran may be read.
                let request := connection.exchange.map(fn(exchange) exchange.id);
                return .{ worker, request, age = context.clock.elapsed() - connection.begun };
            }
    }
    return .{ worker, request = .none, age = .{} };
};
