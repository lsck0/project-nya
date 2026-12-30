//! Messages between machines over datagrams: encrypted, to a peer whose address and keys are proven, in order and
//! without loss where that is asked for, up to a quarter of a megabyte each. One endpoint hosts up to 32 peers or joins
//! one host. Nothing here blocks: `poll` once a frame does all the work, a name lookup included.
//!
//! ```nya
//! let host := transport.Endpoint.listen(.{ port = 27015, identity = .some(&own) })!;
//! defer host.close();
//! while let .some(event) := host.poll() limit none {
//!     switch event {
//!         case .connected(peer): { host.send(peer, .reliable, greeting)!; };
//!         case .message((peer, message)): { answer(peer, message.bytes); };
//!         case .disconnected((_, reason)): { log.info("a peer left", .{ reason }); };
//!     }
//! }
//! ```
//!
//! Every endpoint and every peer is listed in `context.live` with its traffic, its round trip, what it waits for and
//! what it refused. `std/net/handshake` lists the attacks a connection stands against. The sockets are
//! `context.network`'s, so a simulation runs a host and its clients in one process over a network that loses, delays,
//! repeats and reorders by a seed; `Options.conditions` does the same to a real one.
//!
//! What to prove once this runs, by the review of its first form:
//!
//! 1. Fuzz `Endpoint.datagram_take` with raw datagrams, as host and as client: no trap, no state before a true cookie.
//! 2. Fuzz `session.Link.receive` with hostile packets that are truly sealed: acknowledgements, pieces, numbers,
//!    repeats.
//! 3. Simulate the handshake against attackers on the way and off it, replays and floods under made-up addresses: an
//!    honest player joins within a bound.
//! 4. Simulate a peer that acknowledges packets and never takes a reliable message: the bytes sent to it stay bounded,
//!    and it is gone after `session.TIMEOUT`.
//! 5. Simulate two links over a way with a bandwidth and a short queue, with 2 to 4 MiB of reliable messages waiting:
//!    everything arrives, no link ends, and little is sent twice.
//! 6. Simulate a peer that floods messages beside honest ones: no message and no event of the others is lost.
//!
//! `engine/replicate` lists seven to sixteen.
scope transport;

const arena := scope "std/arena";
const conditions := scope "std/net/conditions";
const crypto := scope "std/crypto";
const exchange := scope "std/crypto/exchange";
const handshake := scope "std/net/handshake";
const hash := scope "std/hash";
const identity := scope "std/net/identity";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const memory := scope "std/memory";
const meta := scope "std/meta";
const net := scope "std/net";
const secret := scope "std/crypto/secret";
const session := scope "std/net/session";
const time := scope "std/time";
const wire := scope "std/wire";

pub const Channel := session.Channel;
pub const Conditions := conditions.Conditions;
pub const Message := session.Message;
pub const Reason := session.Reason;
pub const Statistics := session.Statistics;

pub const PEERS_MAX: u32 = 32;
pub const MESSAGE_BYTES_MAX: u64 = session.MESSAGE_BYTES_MAX;
/// Reliable messages that may wait for one peer's acknowledgement.
pub const RELIABLE_MAX: u64 = session.RELIABLE_MAX;
/// The place of the peer a `Loopback` joins, which no endpoint that shares a host with one gives away.
pub const LOCAL_INDEX: u32 = PEERS_MAX - 1;

/// Datagrams one poll reads. The rest waits in the socket, so a flood never holds up a frame.
const DATAGRAMS_PER_POLL: u64 = 4096;
/// Of these, how many of one peer are opened. The rest is read and dropped, so nobody keeps the others' from being
/// reached.
const DATAGRAMS_PER_PEER: u64 = 512;
/// How many of strangers are looked at. Their networks are spread over rows by a hash they cannot know, so a flood from
/// one of them uses up its own row.
const STRANGER_ROWS: u64 = 64;
const DATAGRAMS_PER_ROW: u64 = 16;
/// What one peer is handed in a poll before the rest of its packets is dropped unopened, to be sent again. One packet
/// more adds what one link can hold at the most, and the endpoint's memory has room for that of every peer.
const MESSAGES_PER_PEER: u64 = 4096;
const MESSAGE_BYTES_PER_PEER: u64 = 4 * memory.MEBIBYTE;
/// Slots of the table that finds a seat by its address: twice as many as there are seats.
const SEAT_SLOTS: u64 = 2 * PEERS_MAX;
/// Responses one poll does the curve work for: four to six scalar multiplications each, on the thread that polls. The
/// clients of the rest ask again.
const RESPONSES_PER_POLL: u64 = 4;
const CONNECT_TIMEOUT: time.Duration = time.seconds(5);
const CONNECT_RETRY: time.Duration = time.milliseconds(250);
/// How often an answer to a challenge is sent before a fresh challenge is asked for: the first may have been forged.
const RESPONSE_ATTEMPTS: u32 = 4;
/// How long a seat waits for its first sealed packet, and how long it is safe from others who want one.
const PROOF_TIMEOUT: time.Duration = time.seconds(3);
const PROOF_GRACE: time.Duration = time.milliseconds(500);
/// A peer says something every second, so one silent for longer may have started anew, and whoever proves its keys from
/// the same address has the seat.
const SILENCE: time.Duration = time.milliseconds(1500);
const KEY_BYTES := exchange.KEY_BYTES;

/// One connection. It never comes to mean another peer: once that one is gone, every call takes it and does nothing.
@niche(0)
pub const Peer := struct {
    generation: u32;
    /// Below `PEERS_MAX`, for a table with a row for each peer.
    index: u32;
};

pub const Event := union {
    /// The peer proved its keys and that it is there now, and messages may go to it.
    connected: Peer;
    message: (Peer, Message);
    /// `.none` for a connection that never came to be.
    disconnected: (?Peer, Reason);
};

pub const SendError := union {
    /// The peer left, or is none of this endpoint's.
    gone;
    /// Longer than `MESSAGE_BYTES_MAX`.
    too_large;
    /// The peer stopped acknowledging, and is disconnected with `.timeout`: a reliable message is never lost in
    /// silence.
    backed_up;
};

/// What carries messages, for a layer above that does not care how: an `Endpoint`, a `Loopback`'s end, `Links`, or a
/// type of the program's own over a store's network.
pub const Carrier := struct {};

/// What happened, one thing at a time, and `.none` when that is all for now. The bytes of a message stand until the
/// next `poll` after that `.none`.
pub const Carrier.poll: fn(carrier: *mut Self) -> ?Event;
pub const Carrier.send: fn(
    carrier: *mut Self,
    peer: Peer,
    channel: Channel,
    bytes: Slice(*u8),
) -> Result(void, SendError);
/// Sends what still waits for more to share its packet. The next `poll` would do it, too.
pub const Carrier.flush: fn(carrier: *mut Self);
/// Lets a peer go and tells it why. No event follows, since the caller knows.
pub const Carrier.disconnect: fn(carrier: *mut Self, peer: Peer, reason: Reason);
pub const Carrier.statistics: fn(carrier: *Self, peer: Peer) -> ?Statistics;
/// The key the peer proved it holds, `.none` for one that named none.
pub const Carrier.identity_of: fn(carrier: *Self, peer: Peer) -> ?identity.PublicKey;

