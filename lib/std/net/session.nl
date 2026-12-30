//! One side of one connection once its key stands: what is sealed, acknowledged, sent again, cut in pieces and put
//! together. `std/net/transport` owns the socket and the handshake and drives one `Link` for each peer.
//!
//! A packet is 12 bytes of header, up to 1172 of body and a tag of 16, integers lowest byte first. The header is
//! authenticated with the body, and nothing of a packet is believed before its tag holds.
//!
//! | header | bytes |
//! |---|---|
//! | kind | 1 |
//! | the packet's number, its low half | 2 |
//! | how many of the other side's packets were counted, the newest first | 2 |
//! | which of the 32 before that one arrived | 4 |
//! | the reliable message wanted next | 2 |
//! | pieces in the body | 1 |
scope session;

const aead := scope "std/crypto/aead";
const arena := scope "std/arena";
const conditions := scope "std/net/conditions";
const container := scope "std/container";
const convert := scope "std/convert";
const crypto := scope "std/crypto";
const handshake := scope "std/net/handshake";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const net := scope "std/net";
const storage := scope "std/memory";
const time := scope "std/time";
const wire := scope "std/wire";

/// Fits every path of the internet without being cut on the way.
pub const DATAGRAM_BYTES: u64 = 1200;
const HEADER_BYTES: u64 = 12;
const BODY_BYTES: u64 = DATAGRAM_BYTES - HEADER_BYTES - aead.TAG_BYTES;
const WHOLE_HEADER_BYTES: u64 = 5;
const PIECE_HEADER_BYTES: u64 = 9;
const PIECE_BYTES: u64 = BODY_BYTES - PIECE_HEADER_BYTES;
const PIECES_MAX: u64 = 225;

/// The longest message, the same for both sides, so whatever one can send the other takes.
pub const MESSAGE_BYTES_MAX: u64 = PIECES_MAX * PIECE_BYTES;

/// Reliable messages sent and not yet acknowledged.
pub const RELIABLE_MAX: u64 = 256;

/// A peer that says nothing for this long is gone.
pub const TIMEOUT: time.Duration = time.seconds(10);
/// How often a side with nothing to say says so.
const KEEP_ALIVE: time.Duration = time.seconds(1);
/// How long an acknowledgement waits for a packet to ride on.
const ACKNOWLEDGE_DELAY: time.Duration = time.milliseconds(20);
const RESEND_FIRST_MS: f64 = 250.0;
const RESEND_DOUBLINGS: u32 = 6;
const RESEND_MIN_MS: f64 = 40.0;
const RESEND_MAX_MS: f64 = 2000.0;
/// What a link may send a second, before anything is measured and at the least.
const RATE_FIRST: f64 = 262144.0;
const RATE_MIN: f64 = 65536.0;
/// A link that was quiet may send this long of its rate at once, and never less than so many packets. More would only
/// fall off the end of the shortest queue on the way.
const BURST_SECONDS: f64 = 0.1;
const BURST_PACKETS_MIN: f64 = 16.0;
/// The part of a burst that reliable messages leave to the unreliable ones, which nobody sends again.
const UNRELIABLE_SHARE: f64 = 0.25;
/// Where the loss of one period slows a link down.
const LOSS_SLOWING: f64 = 0.15;
const RATE_SLOWER: f64 = 0.7;
const RATE_FASTER: f64 = 1.25;
const RATE_PROBING: f64 = 1.1;
/// After so many packets an acknowledgement goes at once, since it can only name 33.
const ACKNOWLEDGE_COUNT: u64 = 16;
/// How long the pieces of an unreliable message wait for the rest.
const ARRIVAL_TIMEOUT: time.Duration = time.seconds(5);
const DISCONNECT_COPIES: u64 = 10;

const ACKNOWLEDGED_WINDOW: u64 = 32;
const SENT_WINDOW: u64 = 1024;
/// How far back a number is told from one that came before.
const WINDOW: u64 = 1024;
/// Unreliable messages of which only a part is here.
const PARTIAL_MAX: u64 = 8;
/// A reliable message gathers at its number's low bits, and the unreliable ones share the places behind.
const ARRIVALS_MAX: u64 = RELIABLE_MAX + PARTIAL_MAX;
/// Pieces one peer may have waiting, a little over half a megabyte. A sender has no more of its reliable messages under
/// way, so the other side always has room for them.
const CELLS_MAX: u64 = 512;
/// The cells that are made free in one go, so that a link that never gathers a fragmented message touches none of them.
const CELLS_CHUNK: u64 = 32;
/// The reliable pieces one packet notes. Those past it are sent again unless their message is taken in time.
const CARRIED_MAX: u64 = 4;
/// Where the unreliable ones stand among the arrivals.
const PARTIAL_PLACES := RELIABLE_MAX .. ARRIVALS_MAX;
const CELL_NONE: u32 = u32.maximum;

const FLAG_WHOLE: u8 = 0x80;

/// How a message travels.
pub const Channel := enum u8 {
    /// At most once and in any order; a lost one stays lost. For what the next message replaces.
    unreliable;
    /// Exactly once and in order. A lost one holds up those behind it.
    reliable;
};

/// Why a peer is gone.
pub const Reason := enum u8 {
    requested;
    timeout;
    /// The host has no seat left, or none for this address.
    full;
    /// The two run different versions.
    version;
    /// The peer broke the protocol.
    protocol;
    host_closed;
    /// The host is not the one whose key was pinned, or the client is not on the host's list.
    identity;
    cheating;
    kicked;
    /// The two hold different content.
    content;
    /// This target has no memory beside its arenas, as the web, so nothing here could count what a connection sealed.
    unsupported;
};

pub const reason_read := fn(byte: u8) -> Reason {
    for reason in meta.values(Reason) {
        if meta.enum_value(*reason) == byte {
            return *reason;
        }
    }
    return .requested;
};

/// A message as it arrived.
pub const Message := struct {
    channel: Channel;
    bytes: Slice(*u8);
};

/// Why a packet was thrown away unread.
pub const Rejection := enum u8 {
    /// Too short to hold a header and a tag.
    short;
    /// Its number came before, or is too old to tell.
    replayed;
    /// The tag did not hold: another key, or a byte changed on the way.
    forged;
    /// It holds a true tag and makes no sense.
    malformed;
};

/// What `Link.receive` tells `context.live` of a rejection, by `Rejection` in its order, and no more often than
/// `REJECTION_NOTED_EVERY`: the counters say how many, and the text is the last reason.
const REJECTION_TEXT: String[4] = .{ "short", "replayed", "forged", "malformed" };
const REJECTION_NOTED_EVERY: time.Duration = time.seconds(1);

pub const Received := union {
    taken;
    rejected: Rejection;
    /// The peer said it leaves.
    closed: Reason;
};

/// The socket and the address a link's packets go to, over a bad network when one is asked for.
pub const Line := struct {
    socket: *net.Datagram;
    conditioner: ?*mut conditions.Conditioner(DATAGRAM_BYTES);
    to: net.Address;
};

