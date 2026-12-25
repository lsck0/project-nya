//! A connection within one process, for a player who hosts, a single player's own host and a test that wants no network
//! at all. Nothing that `send` took is lost, cut or encrypted, and a message is there at the other end's next `poll`.
//!
//! ```nya
//! let pair := loopback.Pair.create()!;
//! defer pair.close();
//! let mut host := pair.host();
//! let mut player := pair.client();
//! ```
scope loopback;

const arena := scope "std/arena";
const identity := scope "std/net/identity";
const live := scope "std/live";
const log := scope "std/log";
const memory := scope "std/memory";
const math := scope "std/math";
const meta := scope "std/meta";
const transport := scope "std/net/transport";

const Event := transport.Event;
const Peer := transport.Peer;

/// What each end calls the other: the last place, which an endpoint beside it leaves free.
pub const OTHER: Peer = .{ generation = 1, index = transport.LOCAL_INDEX };

const MESSAGES: u64 = 0;
const BYTES: u64 = 1;
const WAITING: u64 = 2;

const PAIR: live.Kind = .{
    name = "net loopback",
    numbers = .{ .{ name = "messages" }, .{ name = "carried", unit = .bytes }, .{ name = "waiting" } },
};

/// What goes one way. Two halves, so that one is read while the other fills.
const Lane := struct {
    halves: Half[2] = .{};
    filling: u64 = 0;
    read_next: u64 = 0;
    is_reading: b8 = false;
    has_greeted: b8 = false;
    /// Why the other end left, until this one is told, which is after all it sent. It needs no room, so it always
    /// arrives.
    ended: ?transport.Reason = .none;
    statistics: transport.Statistics = .{};
};

const Half := struct {
    memory: ?arena.Arena = .none;
    events: Event[] = .{};
    /// The most events a round of this half held, so the list of the next starts with room for as many.
    events_peak: u64 = 0;
};

pub const Pair := struct {
    memory: arena.Arena;
    object: live.Object;
    /// To the host, and to the client.
    lanes: Lane[2] = .{};
    is_open: b8 = true;
};

/// `capacity_bytes` is what may wait for one end's next `poll`, the list of the messages included.
pub const Pair.create := fn(
    name: String = "local player",
    capacity_bytes: u64 = 64 * memory.MEBIBYTE,
    site: meta.Location = meta.caller(),
) -> Result(*mut Pair, arena.OutOfMemory) {
    let mut kept := arena.Arena.create(.{ name = "net loopback", capacity_bytes = memory.MEBIBYTE }, site)!;
    defer(.error) kept.destroy(site);
    let pair := &mut (kept.push_uninitialized(Pair, 1)!)[0];
    *pair = .{ memory = kept, object = context.live.open(&PAIR, name, site) };
    defer(.error) pair.halves_destroy(site);
    for lane in &mut pair.lanes {
        for half in &mut lane.halves {
            half.memory = .some(arena.Arena.create(.{ name = "net loopback half", capacity_bytes }, site)!);
            half.clear();
        }
    }
    return pair;
};

/// The list stands beside the messages, so it goes with them and is made anew.
const Half.clear := fn(half: *mut Half) {
    if let .some(kept) := &mut half.memory {
        half.events_peak = math.max(half.events_peak, half.events.items.count);
        kept.reset();
        half.events = .create(kept);
        // A list that is short of room only grows, which a round after round that holds as much does again and again.
        _ = half.events.reserve(half.events_peak);
    }
};

const Pair.halves_destroy := fn(pair: *mut Pair, site: meta.Location) {
    for lane in &mut pair.lanes {
        for half in &mut lane.halves {
            if let .some(kept) := &mut half.memory {
                kept.destroy(site);
            }
        }
    }
    context.live.close(pair.object, site);
};

#resource.Release
pub const Pair.close := fn(pair: *mut Pair, site: meta.Location = meta.caller()) {
    pair.halves_destroy(site);
    // The pair stands in this one, so it is taken out before it goes.
    let mut kept := pair.memory;
    kept.destroy(site);
};

/// One end, small enough to copy. It meets `transport.Carrier`.
pub const End := struct {
    pair: *mut Pair;
    reads: u64;
};

pub const Pair.host := fn(pair: *mut Pair) -> End {
    return .{ pair, reads = 0 };
};

pub const Pair.client := fn(pair: *mut Pair) -> End {
    return .{ pair, reads = 1 };
};

pub const End.poll := fn(end: *mut End) -> ?Event {
    let lane := &mut end.pair.lanes[end.reads];
    if not lane.is_reading {
        lane.is_reading = true;
        lane.read_next = 0;
        if not lane.has_greeted {
            lane.has_greeted = true;
            return .some(.connected(OTHER));
        }
        lane.filling = 1 - lane.filling;
        lane.halves[lane.filling].clear();
    }
    let half := &lane.halves[1 - lane.filling];
    // Before the first swap both halves may be new, and the one being read is then empty.
    if lane.read_next < half.events.items.count {
        lane.read_next += 1;
        context.live.subtract(end.pair.object, WAITING);
        return .some(half.events[lane.read_next - 1]);
    }
    lane.is_reading = false;
    if lane.halves[lane.filling].events.items.count == 0 and let .some(reason) := lane.ended {
        lane.ended = .none;
        return .some(.disconnected((.some(OTHER), reason)));
    }
    return .none;
};