pub const Error := union {
    closed;
    reset;
    refused;
    in_use;
    denied;
    unreachable;
    unresolved;
    name_invalid;
    full;
    out_of_memory;
    unsupported;
    failed: net.Failure;
    entropy_unavailable;
};

/// Seats that peers near each other may take, so that nobody fills a host alone. A v4 address may be a whole household
/// or a dormitory behind one router. A v6 customer gets a network of 64, 56 or 48 bits, and can use all of it.
pub const SeatLimits := struct {
    address_v4: u32 = 8;
    network_64: u32 = 8;
    network_56: u32 = 12;
    network_48: u32 = 16;
};

/// How many bytes an address must share for each limit, and the limit.
const SeatLimits.of := fn(limits: *SeatLimits, host: *net.Host) -> (u64, u32)[3] {
    // A v4 address has only the one, three times over.
    let address := (4, limits.address_v4);
    return switch *host {
        case .v4(_): { .{ address, address, address } };
        case .v6(_): { .{ (8, limits.network_64), (7, limits.network_56), (6, limits.network_48) } };
    };
};

pub const Options := struct {
    name: String = "endpoint";
    /// Where a host listens, `.none` for every interface.
    host: ?net.Host = .none;
    /// 0 lets the system pick, which `Endpoint.address` tells. A client leaves it so.
    port: u16 = 0;
    /// Who this side is, copied. A host without one makes one up for as long as it runs, and a client without one is
    /// nobody in particular.
    identity: ?*identity.KeyPair = .none;
    /// The host's key a client insists on. Without it the first host to answer is believed.
    host_key: ?identity.PublicKey = .none;
    peers_max: u32 = PEERS_MAX;
    seat_limits: SeatLimits = .{};
    conditions: Conditions = .{};
    /// Reliable bytes that may wait for one peer's acknowledgement.
    store_bytes: u64 = 4 * memory.MEBIBYTE;
    /// What one connection never exceeds. Below it each finds what its way carries.
    peer_bytes_per_second_max: u64 = 8 * memory.MEBIBYTE;
};

const Seat := struct {
    generation: u32 = 0;
    memory: ?arena.Arena = .none;
    link: ?*mut session.Link = .none;
    address: net.Address = .{ host = net.Host.any_v4, port = 0 };
    identity: identity.PublicKey = identity.NOBODY;
    /// The client's one-time key and the answer it got, to answer the same again when that was lost.
    one_time: identity.PublicKey = identity.NOBODY;
    accept: u8[handshake.ACCEPT_BYTES] = .{};
    /// The other side sealed something with the session's key. Before that the peer exists for nobody outside.
    is_proven: b8 = false;
    opened: time.Duration = .{};
    greeted_last: time.Duration = .{};
    /// Its datagrams in this poll, and the messages in them.
    received: u64 = 0;
    messages: u64 = 0;
    message_bytes: u64 = 0;
};

/// A client's way to its host.
const Attempt := struct {
    lookup: ?net.Lookup = .none;
    to: net.Address = .{ host = net.Host.any_v4, port = 0 };
    started: time.Duration;
    sent_last: ?time.Duration = .none;
    /// Drawn for this attempt. A challenge or a refusal without it is a stranger's.
    number: u64;
    one_time: exchange.KeyPair = .{};
    answer: ?Answer = .none;
    /// A host with another key than the pinned one answered.
    was_foreign: b8 = false;
};

const Answer := struct {
    host_key: identity.PublicKey;
    master: secret.Scratch(KEY_BYTES) = .{};
    packet: u8[handshake.RESPONSE_BYTES] = .{};
    sends: u32 = 1;
};

const PEERS: u64 = 0;
const CHALLENGED: u64 = 1;
const JOINED: u64 = 2;
const OVER_ALLOWANCE: u64 = 3;
const FAILED_PROOF: u64 = 4;
const REPLAYED: u64 = 5;
const REFUSED: u64 = 6;
const STRAY: u64 = 7;
const CONDITIONS_LOST: u64 = 8;
const UNPROVEN: u64 = 9;
const OVER_BUDGET: u64 = 10;
const CONDITIONS_OVERFLOWED: u64 = 11;
const CONDITIONS_DUPLICATED: u64 = 12;
const CONDITIONS_REORDERED: u64 = 13;

const ENDPOINT: live.Kind = .{
    name = "net endpoint",
    numbers = .{
        .{ name = "peers", bound = .refuses },
        .{ name = "challenges sent" },
        .{ name = "peers joined" },
        .{ name = "handshakes over the allowance" },
        .{ name = "handshakes without proof" },
        .{ name = "handshakes replayed" },
        .{ name = "handshakes refused" },
        .{ name = "datagrams from strangers" },
        .{ name = "lost to the conditions" },
        .{ name = "seats without proof" },
        .{ name = "datagrams over the budget" },
        .{ name = "past the queue of the conditions" },
        .{ name = "doubled by the conditions" },
        .{ name = "reordered by the conditions" },
    },
    states = .{ "connecting", "open", "closed" },
};

const State := enum u8 {
    connecting;
    open;
    closed;
};

/// It stands in memory of its own and is used by one thread.
pub const Endpoint := struct {
    memory: arena.Arena;
    delivered: arena.Arena;
    object: live.Object;
    is_host: b8;
    options: Options;
    own: ?exchange.KeyPair = .none;
    /// Who may join. The program changes it at any time; it counts for the next handshake.
    allowed: identity.Allowlist = .{};
    socket: ?net.Datagram = .none;
    conditioner: ?*mut conditions.Conditioner(session.DATAGRAM_BYTES) = .none;
    guard: ?*mut handshake.Guard = .none;
    seats: Seat[PEERS_MAX] = .{};
    /// Where `seat_at` finds a seat by its address: the index of the seat and 1, or 0 for a slot that is empty.
    seat_table: u8[SEAT_SLOTS] = .{};
    attempt: ?Attempt = .none;
    events: (?Event)[];
    event_next: u64 = 0;
    /// How many events wait for the program, from `event_next` on, that are about each peer, so that letting one go
    /// reads the events only where there are some.
    events_unseen: u32[PEERS_MAX] = .{};
    arrived: Message[];
    is_draining: b8 = false;
    responses: u64 = 0;
    strangers: u64[STRANGER_ROWS] = .{};
};