/// A datagram the host has no room for is lost like any other: what matters is sent again.
pub const Line.send := fn(line: *Line, bytes: Slice(*u8), now: time.Duration) {
    if let .some(conditioner) := line.conditioner {
        conditioner.send(line.to, bytes, now);
        return;
    }
    if let .error(failure) := line.socket.send(line.to, bytes) {
        log.debug("a datagram was not sent", .{ to = line.to, reason = failure });
    }
};

/// What a connection costs and how good it is, for a debug overlay and for a client's clock.
pub const Statistics := struct {
    /// Smoothed. Zero until the first acknowledgement.
    round_trip: time.Duration = .{};
    /// How much the round trip varies.
    jitter: time.Duration = .{};
    /// The share of packets never acknowledged, 0 to 1, over about the last hundred.
    loss: f64 = 0.0;
    bytes_sent: u64 = 0;
    bytes_received: u64 = 0;
    packets_sent: u64 = 0;
    packets_received: u64 = 0;
    /// Over the last whole second.
    bytes_sent_per_second: u64 = 0;
    bytes_received_per_second: u64 = 0;
    /// Reliable messages sent again.
    resent: u64 = 0;
    /// By `Rejection`, in its order.
    rejected: u64[4] = .{};
    /// Reliable messages and bytes still unacknowledged.
    waiting_messages: u64 = 0;
    waiting_bytes: u64 = 0;
    /// How many more may be sent before the connection counts as backed up.
    free_messages: u64 = 0;
    free_bytes: u64 = 0;
    /// What the link lets itself send, from what arrived so far.
    allowed_bytes_per_second: u64 = 0;
    /// Unreliable messages not sent, since the link had nothing left to send them with.
    withheld: u64 = 0;
    /// Messages that arrived out of order or in part and wait for the rest.
    arriving_messages: u64 = 0;
    /// Unreliable messages given up for want of a piece.
    abandoned: u64 = 0;
};

pub const Statistics.rejected_count := fn(statistics: *Statistics) -> u64 {
    let mut count: u64 = 0;
    for rejected in statistics.rejected {
        count += *rejected;
    }
    return count;
};

const ROUND_TRIP: u64 = 0;
const JITTER: u64 = 1;
const LOSS: u64 = 2;
const SENT: u64 = 3;
const RECEIVED: u64 = 4;
const PACKETS_SENT: u64 = 5;
const PACKETS_RECEIVED: u64 = 6;
const RESENT: u64 = 7;
const REJECTED: u64 = 8;
const WAITING: u64 = 9;
const WAITING_BYTES: u64 = 10;
const ARRIVING: u64 = 11;
const ABANDONED: u64 = 12;
const ALLOWED: u64 = 13;
const WITHHELD: u64 = 14;

const LINK: live.Kind = .{
    name = "net peer",
    numbers = .{
        .{ name = "round trip", unit = .nanoseconds },
        .{ name = "jitter", unit = .nanoseconds },
        .{ name = "lost of a million" },
        .{ name = "sent", unit = .bytes },
        .{ name = "received", unit = .bytes },
        .{ name = "packets sent" },
        .{ name = "packets received" },
        .{ name = "messages sent again" },
        .{ name = "packets rejected" },
        .{ name = "messages unacknowledged", bound = .refuses },
        .{ name = "bytes unacknowledged", unit = .bytes, bound = .refuses },
        .{ name = "messages arriving", bound = .evicts },
        .{ name = "messages given up" },
        .{ name = "allowed a second", unit = .bytes },
        .{ name = "messages withheld" },
    },
    links = .{ "endpoint" },
};

/// The newest numbers, each with a mark at its low bits when it was there.
const Window := struct {
    /// One past the newest number there was, 0 before the first.
    next: u64 = 0;
    marks: u64[WINDOW / 64] = .{};
};

/// Whether a number was there, or is too old to tell.
const Window.has := fn(window: *Window, number: u64) -> b8 {
    if number >= window.next {
        return false;
    }
    if window.next - number > WINDOW {
        return true;
    }
    let place := number % WINDOW;
    return (window.marks[place / 64] & (u64.(1) << (place % 64))) != 0;
};

const Window.mark := fn(window: *mut Window, number: u64)
requires not window.has(number)
{
    if number >= window.next {
        if number - window.next >= WINDOW {
            window.marks = .{};
        } else {
            for skipped in window.next .. number {
                let place := skipped % WINDOW;
                window.marks[place / 64] = window.marks[place / 64] & ~(u64.(1) << (place % 64));
            }
        }
        window.next = number + 1;
    }
    let place := number % WINDOW;
    window.marks[place / 64] = window.marks[place / 64] | (u64.(1) << (place % 64));
};

/// Bit `n` stands for the number `n + 1` before the newest.
const Window.before_newest := fn(window: *Window) -> u32 {
    let mut bits: u32 = 0;
    for back in 0 .. ACKNOWLEDGED_WINDOW {
        if window.next >= back + 2 and window.has(window.next - back - 2) {
            bits = bits | (u32.(1) << back);
        }
    }
    return bits;
};

/// A piece of a reliable message, by the message's number.
const Carried := struct {
    id: u64 = 0;
    index: u64 = 0;
};

const Carrying := list.Fixed(Carried, CARRIED_MAX);

/// A packet sent, kept until its acknowledgement can no longer come.
const Sent := struct {
    sequence: u64 = 0;
    at: time.Duration = .{};
    bytes: u64 = 0;
    is_waiting: b8 = false;
    carried: Carrying = .{};
};

/// What `statistics` held when `Link.live_publish` last told `context.live`, so that only the change is added.
const Published := struct {
    bytes_sent: u64 = 0;
    bytes_received: u64 = 0;
    packets_sent: u64 = 0;
    packets_received: u64 = 0;
    resent: u64 = 0;
    rejected: u64 = 0;
    withheld: u64 = 0;
    abandoned: u64 = 0;
};

/// A reliable message until the peer has it. Its bytes stand in the link's store, which is a ring, since messages leave
/// it in the order they entered.
const Pending := struct {
    id: u64 = 0;
    start: u64 = 0;
    count: u64 = 0;
    /// How many pieces were ever queued, up to and with its last.
    pieces_end: u64 = 0;
    /// The next piece of the round being sent, or their number between two rounds.
    piece_next: u64 = 0;
    /// The pieces that arrived, so a round sends only the others.
    arrived: u64[4] = .{};
    arrived_count: u64 = 0;
    /// It arrived whole once and was not taken, so what arrives of it is no sign of progress any more.
    is_doubted: b8 = false;
    /// Rounds done, and those since a piece of it last arrived.
    sends: u32 = 0;
    fruitless: u32 = 0;
    sent_first: time.Duration = .{};
    sent_last: time.Duration = .{};
};

/// What a link's rate is judged by, from one judgement to the next.
const Period := struct {
    started: time.Duration;
    /// Packets that were acknowledged or never will be, and the latter.
    judged: u64 = 0;
    lost: u64 = 0;
    arrived_bytes: u64 = 0;
    /// Reliable messages begun again though nothing of them had arrived, and those the peer has.
    resent: u64 = 0;
    retired: u64 = 0;
    /// Something waited for the budget.
    is_held: b8 = false;
};