const End.event_push := fn(end: *mut End, event: Event) -> b8 {
    let lane := &mut end.pair.lanes[1 - end.reads];
    if lane.halves[lane.filling].events.push(event) is .error(_) {
        return false;
    }
    context.live.add(end.pair.object, WAITING);
    return true;
};

pub const End.send := fn(
    end: *mut End,
    peer: Peer,
    channel: transport.Channel,
    bytes: Slice(*u8),
) -> Result(void, transport.SendError)
requires bytes.count > 0
{
    if peer != OTHER or not end.pair.is_open {
        return .error(.gone);
    }
    // The same limit as over a network, so a game does not work alone and fail with others.
    if bytes.count > transport.MESSAGE_BYTES_MAX {
        return .error(.too_large);
    }
    let lane := &mut end.pair.lanes[1 - end.reads];
    let copied: ?Slice(*u8) = if let .some(kept) := &mut lane.halves[lane.filling].memory
        and let .value(copy) := kept.copy(bytes) {
            .some(copy)
        } else {
            .none
        };
    let is_kept := if let .some(copy) := copied {
        end.event_push(.message((OTHER, .{ channel, bytes = copy })))
    } else {
        false
    };
    if not is_kept {
        log.warn("the other end of a loopback does not read", .{ bytes = bytes.count });
        if channel == .reliable {
            return .error(.backed_up);
        }
        return .value(.{});
    }
    lane.statistics.packets_sent += 1;
    lane.statistics.bytes_sent += bytes.count;
    context.live.add(end.pair.object, MESSAGES);
    context.live.add(end.pair.object, BYTES, bytes.count);
};

/// Nothing waits: a message is the other end's as soon as it is sent.
pub const End.flush := fn(_: *mut End) {};

/// The other end still reads what was sent before and then learns of it.
pub const End.disconnect := fn(end: *mut End, peer: Peer, reason: transport.Reason) {
    if peer == OTHER and end.pair.is_open {
        end.pair.lanes[1 - end.reads].ended = .some(reason);
        end.pair.is_open = false;
    }
};

pub const End.statistics := fn(end: *End, peer: Peer) -> ?transport.Statistics {
    if peer != OTHER {
        return .none;
    }
    let incoming := &end.pair.lanes[end.reads].statistics;
    let mut statistics := end.pair.lanes[1 - end.reads].statistics;
    statistics.packets_received = incoming.packets_sent;
    statistics.bytes_received = incoming.bytes_sent;
    // Nothing here waits for an answer, so there is always as much room as over a network at its best.
    statistics.free_messages = transport.RELIABLE_MAX;
    statistics.free_bytes = 4 * memory.MEBIBYTE;
    return .some(statistics);
};

pub const End.identity_of := fn(_: *End, _: Peer) -> ?identity.PublicKey {
    return .none;
};

/// A host's connections of both sorts at once: the players of an endpoint and the one in this process. Either may be
/// missing, so a program that decides at its start how it runs has one type for all of it. It meets
/// `transport.Carrier`.
pub const Links := struct {
    endpoint: ?*mut transport.Endpoint = .none;
    local: ?End = .none;
    /// The local player's events of this round are handed up, and the endpoint's follow.
    is_local_read: b8 = false;
} requires not has_clash(endpoint, local);

/// An endpoint that seats 32 could give the local player's place away.
const has_clash := fn(endpoint: ?*mut transport.Endpoint, local: ?End) -> b8 {
    let .some(shared) := endpoint else {
        return false;
    };
    return local is .some(_) and shared.is_host and shared.options.peers_max >= transport.PEERS_MAX;
};

pub const Links.poll := fn(links: *mut Links) -> ?Event {
    if let .some(local) := &mut links.local and not links.is_local_read {
        if let .some(event) := local.poll() {
            return .some(event);
        }
        links.is_local_read = true;
    }
    if let .some(endpoint) := links.endpoint and let .some(event) := endpoint.poll() {
        return .some(event);
    }
    links.is_local_read = false;
    return .none;
};

pub const Links.send := fn(
    links: *mut Links,
    peer: Peer,
    channel: transport.Channel,
    bytes: Slice(*u8),
) -> Result(void, transport.SendError) {
    if let .some(local) := &mut links.local and peer == OTHER {
        return local.send(peer, channel, bytes);
    }
    let .some(endpoint) := links.endpoint else {
        return .error(.gone);
    };
    return endpoint.send(peer, channel, bytes);
};

pub const Links.flush := fn(links: *mut Links) {
    if let .some(endpoint) := links.endpoint {
        endpoint.flush();
    }
};

pub const Links.disconnect := fn(links: *mut Links, peer: Peer, reason: transport.Reason) {
    if let .some(local) := &mut links.local and peer == OTHER {
        local.disconnect(peer, reason);
    } else if let .some(endpoint) := links.endpoint {
        endpoint.disconnect(peer, reason);
    }
};

pub const Links.statistics := fn(links: *Links, peer: Peer) -> ?transport.Statistics {
    if let .some(local) := &links.local and peer == OTHER {
        return local.statistics(peer);
    }
    let .some(endpoint) := links.endpoint else {
        return .none;
    };
    return endpoint.statistics(peer);
};

pub const Links.identity_of := fn(links: *Links, peer: Peer) -> ?identity.PublicKey {
    let .some(endpoint) := links.endpoint else {
        return .none;
    };
    return if peer == OTHER and links.local is .some(_) { .none } else { endpoint.identity_of(peer) };
};