const Endpoint.create := fn(options: Options, is_host: b8, site: meta.Location) -> Result(*mut Endpoint, Error)
requires options.peers_max > 0 and options.peers_max <= PEERS_MAX and options.conditions.is_valid()
    and options.peer_bytes_per_second_max > 0
{
    // Seats, events, scratch and, with conditions, a queue of datagrams. The address space is reserved and taken as
    // needed.
    let mut kept := arena.Arena.create(.{ name = "net endpoint", capacity_bytes = 64 * memory.MEBIBYTE }, site)!;
    defer(.error) kept.destroy(site);
    let mut delivered := arena.Arena.create(.{ name = "net messages", capacity_bytes = 256 * memory.MEBIBYTE }, site)!;
    defer(.error) delivered.destroy(site);
    let endpoint := &mut (kept.push_uninitialized(Endpoint, 1)!)[0];
    *endpoint = .{
        memory = kept,
        delivered,
        object = context.live.open(&ENDPOINT, options.name, site),
        is_host,
        options,
        events = .create(&mut endpoint.memory),
        arrived = .create(&mut endpoint.memory),
    };
    defer(.error) context.live.close(endpoint.object, site);
    context.live.capacity_set(endpoint.object, PEERS, options.peers_max);
    if options.identity is .some(_) or is_host {
        endpoint.own = .some(.{});
    }
    // Filled where it stays, so its secret stands in one place.
    if let .some(own) := &mut endpoint.own {
        if let .some(pair) := options.identity {
            own.set(pair.secret.view(), site);
        } else {
            own.draw(site)!;
        }
    }
    defer(.error) if let .some(own) := &mut endpoint.own {
        own.destroy(site);
    }
    if not options.conditions.is_clean() {
        let conditioner := endpoint.memory.push(conditions.Conditioner(session.DATAGRAM_BYTES))!;
        *conditioner = .create(&mut endpoint.memory, options.conditions)!;
        endpoint.conditioner = .some(conditioner);
        log.warn("this endpoint sends over a bad network on purpose", .{ conditions = f"{options.conditions:?}" });
    }
    return endpoint;
};

/// Hosts at `options.host` and `options.port`.
pub const Endpoint.listen := fn(options: Options, site: meta.Location = meta.caller()) -> Result(*mut Endpoint, Error) {
    let endpoint := Endpoint.create(options, true, site)!;
    defer(.error) endpoint.close(site);
    let guard := endpoint.memory.push_uninitialized(handshake.Guard, 1)!;
    guard[0] = .{};
    endpoint.guard = .some(&mut guard[0]);
    guard[0].draw()!;
    let bound: net.BindOptions = .{ name = options.name, host = options.host, port = options.port };
    endpoint.socket = .some(net.Datagram.open(bound, site)!);
    context.live.state_set(endpoint.object, meta.enum_value(State.open));
    log.info("hosting", .{ name = options.name, address = endpoint.address()!, key = endpoint.key_text() });
    return endpoint;
};