const Cell := struct {
    next: u32 = CELL_NONE;
    index: u16 = 0;
    count: u16 = 0;
    bytes: u8[PIECE_BYTES] = .{};
};

/// A message of which pieces are here, or a reliable one that is whole and early.
const Arrival := struct {
    is_used: b8 = false;
    channel: Channel = .unreliable;
    id: u64 = 0;
    pieces: u64 = 0;
    pieces_here: u64 = 0;
    count: u64 = 0;
    here: u64[4] = .{};
    first: u32 = CELL_NONE;
    started: time.Duration = .{};
};

const Arrival.is_whole := fn(arrival: *Arrival) -> b8 {
    return arrival.pieces_here == arrival.pieces;
};

/// One piece of a message as the wire carries it.
const Piece := struct {
    channel: Channel;
    id: u16;
    index: u64;
    pieces: u64;
    bytes: Slice(*u8);
};

pub const LinkOptions := struct {
    name: String;
    /// Which of the two this is; the host is the second.
    side: aead.Side;
    /// Bytes of reliable messages that may wait for their acknowledgement.
    store_bytes: u64;
    /// What the link never sends more of, however good it is.
    bytes_per_second_max: u64;
};

pub const Link := struct {
    channel: aead.Channel;
    object: live.Object;
    created: time.Duration;

    received: Window = .{};
    received_last: time.Duration;
    /// Since when an acknowledgement is owed.
    owed_since: ?time.Duration = .none;
    owed_count: u64 = 0;

    sent: Sent[SENT_WINDOW] = .{};
    /// One past the newest packet known to have arrived or to be lost.
    judged_next: u64 = 0;
    sent_last: time.Duration;
    outgoing: u8[BODY_BYTES] = .{};
    outgoing_count: u64 = 0;
    outgoing_pieces: u8 = 0;
    outgoing_carried: Carrying = .{};

    pending: container.Ring(Pending, RELIABLE_MAX) = .{};
    store: Slice(*mut u8);
    store_start: u64 = 0;
    store_end: u64 = 0;
    reliable_next: u64 = 0;
    /// Pieces of reliable messages ever queued.
    pieces_queued: u64 = 0;
    unreliable_next: u64 = 0;
    /// When the peer last took a reliable message, or a piece of one it did not have.
    progress_last: time.Duration;

    /// Bytes that may go now. Below zero after a long unreliable message, which is sent whole or not at all.
    budget: f64;
    budget_filled: time.Duration;
    allowed: f64;
    allowed_max: f64;
    period: Period;
    /// Whether an unreliable message went since the last reliable piece.
    has_unreliable_gone: b8 = false;
    /// Reliable pieces wait for the budget that unreliable messages used, so those stand back until one went.
    is_reliable_next: b8 = false;

    /// The reliable message to hand up next.
    wanted: u64 = 0;
    /// The unreliable messages handed up.
    seen: Window = .{};
    arrivals: Arrival[ARRIVALS_MAX] = .{};
    arriving: u64 = 0;
    cells: Slice(*mut Cell);
    cells_free: u32 = CELL_NONE;
    /// The first cell that was never made free: those from it on are untouched, and `cell_take` frees more as it needs.
    cells_next: u32 = 0;
    /// The size of the message there was no memory for, 0 once one as large was handed up.
    refused_bytes: u64 = 0;

    round_trip_ms: f64 = 0.0;
    jitter_ms: f64 = 0.0;
    loss: f64 = 0.0;
    statistics: Statistics = .{};
    /// What `context.live` was told of `statistics`, which it is told of once for each `update`.
    published: Published = .{};
    /// When `context.live` was last told why a packet was rejected.
    rejection_noted: ?time.Duration = .none;
    /// Before this no message of the reliable queue is due, and `.none` where one may be, or where nothing is known.
    pending_due: ?time.Duration = .none;
    rate_started: time.Duration;
    rate_sent: u64 = 0;
    rate_received: u64 = 0;
};

/// `key` is copied, and no session before or after may have it: the packets count from 0 under it. `memory` holds the
/// link's buffers and nothing it gives back before the link closes. It is no arena that a rewind or a save puts back:
/// the next packet would trap, since its number would go out twice.
pub const Link.create := fn(
    memory: *mut arena.Arena,
    key: crypto.Sensitive,
    options: LinkOptions,
    now: time.Duration,
    site: meta.Location = meta.caller(),
) -> Result(*mut Link, union { unsupported; out_of_memory; })
requires options.bytes_per_second_max > 0
{
    let link := &mut (memory.push_uninitialized(Link, 1)!)[0];
    let store := memory.push_uninitialized(u8, options.store_bytes)!;
    // Not written: a cell is linked in by `cell_take` when it is first needed, and all of it is written when it is used.
    let cells := memory.push_uninitialized(Cell, CELLS_MAX)!;
    // The last of what can fail, so nothing has to close it again.
    let channel := aead.Channel.create_from_fresh_key(memory, options.name, key, options.side, site)!;
    let allowed_max := convert.round_nearest(f64, options.bytes_per_second_max);
    let allowed := math.min(RATE_FIRST, allowed_max);
    *link = .{
        object = context.live.open(&LINK, options.name, site),
        created = now,
        received_last = now,
        sent_last = now,
        rate_started = now,
        progress_last = now,
        budget = burst_of(allowed),
        budget_filled = now,
        allowed,
        allowed_max,
        period = .{ started = now },
        channel,
        store,
        cells,
    };
    context.live.capacity_set(link.object, WAITING, RELIABLE_MAX);
    context.live.capacity_set(link.object, WAITING_BYTES, options.store_bytes);
    context.live.capacity_set(link.object, ARRIVING, ARRIVALS_MAX);
    return link;
};

/// Wipes the key. The buffers go with their arena.
#resource.Release
pub const Link.destroy := fn(link: *mut Link, site: meta.Location = meta.caller()) {
    link.channel.destroy(site);
    context.live.close(link.object, site);
    link.object = .{};
};

pub const Link.statistics_read := fn(link: *Link) -> Statistics {
    let mut statistics := link.statistics;
    statistics.round_trip = duration_of(link.round_trip_ms);
    statistics.jitter = duration_of(link.jitter_ms);
    statistics.loss = link.loss;
    statistics.waiting_messages = link.pending.count;
    statistics.waiting_bytes = link.store_end - link.store_start;
    statistics.free_messages = RELIABLE_MAX - link.pending.count;
    statistics.free_bytes = link.store.count - (link.store_end - link.store_start);
    statistics.allowed_bytes_per_second = convert.saturate(u64, link.allowed);
    statistics.arriving_messages = link.arriving;
    return statistics;
};

const duration_of := fn(milliseconds: f64) -> time.Duration {
    return time.nanoseconds(convert.saturate(s64, milliseconds * 1000000.0));
};

// Sending.

/// Queues a message, and sends what fills a packet and the budget has room for. The rest goes out with `flush` or
/// `update`. An unreliable message the budget has no room for is lost here instead of on the way, and so is one that
/// would take the turn of a reliable piece.
///
/// `.backed_up` says the peer has not acknowledged anything for so long that nothing more fits. A reliable message is
/// never dropped in silence, so the caller ends such a connection.
pub const Link.send := fn(
    link: *mut Link,
    line: *Line,
    channel: Channel,
    bytes: Slice(*u8),
    now: time.Duration,
) -> Result(void, union { too_large; backed_up; })
requires bytes.count > 0
{
    if bytes.count > MESSAGE_BYTES_MAX {
        return .error(.too_large);
    }
    link.budget_fill(now);
    switch channel {
        case .unreliable: {
            if link.budget <= 0.0 or link.is_reliable_next {
                link.period.is_held = true;
                link.statistics.withheld += 1;
                return .value(.{});
            }
            link.has_unreliable_gone = true;
            let id := link.unreliable_next;
            link.unreliable_next += 1;
            for index in 0 .. pieces_of(bytes.count) {
                link.piece_append(line, .unreliable, id, .given(bytes), bytes.count, index, now);
            }
        };
        case .reliable: {
            if link.store_end - link.store_start + bytes.count > link.store.count {
                return .error(.backed_up);
            }
            let start := link.store_end;
            let pieces_end := link.pieces_queued + pieces_of(bytes.count);
            let pending: Pending = .{ id = link.reliable_next, start, count = bytes.count, pieces_end };
            // Nothing was owed before, so the peer had nothing to be slow with.
            if link.pending.count == 0 {
                link.progress_last = now;
            }
            if link.pending.push(pending) is .error(_) {
                return .error(.backed_up);
            }
            link.store_write(start, bytes);
            link.store_end += bytes.count;
            link.pending_due = .none;
            link.reliable_next += 1;
            link.pieces_queued = pieces_end;
            _ = link.pending_go_on(line, link.pending.count - 1, now);
        };
    }
};

/// Puts `bytes` into the store, a ring, at `position`, which counts every byte ever stored. A run that reaches the end
/// goes on at the start, so it is two copies at the most.
const Link.store_write := fn(link: *mut Link, position: u64, bytes: Slice(*u8)) {
    let start := position % link.store.count;
    let first := math.min(bytes.count, link.store.count - start);
    storage.copy(link.store[start .. start + first], bytes[..first]);
    storage.copy(link.store[0 .. bytes.count - first], bytes[first..]);
};

const Source := union {
    given: Slice(*u8);
    /// A place in the link's store.
    stored: u64;
};

/// Puts one piece of a message into the packet being filled, and sends that first when the piece has no room in it.
const Link.piece_append := fn(
    link: *mut Link,
    line: *Line,
    channel: Channel,
    id: u64,
    source: Source,
    count: u64,
    index: u64,
    now: time.Duration,
) {
    let is_whole := count <= PIECE_BYTES;
    let header := if is_whole { WHOLE_HEADER_BYTES } else { PIECE_HEADER_BYTES };
    let offset := index * PIECE_BYTES;
    let piece_count := math.min(PIECE_BYTES, count - offset);
    if link.outgoing_count + header + piece_count > BODY_BYTES {
        link.flush(line, now);
    }
    let mut writer: wire.Writer = .{ bytes = link.outgoing[..], count = link.outgoing_count };
    writer.byte(meta.enum_value(channel) | (if is_whole { FLAG_WHOLE } else { 0 }));
    writer.fixed(convert.truncate(u16, id));
    if not is_whole {
        writer.fixed(convert.exact(u16, index));
        writer.fixed(convert.exact(u16, pieces_of(count)));
    }
    writer.fixed(convert.exact(u16, piece_count));
    switch source {
        case .given(bytes): { writer.append(bytes[offset .. offset + piece_count]); };
        case .stored(start): {
            // As in `store_write`, the piece is one run or two.
            let place := (start + offset) % link.store.count;
            let first := math.min(piece_count, link.store.count - place);
            writer.append(link.store[place .. place + first]);
            writer.append(link.store[0 .. piece_count - first]);
        };
    }
    assert not writer.is_full;
    link.outgoing_count = writer.count;
    // A piece takes six bytes at the least, so their number stays below 196.
    link.outgoing_pieces += 1;
    if channel == .reliable {
        link.has_unreliable_gone = false;
        // One not noted is sent again for nothing, at the worst.
        if link.outgoing_carried.count < CARRIED_MAX {
            _ = link.outgoing_carried.push(.{ id, index });
        }
    }
};

const pieces_of := fn(count: u64) -> u64 {
    return (count + PIECE_BYTES - 1) / PIECE_BYTES;
};

/// Sends the packet being filled, if anything is in it.
pub const Link.flush := fn(link: *mut Link, line: *Line, now: time.Duration) {
    if link.outgoing_pieces > 0 {
        let body := link.outgoing[0 .. link.outgoing_count];
        link.packet_send(line, .data, body, link.outgoing_pieces, now, link.outgoing_carried);
        link.outgoing_count = 0;
        link.outgoing_pieces = 0;
        link.outgoing_carried = .{};
    }
};

const Link.packet_send := fn(
    link: *mut Link,
    line: *Line,
    kind: handshake.Kind,
    body: Slice(*u8),
    pieces: u8,
    now: time.Duration,
    carried: Carrying = .{},
) {
    let sequence := link.channel.counter_next();
    let mut packet: u8[DATAGRAM_BYTES] = .{};
    let mut writer: wire.Writer = .{ bytes = packet[..] };
    writer.byte(meta.enum_value(kind));
    writer.fixed(convert.truncate(u16, sequence));
    writer.fixed(convert.truncate(u16, link.received.next));
    writer.fixed(link.received.before_newest());
    writer.fixed(convert.truncate(u16, link.wanted));
    writer.byte(pieces);
    writer.append(body);
    let end := writer.count;
    let sealed := link.channel.seal(packet[0 .. HEADER_BYTES], packet[HEADER_BYTES .. end]);
    assert sealed.counter == sequence;
    writer.append(sealed.tag.bytes[..]);
    line.send(packet[0 .. writer.count], now);

    // Whoever still waits in the slot this one needs heard nothing for a whole window.
    if sequence - link.judged_next >= SENT_WINDOW {
        link.sent_judge(sequence - SENT_WINDOW + 1);
    }
    link.sent[sequence % SENT_WINDOW] = .{ sequence, at = now, bytes = writer.count, is_waiting = true, carried };
    link.budget -= convert.round_nearest(f64, writer.count);
    link.sent_last = now;
    link.owed_since = .none;
    link.owed_count = 0;
    link.statistics.bytes_sent += writer.count;
    link.statistics.packets_sent += 1;
};

/// Tells the peer that this side leaves, several times over, since nobody will answer. Then `destroy`.
pub const Link.leave := fn(link: *mut Link, line: *Line, reason: Reason, now: time.Duration) {
    link.flush(line, now);
    let said: u8[1] = .{ meta.enum_value(reason) };
    for _ in 0 .. DISCONNECT_COPIES {
        link.packet_send(line, .disconnect, said[..], 0, now);
    }
};