/// Starts joining the host at `name`, a name or an address. Whether it worked is the first event: `.connected`, or
/// `.disconnected` with `.none` for the peer.
pub const Endpoint.connect := fn(
    name: String,
    port: u16,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(*mut Endpoint, Error) {
    let endpoint := Endpoint.create(options, false, site)!;
    defer(.error) endpoint.close(site);
    let mut number: u8[8] = .{};
    secret.entropy_fill(number[..])!;
    let mut reader: wire.Reader = .{ bytes = number[..] };
    let lookup := net.Lookup.start(name, port, .none, site)!;
    endpoint.attempt = .some(
        .{ lookup = .some(lookup), started = context.clock.elapsed(), number = reader.fixed(u64) },
    );
    if let .some(attempt) := &mut endpoint.attempt {
        attempt.one_time.draw(site)!;
    }
    log.info("joining", .{ name, port });
    return endpoint;
};

/// Tells every peer, wipes every key and frees everything. Open messages are gone.
#resource.Release
pub const Endpoint.close := fn(endpoint: *mut Endpoint, site: meta.Location = meta.caller()) {
    let now := context.clock.elapsed();
    let reason: Reason = if endpoint.is_host { .host_closed } else { .requested };
    for index in 0 .. PEERS_MAX {
        endpoint.seat_leave(index, reason, now, site);
    }
    endpoint.held_send(now, true);
    endpoint.attempt_end(site);
    if let .some(socket) := &mut endpoint.socket {
        socket.close(site);
    }
    if let .some(own) := &mut endpoint.own {
        own.destroy(site);
    }
    for seat in &mut endpoint.seats {
        if let .some(kept) := &mut seat.memory {
            kept.destroy(site);
        }
    }
    if let .some(guard) := endpoint.guard {
        guard.wipe();
    }
    context.live.close(endpoint.object, site);
    endpoint.delivered.destroy(site);
    // The endpoint stands in this one, so it is taken out before it goes.
    let mut kept := endpoint.memory;
    kept.destroy(site);
};

/// Where this side is bound; for a client `.closed` before its host's name resolved.
pub const Endpoint.address := fn(endpoint: *Endpoint) -> Result(net.Address, net.Error) {
    let .some(socket) := &endpoint.socket else {
        return .error(.closed);
    };
    return socket.address();
};

/// This side's public key, which its clients may pin.
pub const Endpoint.key := fn(endpoint: *Endpoint) -> ?identity.PublicKey {
    let .some(own) := &endpoint.own else {
        return .none;
    };
    return .some(own.public);
};

const Endpoint.key_text := fn(endpoint: *Endpoint) -> String {
    return if let .some(key) := endpoint.key() { identity.key_text(&key) } else { "none" };
};

const Endpoint.seat_of := fn(endpoint: *mut Endpoint, peer: Peer) -> ?*mut Seat {
    if peer.index >= PEERS_MAX {
        return .none;
    }
    let seat := &mut endpoint.seats[peer.index];
    let is_peer := seat.link is .some(_) and seat.is_proven and seat.generation == peer.generation;
    return if is_peer { .some(seat) } else { .none };
};

const Endpoint.link_read := fn(endpoint: *Endpoint, peer: Peer) -> ?*session.Link {
    if peer.index >= PEERS_MAX {
        return .none;
    }
    let seat := &endpoint.seats[peer.index];
    let .some(link) := seat.link else {
        return .none;
    };
    return if seat.is_proven and seat.generation == peer.generation { .some(link) } else { .none };
};

pub const Endpoint.contains := fn(endpoint: *Endpoint, peer: Peer) -> b8 {
    return endpoint.link_read(peer) is .some(_);
};

pub const Endpoint.statistics := fn(endpoint: *Endpoint, peer: Peer) -> ?Statistics {
    let .some(link) := endpoint.link_read(peer) else {
        return .none;
    };
    return .some(link.statistics_read());
};

pub const Endpoint.identity_of := fn(endpoint: *Endpoint, peer: Peer) -> ?identity.PublicKey {
    if endpoint.link_read(peer) is .none {
        return .none;
    }
    let key := endpoint.seats[peer.index].identity;
    return if key.bytes == identity.NOBODY.bytes { .none } else { .some(key) };
};

pub const Endpoint.address_of := fn(endpoint: *Endpoint, peer: Peer) -> ?net.Address {
    return if endpoint.contains(peer) { .some(endpoint.seats[peer.index].address) } else { .none };
};

const Endpoint.line := fn(endpoint: *Endpoint, to: net.Address) -> ?session.Line {
    let .some(socket) := &endpoint.socket else {
        return .none;
    };
    return .some(.{ socket, conditioner = endpoint.conditioner, to });
};

/// Queues a message for the next packet to that peer. An empty one says nothing and traps.
pub const Endpoint.send := fn(
    endpoint: *mut Endpoint,
    peer: Peer,
    channel: Channel,
    bytes: Slice(*u8),
) -> Result(void, SendError)
requires bytes.count > 0
{
    let .some(seat) := endpoint.seat_of(peer) else {
        return .error(.gone);
    };
    let .some(link) := seat.link else {
        return .error(.gone);
    };
    let .some(line) := endpoint.line(seat.address) else {
        return .error(.gone);
    };
    let sent := link.send(&line, channel, bytes, context.clock.elapsed());
    if sent == .error(.backed_up) {
        log.warn("a peer stopped acknowledging", .{ peer = peer.index, address = seat.address });
        endpoint.seat_end(peer.index, .timeout, true);
    }
    return sent;
};

pub const Endpoint.flush := fn(endpoint: *mut Endpoint) {
    let now := context.clock.elapsed();
    for seat in &mut endpoint.seats {
        if let .some(link) := seat.link and let .some(line) := endpoint.line(seat.address) {
            link.flush(&line, now);
        }
    }
};

pub const Endpoint.disconnect := fn(endpoint: *mut Endpoint, peer: Peer, reason: Reason) {
    if endpoint.contains(peer) {
        log.info("letting a peer go", .{ peer = peer.index, reason });
        endpoint.seat_leave(peer.index, reason, context.clock.elapsed(), meta.caller());
        endpoint.events_void(peer);
    }
};

/// What the caller has not seen yet of a peer it just let go is not shown to it.
const Endpoint.events_void := fn(endpoint: *mut Endpoint, peer: Peer) {
    // Nothing waits for most of the peers most of the time.
    if endpoint.events_unseen[peer.index] == 0 {
        return;
    }
    for index in endpoint.event_next .. endpoint.events.items.count {
        let .some(event) := &endpoint.events[index] else {
            continue;
        };
        if event_about(event) == .some(peer) {
            endpoint.event_seen(event);
            endpoint.events[index] = .none;
        }
    }
};

/// Whom an event is about, `.none` for one that is about nobody.
const event_about := fn(event: *Event) -> ?Peer {
    return switch *event {
        case .connected(it): { .some(it) };
        case .message((it, _)): { .some(it) };
        case .disconnected((it, _)): { it };
    };
};

/// An event that is voided or handed up is no longer one that waits for its peer.
const Endpoint.event_seen := fn(endpoint: *mut Endpoint, event: *Event) {
    if let .some(peer) := event_about(event) {
        endpoint.events_unseen[peer.index] = math.subtract_saturate(endpoint.events_unseen[peer.index], 1);
    }
};

const Endpoint.seat_leave := fn(
    endpoint: *mut Endpoint,
    index: u32,
    reason: Reason,
    now: time.Duration,
    site: meta.Location,
) {
    let seat := &mut endpoint.seats[index];
    if let .some(link) := seat.link {
        if let .some(line) := endpoint.line(seat.address) {
            link.leave(&line, reason, now);
        }
        endpoint.seat_end(index, reason, false, site);
    }
};

/// Frees a seat and wipes what it knew. The generation stays, so an old `Peer` never fits the next one.
const Endpoint.seat_end := fn(
    endpoint: *mut Endpoint,
    index: u32,
    reason: Reason,
    is_told: b8,
    site: meta.Location = meta.caller(),
) {
    let seat := &mut endpoint.seats[index];
    let .some(link) := seat.link else {
        return;
    };
    let was_proven := seat.is_proven;
    if was_proven {
        let statistics := link.statistics_read();
        log.info(
            "a peer is gone",
            .{
                peer = index,
                address = seat.address,
                reason,
                sent = statistics.bytes_sent,
                received = statistics.bytes_received,
            },
        );
    } else {
        log.debug("a seat ended without proof", .{ peer = index, address = seat.address });
    }
    link.destroy(site);
    seat.link = .none;
    seat.identity = identity.NOBODY;
    seat.one_time = identity.NOBODY;
    seat.is_proven = false;
    endpoint.seat_table_build();
    context.live.subtract(endpoint.object, if was_proven { PEERS } else { UNPROVEN });
    if is_told and was_proven {
        endpoint.event_push(.disconnected((.some(.{ generation = seat.generation, index }), reason)));
    }
};

const Endpoint.event_push := fn(endpoint: *mut Endpoint, event: Event) {
    if endpoint.events.push(.some(event)) is .error(_) {
        log.error("no memory for a network event", .{ endpoint = endpoint.options.name });
        return;
    }
    if let .some(peer) := event_about(&event) {
        endpoint.events_unseen[peer.index] += 1;
    }
};

/// The seat a new peer gets, `.none` when there is none for its address. A seat whose holder has proved nothing gives
/// way.
const Endpoint.seat_free := fn(endpoint: *Endpoint, host: *net.Host, now: time.Duration) -> ?u32 {
    let limits := endpoint.options.seat_limits.of(host);
    let mut near: u32[3] = .{};
    let mut taken: u32 = 0;
    let mut free: ?u32 = .none;
    for index in 0 .. PEERS_MAX {
        let seat := &endpoint.seats[index];
        if seat.link is .none {
            free = .some(free.or(index));
            continue;
        }
        taken += 1;
        // By address and not by port, since a second socket is a second port.
        let shared := handshake.shared_bytes(&seat.address.host, host);
        for place in 0 .. limits.count {
            if shared >= limits[place].0 {
                near[place] += 1;
            }
        }
    }
    // How near a seat must be for its end to make room under every limit reached.
    let mut needed: u64 = 0;
    for place in 0 .. limits.count {
        if near[place] >= limits[place].1 {
            needed = math.max(needed, limits[place].0);
        }
    }
    if needed == 0 and taken < endpoint.options.peers_max {
        return free;
    }
    let mut oldest: ?u32 = .none;
    for index in 0 .. PEERS_MAX {
        let seat := &endpoint.seats[index];
        let is_open := seat.link is .some(_) and not seat.is_proven and now - seat.opened > PROOF_GRACE;
        if is_open
            and handshake.shared_bytes(&seat.address.host, host) >= needed
            and (oldest is .none or seat.opened < endpoint.seats[oldest.or(index)].opened) {
                oldest = .some(index);
            }
    }
    return oldest;
};

/// Whoever stood there is gone: one without proof, or one that fell silent and came back. The new one is unproven until
/// `seat_prove`.
const Endpoint.seat_open := fn(
    endpoint: *mut Endpoint,
    index: u32,
    address: net.Address,
    key: crypto.Sensitive,
    now: time.Duration,
) -> Result(*mut Seat, union { unsupported; out_of_memory; }) {
    endpoint.seat_end(index, .timeout, true);
    let seat := &mut endpoint.seats[index];
    if seat.memory is .none {
        // The store, the pieces that wait and room to align them.
        let capacity_bytes := endpoint.options.store_bytes + 2 * memory.MEBIBYTE;
        seat.memory = .some(arena.Arena.create(.{ name = "net peer", capacity_bytes })!);
    }
    let .some(kept) := &mut seat.memory else {
        return .error(.out_of_memory);
    };
    kept.reset();
    let options: session.LinkOptions = .{
        name = f"{address}",
        side = if endpoint.is_host { .second } else { .first },
        store_bytes = endpoint.options.store_bytes,
        bytes_per_second_max = endpoint.options.peer_bytes_per_second_max,
    };
    let link := session.Link.create(kept, key, options, now)!;
    context.live.link_set(link.object, 0, endpoint.object);
    seat.link = .some(link);
    seat.address = address;
    endpoint.seat_table_build();
    seat.opened = now;
    seat.received = 0;
    // 0 is no peer, so the count skips it when it comes round.
    seat.generation = if seat.generation == u32.maximum { 1 } else { seat.generation + 1 };
    context.live.add(endpoint.object, UNPROVEN);
    return seat;
};

/// From here on the peer is one to the program. It hears at once that the key stands on this side, too.
const Endpoint.seat_prove := fn(endpoint: *mut Endpoint, index: u32, now: time.Duration) {
    let seat := &mut endpoint.seats[index];
    seat.is_proven = true;
    context.live.subtract(endpoint.object, UNPROVEN);
    context.live.add(endpoint.object, PEERS);
    context.live.add(endpoint.object, JOINED);
    // Only now, so that a RESPONSE whose ACCEPT never got through can still be answered.
    if let .some(guard) := endpoint.guard {
        guard.spend(seat.one_time);
    }
    endpoint.seat_greet(seat, now);
    endpoint.event_push(.connected(.{ generation = seat.generation, index }));
    log.info("a peer joined", .{ peer = index, address = seat.address, key = identity.key_text(&seat.identity) });
};

const Endpoint.seat_greet := fn(endpoint: *Endpoint, seat: *mut Seat, now: time.Duration) {
    if let .some(link) := seat.link and let .some(line) := endpoint.line(seat.address) {
        link.greet(&line, now);
        seat.greeted_last = now;
    }
};

/// The seat that has `address`. A lookup in `seat_table`: it runs for every datagram that comes in, before any other check.
const Endpoint.seat_at := fn(endpoint: *Endpoint, address: *net.Address) -> ?u32 {
    let mut slot := hash.of(*address) % SEAT_SLOTS;
    for _ in 0 .. SEAT_SLOTS {
        let held := endpoint.seat_table[slot];
        if held == 0 {
            return .none;
        }
        let index: u32 = held - 1;
        let seat := &endpoint.seats[index];
        if seat.link is .some(_) and seat.address == *address {
            return .some(index);
        }
        slot = (slot + 1) % SEAT_SLOTS;
    }
    return .none;
};

/// Makes `seat_table` anew from the seats, whenever one is opened or ended. At most `PEERS_MAX` seats fill half of its
/// slots, so a chain of the slots that are taken always ends at an empty one.
const Endpoint.seat_table_build := fn(endpoint: *mut Endpoint) {
    endpoint.seat_table = .{};
    for index in 0 .. PEERS_MAX {
        let seat := &endpoint.seats[index];
        if seat.link is .none {
            continue;
        }
        let mut slot := hash.of(seat.address) % SEAT_SLOTS;
        while endpoint.seat_table[slot] != 0 limit iterations SEAT_SLOTS {
            slot = (slot + 1) % SEAT_SLOTS;
        }
        endpoint.seat_table[slot] = u8.(index + 1);
    }
};

/// Receives, sends what is due and hands up what happened, one event a call and `.none` when that is all for now.
pub const Endpoint.poll := fn(endpoint: *mut Endpoint) -> ?Event {
    if not endpoint.is_draining {
        endpoint.is_draining = true;
        endpoint.events.clear();
        endpoint.event_next = 0;
        endpoint.events_unseen = .{};
        endpoint.delivered.reset();
        @trace("net.transport.poll") {
            let now := context.clock.elapsed();
            endpoint.datagrams_receive(now);
            endpoint.attempt_update(now);
            endpoint.seats_update(now);
            endpoint.held_send(now, false);
        }
    }
    while endpoint.event_next < endpoint.events.items.count limit none {
        let event := endpoint.events[endpoint.event_next];
        endpoint.event_next += 1;
        if let .some(taken) := &event {
            endpoint.event_seen(taken);
            return event;
        }
    }
    endpoint.is_draining = false;
    return .none;
};

const Endpoint.held_send := fn(endpoint: *mut Endpoint, now: time.Duration, is_final: b8) {
    let .some(conditioner) := endpoint.conditioner else {
        return;
    };
    let .some(socket) := &endpoint.socket else {
        return;
    };
    while let .some(held) := conditioner.next(now, is_final) limit iterations conditions.HELD_MAX {
        if let .error(failure) := socket.send(held.to, held.bytes) {
            log.debug("a datagram was not sent", .{ to = held.to, reason = failure });
        }
    }
    context.live.set(endpoint.object, CONDITIONS_LOST, conditioner.lost_count);
    context.live.set(endpoint.object, CONDITIONS_OVERFLOWED, conditioner.overflowed_count);
    context.live.set(endpoint.object, CONDITIONS_DUPLICATED, conditioner.duplicated_count);
    context.live.set(endpoint.object, CONDITIONS_REORDERED, conditioner.reordered_count);
};

const Endpoint.seats_update := fn(endpoint: *mut Endpoint, now: time.Duration) {
    for index in 0 .. PEERS_MAX {
        let seat := &mut endpoint.seats[index];
        let .some(link) := seat.link else {
            continue;
        };
        let .some(line) := endpoint.line(seat.address) else {
            continue;
        };
        // Whoever has proved nothing is sent nothing.
        if not seat.is_proven {
            if now - seat.opened > PROOF_TIMEOUT {
                endpoint.seat_end(index, .timeout, false);
            }
            continue;
        }
        // The host has no peer before it hears a sealed packet, so a client says one until it is answered.
        if link.statistics.packets_received == 0 and now - seat.greeted_last >= CONNECT_RETRY {
            endpoint.seat_greet(seat, now);
        }
        if let .some(reason) := link.update(&line, now) {
            endpoint.seat_end(index, reason, true);
        }
    }
};

const Endpoint.datagrams_receive := fn(endpoint: *mut Endpoint, now: time.Duration) {
    endpoint.responses = 0;
    endpoint.strangers = .{};
    for seat in &mut endpoint.seats {
        seat.received = 0;
        seat.messages = 0;
        seat.message_bytes = 0;
    }
    let mut datagram: u8[session.DATAGRAM_BYTES] = .{};
    for _ in 0 .. DATAGRAMS_PER_POLL {
        let .some(socket) := &endpoint.socket else {
            return;
        };
        switch socket.receive(datagram[..]) {
            case .value(.none): { return; };
            case .value(.some((count, from))): {
                if count > 0 and count <= datagram.count {
                    endpoint.datagram_take(datagram[0 .. count], from, now);
                }
            };
            case .error(failure): {
                // Some systems report here that an earlier datagram was refused. The others still come.
                log.debug("a datagram was not received", .{ reason = failure });
            };
        }
    }
};

const Endpoint.datagram_take := fn(
    endpoint: *mut Endpoint,
    datagram: Slice(*mut u8),
    from: net.Address,
    now: time.Duration,
) {
    let seat := endpoint.seat_at(&from);
    let mut reader: wire.Reader = .{ bytes = datagram };
    let read := handshake.prefix_read(&mut reader);
    let (count, count_max) := if let .some(index) := seat and read is .none {
        (&mut endpoint.seats[index].received, DATAGRAMS_PER_PEER)
    } else {
        (&mut endpoint.strangers[endpoint.stranger_row(&from)], DATAGRAMS_PER_ROW)
    };
    if *count >= count_max {
        context.live.add(endpoint.object, OVER_BUDGET);
        return;
    }
    *count += 1;
    if let .some(kind) := read {
        if endpoint.is_host {
            endpoint.handshake_answer(kind, datagram, &mut reader, seat, from, now);
        } else {
            endpoint.handshake_follow(kind, datagram, &mut reader, from, now);
        }
        return;
    }
    if let .some(index) := seat {
        endpoint.packet_take(index, datagram, now);
        return;
    }
    context.live.add(endpoint.object, STRAY);
    if endpoint.is_host and let .some(protocol) := handshake.foreign_connect(datagram) {
        // As for a CONNECT, the answer is shorter than the question. Every version draws a number for the attempt and
        // has it here.
        endpoint.refuse(from, protocol, reader.fixed(u64), .version, now);
    }
};

/// A client only waits for its host, which has a row for itself.
const Endpoint.stranger_row := fn(endpoint: *Endpoint, from: *net.Address) -> u64 {
    if let .some(guard) := endpoint.guard {
        return guard.network_of(from) % STRANGER_ROWS;
    }
    let is_awaited := if let .some(attempt) := &endpoint.attempt { attempt.to == *from } else { false };
    return if is_awaited { 0 } else { 1 };
};

const Endpoint.packet_take := fn(endpoint: *mut Endpoint, index: u32, datagram: Slice(*mut u8), now: time.Duration) {
    let seat := &mut endpoint.seats[index];
    let .some(link) := seat.link else {
        return;
    };
    // Unopened and so unacknowledged. What a link hands up counts as delivered, so there has to be room for it.
    if seat.messages >= MESSAGES_PER_PEER or seat.message_bytes >= MESSAGE_BYTES_PER_PEER {
        context.live.add(endpoint.object, OVER_BUDGET);
        return;
    }
    endpoint.arrived.clear();
    let received := link.receive(datagram, &mut endpoint.delivered, &mut endpoint.arrived, now);
    if received is .rejected(_) {
        return;
    }
    if not seat.is_proven {
        endpoint.seat_prove(index, now);
    }
    if let .some(line) := endpoint.line(seat.address) {
        link.answer(&line, now);
    }
    let peer: Peer = .{ generation = seat.generation, index };
    for message in endpoint.arrived {
        seat.messages += 1;
        seat.message_bytes += message.bytes.count;
        endpoint.event_push(.message((peer, *message)));
    }
    if let .closed(reason) := received {
        endpoint.seat_end(index, reason, true);
    }
};

// The host's side of a handshake.

const Endpoint.handshake_answer := fn(
    endpoint: *mut Endpoint,
    kind: handshake.Kind,
    packet: Slice(*u8),
    reader: *mut wire.Reader,
    seat: ?u32,
    from: net.Address,
    now: time.Duration,
) {
    // Answered without an allowance: it takes one short hash, and a limit here could be spent in another's name.
    if kind == .connect and packet.count >= handshake.CONNECT_BYTES {
        endpoint.challenge(reader.fixed(u64), from, now);
    }
    if kind != .response or packet.count != handshake.RESPONSE_BYTES {
        return;
    }
    let number := reader.fixed(u64);
    let cookie := reader.fixed(u64);
    let (.some(one_time), .some(client)) := (key_read(reader), key_read(reader)) else {
        context.live.add(endpoint.object, FAILED_PROOF);
        return;
    };
    if let .some(index) := seat {
        let held := &endpoint.seats[index];
        // The same RESPONSE again says the ACCEPT was lost.
        if held.one_time.bytes == one_time.bytes {
            endpoint.packet_send(from, held.accept[..], now);
            return;
        }
        // Any other waits while the session lives. A client that crashed left a silent one, and before a session stands
        // the last who shows its keys has the seat.
        if held.is_proven and let .some(link) := held.link and now - link.received_last <= SILENCE {
            return;
        }
    }
    let .some(guard) := endpoint.guard else {
        return;
    };
    // Curve work is what costs. Past this poll's share the client's next try is taken, so a response that waits spends
    // no allowance and no cookie.
    if endpoint.responses >= RESPONSES_PER_POLL {
        return;
    }
    if not guard.is_cookie(&from, cookie, now) or guard.is_spent(&one_time) {
        context.live.add(endpoint.object, REPLAYED);
        return;
    }
    if not guard.allows(&from, now) {
        context.live.add(endpoint.object, OVER_ALLOWANCE);
        return;
    }
    let free := if seat is .some(_) { seat } else { endpoint.seat_free(&from.host, now) };
    let .some(index) := free else {
        endpoint.refuse(from, handshake.PROTOCOL, number, .full, now);
        return;
    };
    endpoint.responses += 1;
    @trace("net.transport.join") {
        endpoint.join(index, number, packet, reader, &one_time, &client, from, now);
    }
};

/// A key in its canonical form, `.none` for another spelling of one, which no endpoint sends.
const key_read := fn(reader: *mut wire.Reader) -> ?identity.PublicKey {
    let mut key := identity.NOBODY;
    let bytes := reader.take(KEY_BYTES);
    for index in 0 .. bytes.count {
        key.bytes[index] = bytes[index];
    }
    return if identity.is_canonical(&key) { .some(key) } else { .none };
};

const Endpoint.challenge := fn(endpoint: *mut Endpoint, number: u64, from: net.Address, now: time.Duration) {
    let .some(guard) := endpoint.guard else {
        return;
    };
    let .some(key) := endpoint.key() else {
        return;
    };
    let mut packet: u8[handshake.CHALLENGE_BYTES] = .{};
    let mut writer: wire.Writer = .{ bytes = packet[..] };
    handshake.prefix_write(&mut writer, .challenge);
    writer.fixed(number);
    writer.fixed(guard.cookie(&from, now));
    writer.append(key.bytes[..]);
    endpoint.packet_send(from, packet[..], now);
    context.live.add(endpoint.object, CHALLENGED);
};

/// `number` is the client's own for this attempt, without which it does not believe the refusal.
const Endpoint.refuse := fn(
    endpoint: *mut Endpoint,
    to: net.Address,
    protocol: u32,
    number: u64,
    reason: Reason,
    now: time.Duration,
) {
    let mut packet: u8[handshake.REFUSED_BYTES] = .{};
    let mut writer: wire.Writer = .{ bytes = packet[..] };
    handshake.prefix_write(&mut writer, .refused, protocol);
    writer.fixed(number);
    writer.byte(meta.enum_value(reason));
    endpoint.packet_send(to, packet[..], now);
    context.live.add(endpoint.object, REFUSED);
    // Anyone can cause this one under any address, so it is no line of the log.
    if reason != .version {
        log.info("refused a peer", .{ address = to, reason });
    }
};

/// Checks a RESPONSE and seats its sender. Whatever does not hold is dropped without a word.
const Endpoint.join := fn(
    endpoint: *mut Endpoint,
    index: u32,
    number: u64,
    packet: Slice(*u8),
    reader: *mut wire.Reader,
    one_time: *identity.PublicKey,
    client: *identity.PublicKey,
    from: net.Address,
    now: time.Duration,
) {
    let .some(own) := &endpoint.own else {
        return;
    };
    let parties: handshake.Parties = .{ host = own.public, client_one_time = *one_time, client = *client };
    let naming: ?(*exchange.KeyPair, *identity.PublicKey) = if client.bytes == identity.NOBODY.bytes {
        .none
    } else {
        .some((own, client))
    };
    let mut master: secret.Scratch(KEY_BYTES) = .{};
    defer crypto.wipe(master.bytes[..]);
    if not master_reach((own, one_time), naming, &parties, &mut master) {
        context.live.add(endpoint.object, FAILED_PROOF);
        return;
    }
    let proof_start := packet.count - handshake.PROOF_BYTES;
    let proof := handshake.response_proof(&master, packet[0 .. proof_start]);
    if not proof.is(reader.take(handshake.PROOF_BYTES)) {
        context.live.add(endpoint.object, FAILED_PROOF);
        return;
    }
    // Only now is the key the client's own. Checked before, anyone could borrow a listed one.
    if not endpoint.allowed.admits(client) {
        log.info("a peer is not on the list", .{ address = from, key = identity.key_text(client) });
        endpoint.refuse(from, handshake.PROTOCOL, number, .identity, now);
        return;
    }
    if let .error(failure) := endpoint.accept(index, &master, one_time, client, from, now) {
        log.error("a peer could not be seated", .{ address = from, reason = failure });
        endpoint.refuse(
            from,
            handshake.PROTOCOL,
            number,
            if failure == .unsupported { .unsupported } else { .full },
            now,
        );
    }
};

const Endpoint.accept := fn(
    endpoint: *mut Endpoint,
    index: u32,
    master: *secret.Scratch(KEY_BYTES),
    one_time: *identity.PublicKey,
    client: *identity.PublicKey,
    from: net.Address,
    now: time.Duration,
) -> Result(void, union { unsupported; out_of_memory; entropy_unavailable; weak_key; }) {
    let mut host_one_time: exchange.KeyPair = .{};
    host_one_time.draw()!;
    defer host_one_time.destroy();
    let mut keys: handshake.Session = .{};
    defer keys.wipe();
    let named: ?(*exchange.KeyPair, *identity.PublicKey) = if client.bytes == identity.NOBODY.bytes {
        .none
    } else {
        .some((&host_one_time, client))
    };
    session_reach((&host_one_time, one_time), named, master, &host_one_time.public, &mut keys)!;
    let seat := endpoint.seat_open(index, from, keys.key(), now)!;
    seat.identity = *client;
    seat.one_time = *one_time;
    let mut writer: wire.Writer = .{ bytes = seat.accept[..] };
    handshake.prefix_write(&mut writer, .accept);
    writer.append(host_one_time.public.bytes[..]);
    let proof := keys.accept_proof(seat.accept[0 .. writer.count]);
    writer.append(proof.bytes[..]);
    endpoint.packet_send(from, seat.accept[..], now);
};

/// What both sides reach alike: the shared secret of the client's one-time key and the host's identity and, for a
/// client that named itself, of the two identities, hashed with every key they came of. Each side puts in its own
/// pairs, the host its identity twice. `false` for a key of low order.
const master_reach := fn(
    hosting: (*exchange.KeyPair, *identity.PublicKey),
    naming: ?(*exchange.KeyPair, *identity.PublicKey),
    parties: *handshake.Parties,
    into: *mut secret.Scratch(KEY_BYTES),
) -> b8 {
    let mut hosted: secret.Scratch(KEY_BYTES) = .{};
    defer crypto.wipe(hosted.bytes[..]);
    let mut named: secret.Scratch(KEY_BYTES) = .{};
    defer crypto.wipe(named.bytes[..]);
    if both_agree(hosting, naming, &mut hosted, &mut named) is .error(_) {
        return false;
    }
    handshake.premaster(hosted.bytes[..], named.bytes[..], parties, into);
    return true;
};

/// The same for the keys of the session, of the host's one-time key with the client's and with its identity.
const session_reach := fn(
    one_time: (*exchange.KeyPair, *identity.PublicKey),
    naming: ?(*exchange.KeyPair, *identity.PublicKey),
    master: *secret.Scratch(KEY_BYTES),
    host_one_time: *identity.PublicKey,
    keys: *mut handshake.Session,
) -> Result(void, exchange.WeakKey) {
    let mut shared: secret.Scratch(KEY_BYTES) = .{};
    defer crypto.wipe(shared.bytes[..]);
    let mut named: secret.Scratch(KEY_BYTES) = .{};
    defer crypto.wipe(named.bytes[..]);
    both_agree(one_time, naming, &mut shared, &mut named)!;
    keys.derive(master, shared.bytes[..], named.bytes[..], host_one_time);
};

/// `named` stays zero for a client without an identity. The caller wipes both.
const both_agree := fn(
    first: (*exchange.KeyPair, *identity.PublicKey),
    naming: ?(*exchange.KeyPair, *identity.PublicKey),
    shared: *mut secret.Scratch(KEY_BYTES),
    named: *mut secret.Scratch(KEY_BYTES),
) -> Result(void, exchange.WeakKey) {
    first.0.agree_raw(first.1, shared)!;
    if let .some((own, theirs)) := naming {
        own.agree_raw(theirs, named)!;
    }
    return .value(.{});
};

const Endpoint.packet_send := fn(endpoint: *mut Endpoint, to: net.Address, bytes: Slice(*u8), now: time.Duration) {
    if let .some(line) := endpoint.line(to) {
        line.send(bytes, now);
    }
};

// The client's side of a handshake.

const Endpoint.handshake_follow := fn(
    endpoint: *mut Endpoint,
    kind: handshake.Kind,
    packet: Slice(*u8),
    reader: *mut wire.Reader,
    from: net.Address,
    now: time.Duration,
) {
    let .some(attempt) := &mut endpoint.attempt else {
        return;
    };
    if attempt.lookup is .some(_) or from != attempt.to {
        context.live.add(endpoint.object, STRAY);
        return;
    }
    if kind == .challenge and packet.count == handshake.CHALLENGE_BYTES {
        let number := reader.fixed(u64);
        let cookie := reader.fixed(u64);
        if number == attempt.number and let .some(host_key) := key_read(reader) {
            endpoint.challenge_follow(attempt, cookie, host_key, now);
        }
    } else if kind == .accept and packet.count == handshake.ACCEPT_BYTES {
        if let .some(host_one_time) := key_read(reader) {
            endpoint.accept_follow(attempt, packet, host_one_time, reader.take(handshake.PROOF_BYTES), now);
        }
    } else if kind == .refused and packet.count == handshake.REFUSED_BYTES {
        // Nothing proves a refusal, so it ends an attempt and never a session, and only for who saw this attempt.
        if reader.fixed(u64) == attempt.number {
            endpoint.attempt_fail(reason_or_full(reader.byte()));
        }
    }
};

const reason_or_full := fn(byte: u8) -> Reason {
    return switch session.reason_read(byte) {
        case .version: { .version };
        case .identity: { .identity };
        case .unsupported: { .unsupported };
        case _: { .full };
    };
};

const Endpoint.challenge_follow := fn(
    endpoint: *mut Endpoint,
    attempt: *mut Attempt,
    cookie: u64,
    host_key: identity.PublicKey,
    now: time.Duration,
) {
    // One challenge an attempt, so a second one cannot push the first answer aside.
    if attempt.answer is .some(_) {
        return;
    }
    if let .some(pinned) := endpoint.options.host_key and identity.canonical(pinned).bytes != host_key.bytes {
        // Anyone on the way could send this, so it is noted and the real host waited for.
        if not attempt.was_foreign {
            log.warn("the host answered with another key than the one pinned", .{ address = attempt.to });
        }
        attempt.was_foreign = true;
        return;
    }
    let client := endpoint.key().or(identity.NOBODY);
    let naming: ?(*exchange.KeyPair, *identity.PublicKey) = if let .some(own) := &endpoint.own {
        .some((own, &host_key))
    } else {
        .none
    };
    let parties: handshake.Parties = .{ host = host_key, client_one_time = attempt.one_time.public, client };
    // Filled where it stays, so its secret stands in one place.
    attempt.answer = .some(.{ host_key });
    let .some(answer) := &mut attempt.answer else {
        return;
    };
    if not master_reach((&attempt.one_time, &host_key), naming, &parties, &mut answer.master) {
        crypto.wipe(answer.master.bytes[..]);
        attempt.answer = .none;
        return;
    }
    let mut writer: wire.Writer = .{ bytes = answer.packet[..] };
    handshake.prefix_write(&mut writer, .response);
    writer.fixed(attempt.number);
    writer.fixed(cookie);
    writer.append(attempt.one_time.public.bytes[..]);
    writer.append(client.bytes[..]);
    let proof := handshake.response_proof(&answer.master, answer.packet[0 .. writer.count]);
    writer.append(proof.bytes[..]);
    // At once and not at the next retry, since the player waits.
    endpoint.packet_send(attempt.to, answer.packet[..], now);
    attempt.sent_last = .some(now);
};

const Endpoint.accept_follow := fn(
    endpoint: *mut Endpoint,
    attempt: *mut Attempt,
    packet: Slice(*u8),
    host_one_time: identity.PublicKey,
    proof: Slice(*u8),
    now: time.Duration,
) {
    let .some(answer) := &attempt.answer else {
        return;
    };
    let mut keys: handshake.Session = .{};
    defer keys.wipe();
    let naming: ?(*exchange.KeyPair, *identity.PublicKey) = if let .some(own) := &endpoint.own {
        .some((own, &host_one_time))
    } else {
        .none
    };
    let once := (&attempt.one_time, &host_one_time);
    if session_reach(once, naming, &answer.master, &host_one_time, &mut keys) is .error(_) {
        return;
    }
    // It holds only for whoever has the secret of the key the challenge named.
    if not keys.accept_proof(packet[0 .. packet.count - handshake.PROOF_BYTES]).is(proof) {
        context.live.add(endpoint.object, FAILED_PROOF);
        return;
    }
    let host_key := answer.host_key;
    switch endpoint.seat_open(0, attempt.to, keys.key(), now) {
        case .value(seat): { seat.identity = host_key; };
        case .error(.unsupported): {
            endpoint.attempt_fail(.unsupported);
            return;
        };
        case .error(.out_of_memory): {
            log.error("no memory for the connection", .{ address = attempt.to });
            endpoint.attempt_fail(.full);
            return;
        };
    }
    endpoint.attempt_end(meta.caller());
    context.live.state_set(endpoint.object, meta.enum_value(State.open));
    // The ACCEPT proved the host, and what this sends at once proves the client to it.
    endpoint.seat_prove(0, now);
};

const Endpoint.attempt_update := fn(endpoint: *mut Endpoint, now: time.Duration) {
    let .some(attempt) := &mut endpoint.attempt else {
        return;
    };
    if now - attempt.started > CONNECT_TIMEOUT {
        endpoint.attempt_fail(if attempt.was_foreign { .identity } else { .timeout });
        return;
    }
    if let .some(lookup) := &attempt.lookup {
        switch lookup.poll() {
            case .value(.none): { return; };
            case .value(.some(found)): { attempt.to = found; };
            case .error(failure): {
                log.warn("the host's name did not resolve", .{ reason = failure });
                endpoint.attempt_fail(.timeout);
                return;
            };
        }
        if let .error(failure) := endpoint.attempt_open(attempt, now) {
            log.warn("no socket to join with", .{ reason = failure });
            endpoint.attempt_fail(.timeout);
            return;
        }
    }
    if let .some(sent_last) := attempt.sent_last and now - sent_last < CONNECT_RETRY {
        return;
    }
    attempt.sent_last = .some(now);
    if let .some(answer) := &mut attempt.answer {
        if answer.sends < RESPONSE_ATTEMPTS {
            answer.sends += 1;
            endpoint.packet_send(attempt.to, answer.packet[..], now);
            return;
        }
        crypto.wipe(answer.master.bytes[..]);
        attempt.answer = .none;
    }
    let mut packet: u8[handshake.CONNECT_BYTES] = .{};
    let mut writer: wire.Writer = .{ bytes = packet[..] };
    handshake.prefix_write(&mut writer, .connect);
    writer.fixed(attempt.number);
    endpoint.packet_send(attempt.to, packet[..], now);
};

/// Opens the socket, of the family the name resolved to. The time to connect starts here, so a slow lookup takes none
/// of it.
const Endpoint.attempt_open := fn(
    endpoint: *mut Endpoint,
    attempt: *mut Attempt,
    now: time.Duration,
) -> Result(void, net.Error) {
    let host := switch attempt.to.host.family() {
        case .v4: { net.Host.any_v4 };
        case .v6: { net.Host.any_v6 };
    };
    let options: net.BindOptions = .{
        name = endpoint.options.name,
        host = .some(endpoint.options.host.or(host)),
        port = endpoint.options.port,
    };
    endpoint.socket = .some(net.Datagram.open(options)!);
    if let .some(lookup) := &mut attempt.lookup {
        lookup.close();
    }
    attempt.lookup = .none;
    attempt.started = now;
};

const Endpoint.attempt_fail := fn(endpoint: *mut Endpoint, reason: Reason) {
    log.warn("could not join", .{ reason });
    context.live.failed(endpoint.object, f"{reason}");
    context.live.state_set(endpoint.object, meta.enum_value(State.closed));
    endpoint.attempt_end(meta.caller());
    endpoint.event_push(.disconnected((.none, reason)));
};

/// Nothing secret of an attempt outlives it.
const Endpoint.attempt_end := fn(endpoint: *mut Endpoint, site: meta.Location) {
    let .some(attempt) := &mut endpoint.attempt else {
        return;
    };
    if let .some(lookup) := &mut attempt.lookup {
        lookup.close(site);
    }
    if let .some(answer) := &mut attempt.answer {
        crypto.wipe(answer.master.bytes[..]);
    }
    attempt.one_time.destroy(site);
    endpoint.attempt = .none;
};