/// Sends what is due again, what waits and what is owed, as far as the budget goes. `.timeout` when the peer was silent
/// or took no reliable message for too long.
pub const Link.update := fn(link: *mut Link, line: *Line, now: time.Duration) -> ?Reason {
    if now - link.received_last > TIMEOUT or link.is_stalled(now) {
        return .some(.timeout);
    }
    link.arrivals_age(now);
    link.rate_judge(now);
    link.budget_fill(now);
    link.pending_send(line, now);
    link.flush(line, now);
    let is_owed := if let .some(since) := link.owed_since { now - since >= ACKNOWLEDGE_DELAY } else { false };
    if is_owed or now - link.sent_last >= KEEP_ALIVE {
        link.packet_send(line, .data, .{}, 0, now);
    }
    link.rate_update(now);
    link.live_publish();
    return .none;
};

/// Tells `context.live` what the statistics gathered since the last time: once for each `update`, and not for each
/// packet, whose counters would each take several atomic operations on lines the other threads share.
const Link.live_publish := fn(link: *mut Link) {
    let statistics := &link.statistics;
    let before := link.published;
    let current := Published.{
        bytes_sent = statistics.bytes_sent,
        bytes_received = statistics.bytes_received,
        packets_sent = statistics.packets_sent,
        packets_received = statistics.packets_received,
        resent = statistics.resent,
        rejected = statistics.rejected_count(),
        withheld = statistics.withheld,
        abandoned = statistics.abandoned,
    };
    link.published = current;
    link.live_add(SENT, current.bytes_sent - before.bytes_sent);
    link.live_add(RECEIVED, current.bytes_received - before.bytes_received);
    link.live_add(PACKETS_SENT, current.packets_sent - before.packets_sent);
    link.live_add(PACKETS_RECEIVED, current.packets_received - before.packets_received);
    link.live_add(RESENT, current.resent - before.resent);
    link.live_add(REJECTED, current.rejected - before.rejected);
    link.live_add(WITHHELD, current.withheld - before.withheld);
    link.live_add(ABANDONED, current.abandoned - before.abandoned);
};

const Link.live_add := fn(link: *Link, number: u64, more: u64) {
    if more > 0 {
        context.live.add(link.object, number, more);
    }
};

/// Says at once what arrived when that is more than the next packet could wait with. After each packet taken.
pub const Link.answer := fn(link: *mut Link, line: *Line, now: time.Duration) {
    if link.owed_count >= ACKNOWLEDGE_COUNT {
        link.packet_send(line, .data, .{}, 0, now);
    }
};

/// Sends an empty packet, which proves the key and asks for nothing.
pub const Link.greet := fn(link: *mut Link, line: *Line, now: time.Duration) {
    link.packet_send(line, .data, .{}, 0, now);
};

/// Whether the peer had the oldest reliable message sent whole and for too long took neither it nor a new piece of any.
/// That it acknowledges packets meanwhile says nothing: a hostile one would, to be sent the same bytes for ever.
const Link.is_stalled := fn(link: *Link, now: time.Duration) -> b8 {
    if link.pending.count == 0 or link.pending[0].sends == 0 {
        return false;
    }
    return now - link.progress_last > TIMEOUT and now - link.pending[0].sent_first > TIMEOUT;
};

/// The oldest first, since it holds up the others. When an unreliable message went last and the budget lets no
/// piece go now, the next turn is a reliable one's: unreliable messages go down to a budget of 0, and would alone use
/// all that a narrow way carries.
const Link.pending_send := fn(link: *mut Link, line: *Line, now: time.Duration) {
    if let .some(due) := link.pending_due {
        if now < due {
            link.is_reliable_next = false;
            return;
        }
    }
    let mut going: Going = .on;
    for index in 0 .. link.pending.count {
        going = link.pending_go_on(line, index, now);
        if going != .on {
            break;
        }
    }
    link.is_reliable_next = going == .no_budget and link.has_unreliable_gone;
    link.pending_due = if going == .on { link.pending_due_find() } else { .none };
};

/// When the first of the messages is next due, which is when the round that was sent last of one of them ends, or `.none`
/// when one waits for something else: a piece that the budget held back, or the message ahead of it. Whatever changes
/// the queue or the waiting time, which is every acknowledgement and every round trip noted, takes this back with
/// `pending_wake`.
const Link.pending_due_find := fn(link: *Link) -> ?time.Duration {
    let mut due: ?time.Duration = .none;
    for index in 0 .. link.pending.count {
        let pending := &link.pending[index];
        if pending.piece_next != pieces_of(pending.count) {
            return .none;
        }
        if pending.arrived_count == pending.piece_next and index > 0 {
            continue;
        }
        let next := pending.sent_last + link.resend_wait(pending.fruitless);
        if due is .none or next < due.or(next) {
            due = .some(next);
        }
    }
    return due;
};

/// Whether the messages behind one may go on too.
const Going := enum {
    on;
    no_budget;
    /// The peer may have no room for a message so far behind the oldest.
    no_room;
};

/// Sends what is left of a message's round, or begins the next one when that is due.
const Link.pending_go_on := fn(link: *mut Link, line: *Line, index: u64, now: time.Duration) -> Going {
    let oldest := &link.pending[0];
    let pending := &mut link.pending[index];
    if pending.pieces_end + pieces_of(oldest.count) - oldest.pieces_end > CELLS_MAX {
        return .no_room;
    }
    let pieces := pieces_of(pending.count);
    if pending.piece_next == pieces {
        let is_there := pending.arrived_count == pieces;
        if (is_there and index > 0) or now - pending.sent_last < link.resend_wait(pending.fruitless) {
            return .on;
        }
        if is_there {
            // The peer would have taken the oldest, so it had no memory and let go of it.
            pending.arrived = .{};
            pending.arrived_count = 0;
            pending.is_doubted = true;
        }
        pending.piece_next = 0;
        if pending.fruitless > 0 {
            link.period.resent += 1;
        }
        link.statistics.resent += 1;
    }
    while pending.piece_next < pieces limit iterations PIECES_MAX {
        if pending.has(pending.piece_next) {
            pending.piece_next += 1;
            continue;
        }
        if link.budget < burst_of(link.allowed) * UNRELIABLE_SHARE {
            link.period.is_held = true;
            return .no_budget;
        }
        link.piece_append(line, .reliable, pending.id, .stored(pending.start), pending.count, pending.piece_next, now);
        pending.piece_next += 1;
    }
    if pending.sends == 0 {
        pending.sent_first = now;
    }
    pending.sends += 1;
    pending.fruitless += 1;
    pending.sent_last = now;
    return .on;
};

const Pending.has := fn(pending: *Pending, index: u64) -> b8 {
    return (pending.arrived[index / 64] & (u64.(1) << (index % 64))) != 0;
};

/// A packet with this piece in it was acknowledged.
const Link.pending_note := fn(link: *mut Link, carried: *Carried, now: time.Duration) {
    if link.pending.count == 0 or carried.id < link.pending[0].id {
        return;
    }
    // Their numbers follow each other.
    let pending := &mut link.pending[carried.id - link.pending[0].id];
    if pending.has(carried.index) {
        return;
    }
    let word := carried.index / 64;
    pending.arrived[word] = pending.arrived[word] | (u64.(1) << (carried.index % 64));
    pending.arrived_count += 1;
    if not pending.is_doubted {
        pending.fruitless = 0;
        link.progress_last = now;
    }
    link.pending_due = .none;
};

const burst_of := fn(allowed: f64) -> f64 {
    let packets := BURST_PACKETS_MIN * convert.round_nearest(f64, DATAGRAM_BYTES);
    return math.max(allowed * BURST_SECONDS, packets);
};

const Link.budget_fill := fn(link: *mut Link, now: time.Duration) {
    let elapsed := (now - link.budget_filled).seconds();
    link.budget = math.min(link.budget + link.allowed * elapsed, burst_of(link.allowed));
    link.budget_filled = now;
};

/// Slower on loss and for a peer that takes nothing of what it is sent again, faster while something waits and arrives.
const Link.rate_judge := fn(link: *mut Link, now: time.Duration) {
    let period := link.period;
    let window := (now - period.started).seconds();
    if window < math.clamp(link.round_trip_ms * 0.002, 0.1 ..= 1.0) {
        return;
    }
    let judged := convert.round_nearest(f64, period.judged);
    let is_lossy := period.judged >= 8 and convert.round_nearest(f64, period.lost) > judged * LOSS_SLOWING;
    if is_lossy or (period.resent > 0 and period.retired == 0) {
        // What does arrive is what the way carries, so loss never pushes a link below it, and a little more finds more.
        let carried := if is_lossy { convert.round_nearest(f64, period.arrived_bytes) / window } else { 0.0 };
        let slower := math.max(link.allowed * RATE_SLOWER, carried * RATE_PROBING);
        link.allowed = math.clamp(slower, math.min(RATE_MIN, link.allowed_max) ..= link.allowed);
    } else if period.is_held {
        link.allowed = math.min(link.allowed * RATE_FASTER, link.allowed_max);
    }
    link.period = .{ started = now };
};

/// Twice as long after a round of which nothing arrived, so a peer that never takes a message is not flooded with it.
const Link.resend_wait := fn(link: *Link, fruitless: u32) -> time.Duration {
    let first := if link.round_trip_ms <= 0.0 {
        RESEND_FIRST_MS
    } else {
        link.round_trip_ms * 1.5 + link.jitter_ms * 4.0 + 10.0
    };
    let mut wait := math.max(first, RESEND_MIN_MS);
    for _ in 1 .. math.clamp(fruitless, 1 ..= RESEND_DOUBLINGS + 1) {
        wait = wait * 2.0;
    }
    return duration_of(math.min(wait, RESEND_MAX_MS));
};

const Link.rate_update := fn(link: *mut Link, now: time.Duration) {
    let window := (now - link.rate_started).seconds();
    if window < 1.0 {
        return;
    }
    let statistics := &mut link.statistics;
    statistics.bytes_sent_per_second = per_second(statistics.bytes_sent - link.rate_sent, window);
    statistics.bytes_received_per_second = per_second(statistics.bytes_received - link.rate_received, window);
    link.rate_started = now;
    link.rate_sent = statistics.bytes_sent;
    link.rate_received = statistics.bytes_received;
    context.live.set(link.object, ROUND_TRIP, convert.saturate(u64, link.round_trip_ms * 1000000.0));
    context.live.set(link.object, JITTER, convert.saturate(u64, link.jitter_ms * 1000000.0));
    context.live.set(link.object, LOSS, convert.saturate(u64, link.loss * 1000000.0));
    context.live.set(link.object, WAITING, link.pending.count);
    context.live.set(link.object, WAITING_BYTES, link.store_end - link.store_start);
    context.live.set(link.object, ARRIVING, link.arriving);
    context.live.set(link.object, ALLOWED, convert.saturate(u64, link.allowed));
};

const per_second := fn(bytes: u64, window: f64) -> u64 {
    return convert.saturate(u64, convert.round_nearest(f64, bytes) / window);
};

// Receiving.

/// Opens a packet where it stands and acts on it. Whole messages go to `into`, their bytes to `memory`.
pub const Link.receive := fn(
    link: *mut Link,
    packet: Slice(*mut u8),
    memory: *mut arena.Arena,
    into: *mut Message[],
    now: time.Duration,
) -> Received {
    let received := link.packet_read(packet, memory, into, now);
    if let .rejected(why) := received {
        link.statistics.rejected[meta.enum_value(why)] += 1;
        link.rejection_note(why, now);
    }
    return received;
};

/// Rejected packets are what a stranger or a bad network sends in bulk, so `context.live`, whose failure note takes the
/// lock of its registry, hears the last reason once a second, as a constant text. The count of them goes with the
/// statistics.
const Link.rejection_note := fn(link: *mut Link, why: Rejection, now: time.Duration) {
    if let .some(noted) := link.rejection_noted {
        if now - noted < REJECTION_NOTED_EVERY {
            return;
        }
    }
    link.rejection_noted = .some(now);
    context.live.failed(link.object, REJECTION_TEXT[meta.enum_value(why)]);
};

const Link.packet_read := fn(
    link: *mut Link,
    packet: Slice(*mut u8),
    memory: *mut arena.Arena,
    into: *mut Message[],
    now: time.Duration,
) -> Received {
    if packet.count < HEADER_BYTES + aead.TAG_BYTES {
        return .rejected(.short);
    }
    let mut header: wire.Reader = .{ bytes = packet[0 .. HEADER_BYTES] };
    let kind := header.byte();
    let sequence := sequence_expand(link.received.next, header.fixed(u16));
    let acknowledged := header.fixed(u16);
    let acknowledged_bits := header.fixed(u32);
    let peer_wants := header.fixed(u16);
    let pieces := header.byte();
    if link.received.has(sequence) {
        return .rejected(.replayed);
    }
    let body_end := packet.count - aead.TAG_BYTES;
    let mut proof: aead.Tag = .{ bytes = .{} };
    for index in 0 .. aead.TAG_BYTES {
        proof.bytes[index] = packet[body_end + index];
    }
    let body := packet[HEADER_BYTES .. body_end];
    if link.channel.open(sequence, packet[0 .. HEADER_BYTES], body, &proof) is .error(_) {
        return .rejected(.forged);
    }

    link.received.mark(sequence);
    link.received_last = now;
    link.statistics.bytes_received += packet.count;
    link.statistics.packets_received += 1;
    link.acknowledge(acknowledged, acknowledged_bits, now);
    link.pending_retire(peer_wants, now);

    if kind == meta.enum_value(handshake.Kind.disconnect) {
        return .closed(if body.count > 0 { reason_read(body[0]) } else { .requested });
    }
    // A true tag is no promise of sense. The whole body is checked before any of it counts.
    if kind != meta.enum_value(handshake.Kind.data) or not is_well_formed(body, pieces) {
        return .rejected(.malformed);
    }
    if pieces > 0 {
        link.owed_since = .some(link.owed_since.or(now));
        link.owed_count += 1;
    }
    let mut reader: wire.Reader = .{ bytes = body };
    for _ in 0 .. pieces {
        if let .some(piece) := piece_read(&mut reader) {
            link.piece_take(&piece, memory, into, now);
        }
    }
    // After every packet, so one there was no memory for is handed up as soon as there is.
    link.arrivals_deliver(memory, into);
    return .taken;
};

const is_well_formed := fn(body: Slice(*u8), pieces: u8) -> b8 {
    let mut reader: wire.Reader = .{ bytes = body };
    for _ in 0 .. pieces {
        if piece_read(&mut reader) is .none {
            return false;
        }
    }
    return reader.finish();
};

/// A piece as the sender cuts them: every one full but the last, none empty, no bit used that means nothing.
const piece_read := fn(reader: *mut wire.Reader) -> ?Piece {
    let first := reader.byte();
    let is_whole := (first & FLAG_WHOLE) != 0;
    let channel: Channel = switch first & ~FLAG_WHOLE {
        case 0: { .unreliable };
        case 1: { .reliable };
        case _: { return .none; };
    };
    let id := reader.fixed(u16);
    let index := if is_whole { 0 } else { u64.(reader.fixed(u16)) };
    let pieces := if is_whole { 1 } else { u64.(reader.fixed(u16)) };
    let count := u64.(reader.fixed(u16));
    let bytes := reader.take(count);
    if reader.is_broken or count == 0 or count > PIECE_BYTES or index >= pieces or pieces > PIECES_MAX {
        return .none;
    }
    if (not is_whole and pieces == 1) or (index + 1 < pieces and count != PIECE_BYTES) {
        return .none;
    }
    return .some(.{ channel, id, index, pieces, bytes });
};

const Link.piece_take := fn(
    link: *mut Link,
    piece: *Piece,
    memory: *mut arena.Arena,
    into: *mut Message[],
    now: time.Duration,
) {
    let near := if piece.channel == .reliable { link.wanted } else { link.seen.next };
    let id := sequence_expand(near, piece.id);
    if link.is_done(piece.channel, id) {
        return;
    }
    if piece.pieces == 1 and (piece.channel == .unreliable or id == link.wanted) {
        if link.deliver(memory, into, piece.channel, piece.bytes) {
            link.done_mark(piece.channel, id);
            // Only a hostile peer sends one message both whole and in pieces, so nothing is looked for while none gathers.
            if link.arriving > 0 {
                if let .some(position) := link.arrival_find(piece.channel, id) {
                    link.arrival_remove(position);
                }
            }
            link.arrivals_deliver(memory, into);
        }
        return;
    }
    let position := link.arrival_of(piece, id, now);
    let arrival := &mut link.arrivals[position];
    let word := piece.index / 64;
    let bit := u64.(1) << (piece.index % 64);
    if arrival.pieces != piece.pieces or (arrival.here[word] & bit) != 0 {
        return;
    }
    let .some(cell) := link.cell_take(position) else {
        if arrival.pieces_here == 0 {
            link.arrival_remove(position);
        }
        return;
    };
    let store := &mut link.cells[cell];
    store.next = arrival.first;
    store.index = convert.exact(u16, piece.index);
    store.count = convert.exact(u16, piece.bytes.count);
    storage.copy(store.bytes[..piece.bytes.count], piece.bytes);
    arrival.first = cell;
    arrival.here[word] = arrival.here[word] | bit;
    arrival.pieces_here += 1;
    arrival.count += piece.bytes.count;
    if not arrival.is_whole() {
        return;
    }
    if piece.channel == .unreliable {
        if link.arrival_deliver(position, memory, into) {
            link.done_mark(.unreliable, id);
        }
        link.arrival_remove(position);
    }
};

/// Whether a message was handed up already, or is one this side cannot take. A reliable one too far ahead is not
/// marked, since its sender brings it again.
const Link.is_done := fn(link: *Link, channel: Channel, id: u64) -> b8 {
    if channel == .reliable {
        return id < link.wanted or id - link.wanted >= RELIABLE_MAX;
    }
    return link.seen.has(id);
};

const Link.done_mark := fn(link: *mut Link, channel: Channel, id: u64) {
    if channel == .reliable {
        assert id == link.wanted;
        link.wanted += 1;
    } else {
        link.seen.mark(id);
    }
};

/// One look for a reliable message, whose number names its place, and eight for an unreliable one.
const Link.arrival_find := fn(link: *Link, channel: Channel, id: u64) -> ?u64 {
    let place := id % RELIABLE_MAX;
    let places := if channel == .reliable { place .. place + 1 } else { PARTIAL_PLACES };
    for position in places {
        let arrival := &link.arrivals[position];
        if arrival.is_used and arrival.id == id {
            return .some(position);
        }
    }
    return .none;
};

/// Where the message of `piece` gathers, a new place for a new one. The oldest of too many partial unreliable ones is
/// given up. The window of `is_done` bounds the reliable ones.
const Link.arrival_of := fn(link: *mut Link, piece: *Piece, id: u64, now: time.Duration) -> u64 {
    if let .some(position) := link.arrival_find(piece.channel, id) {
        return position;
    }
    let position := if piece.channel == .reliable { id % RELIABLE_MAX } else { link.partial_place() };
    link.arrivals[position] =
        .{ is_used = true, channel = piece.channel, id, pieces = piece.pieces, started = now };
    link.arriving += 1;
    return position;
};

const Link.partial_place := fn(link: *mut Link) -> u64 {
    let mut oldest: u64 = RELIABLE_MAX;
    for position in PARTIAL_PLACES {
        if not link.arrivals[position].is_used {
            return position;
        }
        if link.arrivals[position].started < link.arrivals[oldest].started {
            oldest = position;
        }
    }
    link.partial_abandon(oldest);
    return oldest;
};

const Link.partial_abandon := fn(link: *mut Link, position: u64) {
    link.statistics.abandoned += 1;
    link.arrival_remove(position);
};

/// Gives up the oldest partial unreliable message that holds a cell, but the one at `spared`.
const Link.partial_evict := fn(link: *mut Link, spared: u64) -> b8 {
    let mut oldest: ?u64 = .none;
    for position in PARTIAL_PLACES {
        let arrival := &link.arrivals[position];
        if arrival.first == CELL_NONE or position == spared {
            continue;
        }
        if oldest is .none or arrival.started < link.arrivals[oldest.or(position)].started {
            oldest = .some(position);
        }
    }
    let .some(position) := oldest else {
        return false;
    };
    link.partial_abandon(position);
    return true;
};

/// A cell for the arrival at `position`. When none is left the partial unreliable ones give way first, and then, for
/// the reliable message everything waits for, the one furthest ahead that holds any, whose sender
/// brings it again. Only a peer that has more under way than it may gets that far.
const Link.cell_take := fn(link: *mut Link, position: u64) -> ?u32 {
    if link.cells_free == CELL_NONE {
        link.cells_extend();
    }
    if link.cells_free == CELL_NONE and not link.partial_evict(position) {
        let wanting := &link.arrivals[position];
        if wanting.channel == .unreliable or wanting.id != link.wanted {
            return .none;
        }
        let mut furthest := position;
        for ahead in 1 .. RELIABLE_MAX {
            let other := (link.wanted + ahead) % RELIABLE_MAX;
            if link.arrivals[other].first != CELL_NONE {
                furthest = other;
            }
        }
        if furthest == position {
            return .none;
        }
        link.arrival_remove(furthest);
    }
    if link.cells_free == CELL_NONE {
        return .none;
    }
    let cell := link.cells_free;
    link.cells_free = link.cells[cell].next;
    return .some(cell);
};

/// Makes the next `CELLS_CHUNK` cells that were never free, free, as far as there are any.
const Link.cells_extend := fn(link: *mut Link) {
    let end := math.min(u64.(link.cells_next) + CELLS_CHUNK, CELLS_MAX);
    for index in u64.(link.cells_next) .. end {
        link.cell_free(convert.exact(u32, index));
    }
    link.cells_next = convert.exact(u32, end);
};

const Link.cell_free := fn(link: *mut Link, cell: u32) {
    link.cells[cell].next = link.cells_free;
    link.cells_free = cell;
};

const Link.arrival_remove := fn(link: *mut Link, position: u64) {
    let mut cell := link.arrivals[position].first;
    link.arrivals[position] = .{};
    link.arriving -= 1;
    while cell != CELL_NONE limit iterations CELLS_MAX {
        let next := link.cells[cell].next;
        link.cell_free(cell);
        cell = next;
    }
};

const Link.arrivals_age := fn(link: *mut Link, now: time.Duration) {
    // The pieces of a reliable message come again, so what is here of it stays useful.
    for position in PARTIAL_PLACES {
        let arrival := &link.arrivals[position];
        if arrival.is_used and now - arrival.started > ARRIVAL_TIMEOUT {
            link.partial_abandon(position);
        }
    }
};

/// Hands up every reliable message that is next and whole.
const Link.arrivals_deliver := fn(link: *mut Link, memory: *mut arena.Arena, into: *mut Message[]) {
    loop limit iterations RELIABLE_MAX {
        let .some(position) := link.arrival_find(.reliable, link.wanted) else {
            return;
        };
        if not link.arrivals[position].is_whole() or not link.arrival_deliver(position, memory, into) {
            return;
        }
        link.done_mark(.reliable, link.wanted);
        link.arrival_remove(position);
    }
};

const Link.arrival_deliver := fn(link: *mut Link, position: u64, memory: *mut arena.Arena, into: *mut Message[]) -> b8 {
    let arrival := &link.arrivals[position];
    let .value(bytes) := memory.push_uninitialized(u8, arrival.count) else {
        return link.refused(arrival.channel, arrival.count);
    };
    let mut cell := arrival.first;
    while cell != CELL_NONE limit iterations PIECES_MAX {
        let store := &link.cells[cell];
        let start := u64.(store.index) * PIECE_BYTES;
        storage.copy(bytes[start .. start + u64.(store.count)], store.bytes[..u64.(store.count)]);
        cell = store.next;
    }
    return link.kept(into.push(.{ channel = arrival.channel, bytes }), arrival.channel, arrival.count);
};

/// Copies a message out of the packet it came in, `false` when there is no memory for it.
const Link.deliver := fn(
    link: *mut Link,
    memory: *mut arena.Arena,
    into: *mut Message[],
    channel: Channel,
    bytes: Slice(*u8),
) -> b8 {
    let .value(copy) := memory.copy(bytes) else {
        return link.refused(channel, bytes.count);
    };
    return link.kept(into.push(.{ channel, bytes = copy }), channel, bytes.count);
};

const Link.kept := fn(link: *mut Link, pushed: $R, channel: Channel, count: u64) -> b8 {
    if pushed is .error(_) {
        return link.refused(channel, count);
    }
    if count >= link.refused_bytes {
        link.refused_bytes = 0;
    }
    return true;
};

/// Says so once, since a reliable message is tried again with every packet.
const Link.refused := fn(link: *mut Link, channel: Channel, count: u64) -> b8 {
    if link.refused_bytes == 0 {
        log.warn("no memory for a message that arrived", .{ channel, bytes = count });
        link.refused_bytes = count;
    }
    return false;
};

// Numbers and acknowledgements.

/// The number whose low half is `low`, of all such the one closest to `near`.
const sequence_expand := fn(near: u64, low: u16) -> u64 {
    let candidate := (near & ~u64.(u16.maximum)) | u64.(low);
    if candidate + 32768 < near {
        return candidate + 65536;
    }
    if candidate > near + 32768 and candidate >= 65536 {
        return candidate - 65536;
    }
    return candidate;
};

const Link.acknowledge := fn(link: *mut Link, low: u16, bits: u32, now: time.Duration) {
    let counted := sequence_expand(link.channel.counter_next(), low);
    if counted == 0 or counted > link.channel.counter_next() {
        return;
    }
    let newest := counted - 1;
    for back in 0 ..= ACKNOWLEDGED_WINDOW {
        if back > newest or (back > 0 and (bits & (u32.(1) << (back - 1))) == 0) {
            continue;
        }
        let sent := &mut link.sent[(newest - back) % SENT_WINDOW];
        if not sent.is_waiting or sent.sequence != newest - back {
            continue;
        }
        sent.is_waiting = false;
        link.period.arrived_bytes += sent.bytes;
        for carried in sent.carried {
            link.pending_note(carried, now);
        }
        // An older packet's acknowledgement rides on later ones and would read too long.
        if back == 0 {
            link.round_trip_note((now - sent.at).milliseconds());
        }
    }
    // No later acknowledgement names one further back than this.
    if newest > ACKNOWLEDGED_WINDOW {
        link.sent_judge(newest - ACKNOWLEDGED_WINDOW);
    }
};

/// Counts every packet before `until` that has no acknowledgement by now as lost.
const Link.sent_judge := fn(link: *mut Link, until: u64) {
    while link.judged_next < until limit iterations SENT_WINDOW {
        let sent := &mut link.sent[link.judged_next % SENT_WINDOW];
        link.loss = link.loss * 0.98 + (if sent.is_waiting { 0.02 } else { 0.0 });
        link.period.judged += 1;
        if sent.is_waiting {
            link.period.lost += 1;
        }
        sent.is_waiting = false;
        link.judged_next += 1;
    }
};

const Link.round_trip_note := fn(link: *mut Link, sample: f64) {
    // The time a message waits for its acknowledgement is made of it.
    link.pending_due = .none;
    if link.round_trip_ms == 0.0 {
        link.round_trip_ms = math.max(sample, 0.001);
        return;
    }
    link.jitter_ms = link.jitter_ms * 0.9 + math.abs(sample - link.round_trip_ms) * 0.1;
    link.round_trip_ms = link.round_trip_ms * 0.9 + sample * 0.1;
    log.histogram("net.round_trip_ms", sample);
};

/// Lets go of what the peer has. One that wants a message never sent is not believed.
const Link.pending_retire := fn(link: *mut Link, low: u16, now: time.Duration) {
    if link.pending.count == 0 {
        return;
    }
    let wanted := sequence_expand(link.pending[0].id, low);
    if wanted > link.reliable_next {
        log.debug("a peer acknowledged a message it was never sent", .{ wanted, sent = link.reliable_next });
        return;
    }
    while link.pending.count > 0 and link.pending[0].id < wanted limit iterations RELIABLE_MAX {
        if let .some(retired) := link.pending.pop() {
            link.store_start = retired.start + retired.count;
            link.period.retired += 1;
            link.progress_last = now;
        }
    }
    link.pending_due = .none;
};
