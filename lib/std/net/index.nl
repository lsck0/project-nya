//! Sockets, the waits over them and name lookups, R-130. No socket ever blocks: a call with nothing to do yet answers
//! `.none` or `false`, and only `wait` and `Watcher.wait` sleep. Every call crosses `context.network`, R-224.
//!
//! ```nya
//! let mut listener := net.Listener.open(.{ port = 8080 })!;
//! defer listener.close();
//!
//! if let .some((stream, from)) := listener.accept()! {
//!     log.info("connected", .{ from });
//! }
//! ```
//!
//! Every listener, stream, datagram socket, watcher and lookup is listed while it is open, `context.live.walk()`, with
//! its addresses, the call that made it, its state, its last failure, what went through it and what the system holds of
//! it at that moment. A call that does work or waits is a trace span, `net.send`, and a failure is logged with the
//! socket it struck. `condition` asks the system about one socket.
scope net;

const atomic := scope "std/atomic";
const convert := scope "std/convert";
const error := scope "std/error";
const io := scope "std/io";
const iter := scope "std/iter";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const system := scope "std/os/socket";
const text := scope "std/text";
const time := scope "std/time";

/// Connections that may wait to be accepted before the host refuses one.
pub const BACKLOG_DEFAULT: u32 = 64;
/// Sockets one `wait` takes. A program watching more wants a `Watcher`, whose wait costs what is ready and not what is
/// open.
pub const WAIT_COUNT_MAX: u64 = 2048;
/// Events one `Watcher.wait` hands back at most. The rest stay ready for the next one.
pub const WATCHER_EVENTS_MAX: u64 = 1024;
/// Bytes of a name a lookup takes. A host name has at most 253.
pub const NAME_BYTES_MAX: u64 = 255;
/// Hosts one lookup keeps of a name that has more.
pub const LOOKUP_HOSTS_MAX: u64 = 16;
/// Names one network asks the system for at once. A further lookup asks when it is polled and another has ended.
pub const LOOKUPS_MAX: u32 = 32;

pub const Operation := enum {
    listen;
    bind;
    connect;
    accept;
    send;
    receive;
    wait;
    watch;
    look_up;
    configure;
};

/// What the system refused, and its own code for why, 0 where it gave none. A negative code is one of the resolver's
/// own, `EAI_AGAIN` as -3 on Linux and as -2 on Android.
pub const Failure := struct {
    operation: Operation;
    code: s32;
};

pub const Failure.exit_code: u8 = 74;

pub const Error := union {
    /// The peer ended the stream, or this end already did. The socket is finished.
    closed;
    /// The connection broke, and what was under way in it is lost. The socket is finished.
    reset;
    /// Nobody listens there.
    refused;
    /// The port is taken.
    in_use;
    /// The system forbids it to this process, as a port below 1024.
    denied;
    /// There is no route to the address, or the host lacks its family.
    unreachable;
    /// The name does not resolve, or not in the family asked for.
    unresolved;
    /// The name is empty, too long or holds a zero byte.
    name_invalid;
    /// The wait or the watcher holds no more sockets.
    full;
    /// The process or the system has as many sockets open as it may. `socket_limit_raise` lifts the process's limit.
    exhausted;
    out_of_memory;
    /// The target has no sockets, as the web and bare metal.
    unsupported;
    failed: Failure;
};

// Addresses.

pub const Family := enum u8 {
    v4;
    v6;
};

/// An address without its port. Two connections of one machine have equal hosts.
pub const Host := union {
    v4: u8[4];
    v6: struct {
        bytes: u8[16];
        /// The interface a link-local address belongs to, 0 for every other address.
        zone: u32 = 0;
    };
};

/// Every interface of one family.
pub const Host.any_v4: Host = .v4(.{ 0, 0, 0, 0 });
pub const Host.any_v6: Host = .v6(.{ bytes = .{ 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0 } });
pub const Host.loopback_v4: Host = .v4(.{ 127, 0, 0, 1 });
pub const Host.loopback_v6: Host = .v6(.{ bytes = .{ 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1 } });

pub const Host.family := fn(host: *Host) -> Family {
    return switch host {
        case .v4(_): { .v4 };
        case .v6(_): { .v6 };
    };
};

/// What stands before the four bytes of an IPv4 address in `::ffff:0:0/96` and in RFC 6052's `64:ff9b::/96`.
const V4_MAPPED: u8[12] = .{ 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF };
const V4_TRANSLATED: u8[12] = .{ 0, 0x64, 0xFF, 0x9B, 0, 0, 0, 0, 0, 0, 0, 0 };

/// Whom a limit counts, the one rule of all of std: an IPv4 address whole and an IPv6 one's /64, the least a provider
/// gives one customer, who may call from any part of it. An IPv4 address in IPv6 form is the IPv4 one, behind a NAT64's
/// `64:ff9b::/96` too, where all of IPv4 would share one /64.
pub const Host.customer := fn(host: *Host) -> Host {
    let .v6(address) := *host else {
        return *host;
    };
    let bytes := address.bytes;
    if text.starts_with(bytes[..], V4_MAPPED[..]) or text.starts_with(bytes[..], V4_TRANSLATED[..]) {
        return .v4(.{ bytes[12], bytes[13], bytes[14], bytes[15] });
    }
    let mut kept: u8[16] = .{};
    for index in u64.(0) .. 8 {
        kept[index] = bytes[index];
    }
    return .v6(.{ bytes = kept, zone = address.zone });
};

/// Reads `127.0.0.1`, `::1` or `fe80::1%2`. An octet is decimal without a leading zero, and a zone is a number.
pub const Host.parse := fn(source: String) -> Result(Host, convert.ParseError) {
    let bytes := source.bytes();
    if bytes.count == 0 {
        return .error(.empty);
    }
    let is_v6 := bytes |> iter.any(fn(byte) byte == ':');
    if not is_v6 {
        return .v4(octets_parse(bytes, 0)!);
    }

    let .some(percent) := bytes |> iter.position(fn(byte) byte == '%') else {
        return .v6(.{ bytes = groups_parse(bytes)! });
    };
    let .value(zone) := u32.parse(source[(percent + 1)..]) else {
        return .error(.invalid(percent + 1));
    };
    return .v6(.{ bytes = groups_parse(bytes[..percent])!, zone });
};

/// Writes the canonical text of RFC 5952, with the zone where there is one.
pub const Host.format := fn(host: *Host, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    switch host {
        case .v4(octets): {
            out.write(f"{octets[0]}.{octets[1]}.{octets[2]}.{octets[3]}")!;
        };
        case .v6(.{ bytes, zone }): {
            groups_format(bytes, out)!;
            if zone != 0 {
                out.write(f"%{zone}")!;
            }
        };
    }
};

pub const Address := struct {
    host: Host;
    port: u16;
};

/// Writes `1.2.3.4:80` or `[::1]:80`.
pub const Address.format := fn(address: *Address, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    switch address.host.family() {
        case .v4: {
            out.write(f"{address.host}:{address.port}")!;
        };
        case .v6: {
            out.write(f"[{address.host}]:{address.port}")!;
        };
    }
};

/// Reads four octets that are all of `bytes`, which start at byte `start` of the text an error counts from.
const octets_parse := fn(bytes: Slice(*u8), start: u64) -> Result(u8[4], convert.ParseError) {
    let mut octets: u8[4] = .{};
    let mut octet_index: u64 = 0;
    let mut digit_count: u64 = 0;
    let mut value: u32 = 0;

    for offset in 0 .. bytes.count {
        let byte: u8 = bytes[offset];
        if byte == '.' {
            if digit_count == 0 or octet_index == 3 {
                return .error(.invalid(start + offset));
            }
            octets[octet_index] = convert.exact(u8, value);
            octet_index += 1;
            digit_count = 0;
            value = 0;
            continue;
        }

        let has_leading_zero := digit_count == 1 and value == 0;
        if byte < '0' or byte > '9' or has_leading_zero {
            return .error(.invalid(start + offset));
        }
        value = value * 10 + (byte - '0');
        digit_count += 1;
        if value > u8.maximum {
            return .error(.overflow);
        }
    }

    if digit_count == 0 or octet_index != 3 {
        return .error(.invalid(start + bytes.count));
    }
    octets[3] = convert.exact(u8, value);
    return octets;
};

/// Reads the eight groups of an IPv6 address, one run of zeros left out as `::`, the last two as four octets or not.
const groups_parse := fn(bytes: Slice(*u8)) -> Result(u8[16], convert.ParseError) {
    let mut groups: u16[8] = .{};
    let mut group_count: u64 = 0;
    let mut gap: ?u64 = .none;
    let mut offset: u64 = 0;

    if bytes.count >= 2 and bytes[0] == ':' and bytes[1] == ':' {
        gap = 0;
        offset = 2;
    }

    while offset < bytes.count limit iterations bytes.count {
        let first := offset;
        let mut value: u32 = 0;
        while offset < bytes.count limit iterations bytes.count {
            let .some(digit) := hex_digit(bytes[offset]) else {
                break;
            };
            if offset - first == 4 {
                return .error(.invalid(offset));
            }
            value = value * 16 + digit;
            offset += 1;
        }
        if offset == first or group_count == groups.count {
            return .error(.invalid(first));
        }

        if offset < bytes.count and bytes[offset] == '.' {
            if group_count > 6 {
                return .error(.invalid(first));
            }
            let octets := octets_parse(bytes[first..], first)!;
            groups[group_count] = (u16.(octets[0]) << 8) | octets[1];
            groups[group_count + 1] = (u16.(octets[2]) << 8) | octets[3];
            group_count += 2;
            break;
        }

        groups[group_count] = convert.exact(u16, value);
        group_count += 1;
        if offset == bytes.count {
            break;
        }
        if bytes[offset] != ':' or offset + 1 == bytes.count {
            return .error(.invalid(offset));
        }
        offset += 1;
        if bytes[offset] == ':' {
            if gap is .some(_) {
                return .error(.invalid(offset));
            }
            gap = group_count;
            offset += 1;
        }
    }

    // A gap stands for at least one group, and without one all eight are written.
    let is_whole := group_count == groups.count;
    if is_whole == (gap is .some(_)) {
        return .error(.invalid(bytes.count));
    }

    let mut address: u8[16] = .{};
    let gap_start := gap.or(group_count);
    for index in 0 .. group_count {
        let place := if index < gap_start { index } else { index + groups.count - group_count };
        address[place * 2] = convert.truncate(u8, groups[index] >> 8);
        address[place * 2 + 1] = convert.truncate(u8, groups[index]);
    }
    return address;
};

const groups_format := fn(bytes: *u8[16], out: *mut io.Writer) -> Result(void, error.Error) {
    let mut groups: u16[8] = .{};
    for index in 0 .. groups.count {
        groups[index] = (u16.(bytes[index * 2]) << 8) | bytes[index * 2 + 1];
    }

    // The first longest run of zeros, left out as `::` when it holds more than one group.
    let mut gap_start: u64 = 0;
    let mut gap_count: u64 = 0;
    let mut run_count: u64 = 0;
    for index in 0 .. groups.count {
        run_count = if groups[index] == 0 { run_count + 1 } else { 0 };
        if run_count > gap_count and run_count > 1 {
            gap_start = index + 1 - run_count;
            gap_count = run_count;
        }
    }

    for index in 0 .. groups.count {
        if index >= gap_start and index < gap_start + gap_count {
            if index == gap_start {
                out.write("::")!;
            }
            continue;
        }
        if index != 0 and index != gap_start + gap_count {
            out.write(":")!;
        }
        out.write(f"{groups[index]:x}")!;
    }
};

const hex_digit := fn(byte: u8) -> ?u8 {
    return switch byte {
        case '0' ..= '9': { byte - '0' };
        case 'a' ..= 'f': { byte - 'a' + 10 };
        case 'A' ..= 'F': { byte - 'A' + 10 };
        case _: { .none };
    };
};

// What is listed.

/// What a stream does, an index into `STREAM_STATES`.
const State := enum u8 {
    /// Until `Stream.connected` says otherwise.
    connecting;
    open;
    /// This end sends nothing more.
    send_closed;
    /// The peer ended the stream.
    closed;
    reset;
    failed;
};
const STREAM_STATES: String[6] = .{ "connecting", "open", "send closed", "closed by peer", "reset by peer", "failed" };

// The numbers of a socket, first those a listener has too. The last ones are the system's and read when somebody walks
// the list, so a crash report shows them as unknown.
/// `context.clock.elapsed()` when something last went through, or it was opened.
const LAST_USED: u64 = 0;
const IDLE: u64 = 1;

const SENT: u64 = 2;
const SENT_MESSAGES: u64 = 3;
/// Calls the system had no room for.
const SEND_BLOCKED: u64 = 4;
const RECEIVED: u64 = 5;
const RECEIVED_MESSAGES: u64 = 6;
/// Calls that found nothing.
const RECEIVE_BLOCKED: u64 = 7;
const UNREAD: u64 = 8;
const RECEIVE_QUEUE: u64 = 9;
const UNACKNOWLEDGED: u64 = 10;
const SEND_QUEUE: u64 = 11;
const DROPPED: u64 = 12;
const ROUND_TRIP: u64 = 13;
const RETRANSMITTED: u64 = 14;
const SOCKET_NUMBERS: live.Number[15] = .{
    .{ name = "last used at", unit = .nanoseconds },
    .{ name = "idle", unit = .nanoseconds, is_sampled = true },
    .{ name = "sent", unit = .bytes },
    .{ name = "sent messages" },
    .{ name = "sends blocked" },
    .{ name = "received", unit = .bytes },
    .{ name = "received messages" },
    .{ name = "receives blocked" },
    .{ name = "unread", unit = .bytes, is_sampled = true },
    .{ name = "receive queue", unit = .bytes, is_sampled = true },
    .{ name = "unacknowledged", unit = .bytes, is_sampled = true },
    .{ name = "send queue", unit = .bytes, is_sampled = true },
    .{ name = "dropped", is_sampled = true },
    .{ name = "round trip", unit = .nanoseconds, is_sampled = true },
    .{ name = "retransmitted", is_sampled = true },
};
const STREAM: live.Kind = .{
    name = "stream",
    numbers = SOCKET_NUMBERS[..],
    states = STREAM_STATES[..],
    sample = socket_sample,
};
const DATAGRAM: live.Kind = .{
    name = "datagram",
    numbers = SOCKET_NUMBERS[..],
    states = .{ "bound" },
    sample = socket_sample,
};

const ACCEPTED: u64 = 2;
/// Calls that found nobody waiting.
const ACCEPT_BLOCKED: u64 = 3;
const ACCEPT_WAITING: u64 = 4;
const LISTENER: live.Kind = .{
    name = "listener",
    numbers = .{
        .{ name = "last used at", unit = .nanoseconds },
        .{ name = "idle", unit = .nanoseconds, is_sampled = true },
        .{ name = "accepted" },
        .{ name = "accepts blocked" },
        .{ name = "waiting to be accepted", is_sampled = true },
    },
    states = .{ "listening", "out of sockets", "out of memory" },
    sample = listener_sample,
};
const LISTENER_LISTENING: u64 = 0;
const LISTENER_EXHAUSTED: u64 = 1;
const LISTENER_OUT_OF_MEMORY: u64 = 2;

const WATCHER_IDLE: u64 = 0;
const WATCHER_WAITING: u64 = 1;
const WAITS: u64 = 0;
/// Waits that ended with nothing ready.
const WAITS_EMPTY: u64 = 1;
const EVENTS: u64 = 2;
/// Stored and not sampled: asking a watcher takes its lock, and a walk samples while it holds the registry's.
const WATCHED: u64 = 3;
const WATCHER: live.Kind = .{
    name = "watcher",
    numbers = .{ .{ name = "waits" }, .{ name = "empty waits" }, .{ name = "events" }, .{ name = "watched" } },
    states = .{ "idle", "waiting" },
};

const LOOKUP_ASKING: u64 = 0;
const LOOKUP_FOUND: u64 = 1;
const LOOKUP_FAILED: u64 = 2;
const LOOKUP: live.Kind = .{ name = "lookup", states = .{ "asking", "found", "failed" } };

const nanoseconds_of := fn(duration: time.Duration) -> u64 {
    return convert.saturate(u64, duration.nanoseconds());
};

/// A socket as the one number a walk hands back, its family in the last bit.
const key_of := fn(socket: Socket) -> u64 {
    return (socket.handle << 1) | (if socket.family == .v6 { 1 } else { 0 });
};

const condition_of_key := fn(key: u64) -> Condition {
    let family: Family = if (key & 1) != 0 { .v6 } else { .v4 };
    return context.network.condition(.{ handle = key >> 1, family });
};

/// Puts in what the system said, and lists the number as unknown where it said nothing.
const reading_set := fn(reading: *mut live.Reading, value: ?u64, capacity: ?u64 = .none) {
    reading.capacity = capacity.or(reading.capacity);
    let .some(known) := value else {
        reading.is_known = false;
        return;
    };
    reading.value = known;
    reading.peak = math.max(reading.peak, known);
};

const idle_set := fn(readings: Slice(*mut live.Reading)) {
    let now := nanoseconds_of(context.clock.elapsed());
    reading_set(&mut readings[IDLE], .some(now - math.min(now, readings[LAST_USED].value)));
};

const socket_sample := fn(key: u64, readings: Slice(*mut live.Reading)) {
    let found := condition_of_key(key);
    idle_set(readings);
    reading_set(&mut readings[UNREAD], found.unread_bytes);
    reading_set(&mut readings[RECEIVE_QUEUE], found.receive_queued_bytes, found.receive_buffer_bytes);
    reading_set(&mut readings[UNACKNOWLEDGED], found.unacknowledged_bytes);
    reading_set(&mut readings[SEND_QUEUE], found.send_queued_bytes, found.send_buffer_bytes);
    reading_set(&mut readings[DROPPED], found.dropped);
    reading_set(&mut readings[ROUND_TRIP], found.round_trip.map(nanoseconds_of));
    reading_set(&mut readings[RETRANSMITTED], found.retransmitted);
};

const listener_sample := fn(key: u64, readings: Slice(*mut live.Reading)) {
    let found := condition_of_key(key);
    idle_set(readings);
    reading_set(&mut readings[ACCEPT_WAITING], found.accept_waiting, found.accept_waiting_max);
};

/// Lists one more object. `label` is the caller's name for it and may be empty, `subject` its addresses or host.
const object_open := fn(
    kind: *live.Kind,
    label: String,
    subject: String,
    site: meta.Location,
    socket: ?Socket = .none,
) -> live.Object {
    let name := if label == "" { subject } else { f"{label} {subject}" };
    let object := context.live.open(kind, name, site, socket.map(key_of).or(0));
    if socket is .some(_) {
        used_now(object);
    }
    log.count("net.opened", 1);
    log.debug("network object opened", .{ kind = kind.name, name, file = site.file, line = site.line });
    return object;
};

const used_now := fn(object: live.Object) {
    context.live.set(object, LAST_USED, nanoseconds_of(context.clock.elapsed()));
};

/// Passes an opening call's result on, and counts and logs its failure, which leaves no object to hold it.
const opened_checked := fn(
    operation: Operation,
    label: String,
    subject: String,
    site: meta.Location,
    result: Result($T, Error),
) -> Result(T, Error) {
    if let .error(failure) := result {
        log.count("net.open_errors", 1);
        log.warn(
            "network open failed",
            .{ operation, name = label, subject, reason = failure, file = site.file, line = site.line },
        );
    }
    return result;
};

/// Passes a call's result on, and keeps, counts and logs its failure.
const checked := fn(
    object: live.Object,
    operation: Operation,
    subject: Socket,
    result: Result($T, Error),
) -> Result(T, Error) {
    if let .error(failure) := result {
        failure_note(object, operation, failure);
        let local := context.network.address(subject).value();
        log.warn("network call failed", .{ operation, socket = subject.handle, local, reason = failure });
    }
    return result;
};

/// `checked`, which also moves the stream's state. The end of a stream is ordinary and no failure, only detail.
const Stream.checked := fn(stream: *Stream, operation: Operation, result: Result($T, Error)) -> Result(T, Error) {
    if let .error(failure) := result {
        if operation == .connect {
            stream.state_set(.failed);
        } else if failure == .reset {
            stream.state_set(.reset);
        } else if failure == .closed {
            // A system tells of a reset once, and calls the stream ended from then on.
            if not stream.is_reset() {
                stream.state_set(.closed);
            }
            if operation == .receive {
                log.debug("network peer closed", .{ socket = stream.socket.handle, peer = stream.peer });
                return result;
            }
        }
    }
    return checked(stream.object, operation, stream.socket, result);
};

const Stream.is_reset := fn(stream: *Stream) -> b8 {
    return switch context.live.read(stream.object) {
        case .some(resource): { resource.state == meta.enum_value(State.reset) };
        case .none: { false };
    };
};

const Stream.state_set := fn(stream: *Stream, state: State) {
    context.live.state_set(stream.object, meta.enum_value(state));
};

const failure_note := fn(object: live.Object, operation: Operation, failure: Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    context.live.failed(object, f"{operation}: {failure}");
    log.count("net.errors", 1);
};

/// Counts what left, `.none` being a call the host had no room for.
const sent_count := fn(object: live.Object, bytes: ?u64) {
    let .some(count) := bytes else {
        context.live.add(object, SEND_BLOCKED, 1);
        log.count("net.send_blocked", 1);
        return;
    };
    context.live.add(object, SENT, count);
    context.live.add(object, SENT_MESSAGES, 1);
    used_now(object);
    log.count("net.sent_bytes", count);
    log.count("net.sent_messages", 1);
};

/// Counts what arrived, `.none` being a call that found nothing.
const received_count := fn(object: live.Object, bytes: ?u64) {
    let .some(count) := bytes else {
        context.live.add(object, RECEIVE_BLOCKED, 1);
        log.count("net.receive_blocked", 1);
        return;
    };
    context.live.add(object, RECEIVED, count);
    context.live.add(object, RECEIVED_MESSAGES, 1);
    used_now(object);
    log.count("net.received_bytes", count);
    log.count("net.received_messages", 1);
};

/// Where `socket` is bound, for its name.
const local_text := fn(socket: Socket) -> String {
    return switch context.network.address(socket) {
        case .value(local): { f"{local}" };
        case .error(_): { "?" };
    };
};

/// What the system says of a socket at one moment, each `.none` where it does not say or it has no meaning.
pub const Condition := struct {
    /// Arrived and not yet received: a stream's whole queue, on Linux a datagram socket's next datagram.
    unread_bytes: ?u64 = .none;
    /// What the receive queue takes of its buffer, the system's own bookkeeping included.
    receive_queued_bytes: ?u64 = .none;
    /// Taken from `send` and not yet acknowledged by the peer. Windows leaves out what it has not sent yet.
    unacknowledged_bytes: ?u64 = .none;
    receive_buffer_bytes: ?u64 = .none;
    /// What the send queue takes of its buffer, counted the same way.
    send_queued_bytes: ?u64 = .none;
    send_buffer_bytes: ?u64 = .none;
    /// Datagrams the system threw away, as for a full receive buffer.
    dropped: ?u64 = .none;
    /// Connections waiting to be accepted, and how many may.
    accept_waiting: ?u64 = .none;
    accept_waiting_max: ?u64 = .none;
    round_trip: ?time.Duration = .none;
    /// Segments sent again.
    retransmitted: ?u64 = .none;
};

/// Asks the system about any socket, one whose owner is elsewhere included.
pub const condition := fn(socket: Socket) -> Condition {
    return context.network.condition(socket);
};

pub const Backend := enum {
    io_uring;
    epoll;
    wsa_poll;
    simulated;
};

pub const WatcherCondition := struct {
    backend: Backend;
    watched: u64;
    capacity: u64;
};

// Sockets.

/// One socket as the network behind `context.network` names it. A type of its own, so a number never passes for one.
@niche(0)
pub const Socket := struct {
    handle: u64;
    /// A v6 socket opened on every interface serves v4 peers too.
    family: Family;
};

pub const BindOptions := struct {
    /// What the list and the log call it, before its addresses.
    name: String = "";
    /// `.none` is every interface, in both families where the host allows it.
    host: ?Host = .none;
    /// 0 lets the host pick one, which `address` tells.
    port: u16 = 0;
};

pub const ListenOptions := struct {
    /// What the list and the log call it, before its addresses.
    name: String = "";
    /// `.none` is every interface, in both families where the host allows it.
    host: ?Host = .none;
    /// 0 lets the host pick one, which `address` tells.
    port: u16 = 0;
    backlog: u32 = BACKLOG_DEFAULT;
};

pub const ConnectOptions := struct {
    /// What the list and the log call it, before its addresses.
    name: String = "";
    /// The local address to connect from. A machine has some 28000 ports per source and destination, so a load
    /// generator past that connects from several.
    from: ?Host = .none;
    /// The two sizes below narrow the receiving side before the handshake, which is how a test plays a slow reader.
    receive_buffer_bytes: ?u32 = .none;
    segment_bytes: ?u32 = .none;
};

/// A bound stream socket that takes connections.
pub const Listener := struct {
    socket: Socket;
    /// Its place in `context.live`.
    object: live.Object;
};

pub const Listener.open := fn(options: ListenOptions, site: meta.Location = meta.caller()) -> Result(Listener, Error) {
    @trace("net.listen") {
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        let wanted := bind_text(options.host, options.port);
        let socket := opened_checked(.listen, options.name, wanted, site, context.network.listen(options))!;
        let local := local_text(socket);
        let object := object_open(&LISTENER, options.name, local, site, .some(socket));
        context.live.capacity_set(object, ACCEPT_WAITING, options.backlog);
        log.info("network listening", .{ name = options.name, local });
        return .{ socket, object };
    }
};

#resource.Release
pub const Listener.close := fn(listener: *mut Listener, site: meta.Location = meta.caller()) {
    socket_close(listener.socket, listener.object, site);
};

/// Takes the next waiting connection and says who it is, `.none` when nobody waits. The stream is listed under `name`.
///
/// With `.exhausted` and `.out_of_memory` the connection goes on waiting, so the listener stays ready and a loop over a
/// wait would spin: `unwatch` it until a socket has closed, or for a while. Only the first such failure in a row is a
/// warning.
pub const Listener.accept := fn(
    listener: *Listener,
    name: String = "",
    site: meta.Location = meta.caller(),
) -> Result(?(Stream, Address), Error) {
    @trace("net.accept") {
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        let accepted := context.network.accept(listener.socket);
        if let .error(failure) := accepted and (failure == .exhausted or failure == .out_of_memory) {
            listener.shortage_note(failure);
            return .error(failure);
        }
        context.live.state_set(listener.object, LISTENER_LISTENING);
        let .some((socket, peer)) := checked(listener.object, .accept, listener.socket, accepted)! else {
            context.live.add(listener.object, ACCEPT_BLOCKED, 1);
            return .none;
        };
        context.live.add(listener.object, ACCEPTED, 1);
        used_now(listener.object);
        let object := object_open(&STREAM, name, f"{local_text(socket)} to {peer}", site, .some(socket));
        let stream: Stream = .{ socket, object, peer };
        stream.state_set(.open);
        return (stream, peer);
    }
};

/// Notes that the system had no socket or no memory for a connection.
const Listener.shortage_note := fn(listener: *Listener, reason: Error) {
    let was_short := switch context.live.read(listener.object) {
        case .some(listed): { listed.state != LISTENER_LISTENING };
        case .none: { false };
    };
    let state := if reason == .exhausted { LISTENER_EXHAUSTED } else { LISTENER_OUT_OF_MEMORY };
    context.live.state_set(listener.object, state);
    failure_note(listener.object, .accept, reason);
    if was_short {
        log.debug("network accept still has no room for a connection", .{ socket = listener.socket.handle, reason });
    } else {
        log.warn("network accept has no room for a connection", .{ socket = listener.socket.handle, reason });
    }
};

pub const Listener.address := fn(listener: *Listener) -> Result(Address, Error) {
    return checked(listener.object, .configure, listener.socket, context.network.address(listener.socket));
};

const socket_close := fn(socket: Socket, object: live.Object, site: meta.Location) {
    @trace("net.close") {
        if let .some(resource) := context.live.read(object) {
            log.debug("network socket closed", .{ resource });
        }
        // One closed before is left alone: the system may have given its handle to another socket since.
        if context.live.close(object, site) {
            context.network.close(socket);
        }
    }
};

/// The address a socket is asked to bind.
const bind_text := fn(host: ?Host, port: u16) -> String {
    return switch host {
        case .some(named): { f"{Address.{ host = named, port }}" };
        case .none: { f"*:{port}" };
    };
};

/// One end of a connection.
pub const Stream := struct {
    socket: Socket;
    /// Its place in `context.live`.
    object: live.Object;
    peer: Address;
};

/// Starts connecting and returns at once. `connected` tells when it is done, and a `wait` for `writable` ends then.
pub const Stream.connect := fn(
    address: Address,
    options: ConnectOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Stream, Error) {
    @trace("net.connect") {
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        let begun := context.network.connect(address, options);
        let socket := opened_checked(.connect, options.name, f"to {address}", site, begun)!;
        let subject := f"{local_text(socket)} to {address}";
        let object := object_open(&STREAM, options.name, subject, site, .some(socket));
        return .{ socket, object, peer = address };
    }
};

#resource.Release
pub const Stream.close := fn(stream: *mut Stream, site: meta.Location = meta.caller()) {
    socket_close(stream.socket, stream.object, site);
};

/// Whether `connect` is through, `false` while it is under way. A connection that failed is its error.
pub const Stream.connected := fn(stream: *Stream) -> Result(b8, Error) {
    let mut watches: Watch[1] = .{ .{ socket = stream.socket, interest = .{ writable = true } } };
    let waited := context.network.wait(watches[..], time.milliseconds(0));
    stream.checked(.wait, waited)!;
    let ready := watches[0].ready;
    if not (ready.writable or ready.closed) {
        return false;
    }
    stream.checked(.connect, context.network.pending_error(stream.socket))!;
    stream.state_set(.open);
    return true;
};

/// Sends what the host takes of `bytes` and returns how much that was, `.none` when it has no room now. The rest is the
/// caller's to send again.
pub const Stream.send := fn(stream: *Stream, bytes: Slice(*u8)) -> Result(?u64, Error) {
    @trace("net.send") {
        let sent := context.network.send(stream.socket, bytes);
        let count := stream.checked(.send, sent)!;
        sent_count(stream.object, count);
        return count;
    }
};

pub const Stream.send := fn(stream: *Stream, content: String) -> Result(?u64, Error) {
    return stream.send(content.bytes());
};

/// Reads what has arrived into `into` and returns how much that was, never 0, `.none` when nothing has. The end of the
/// stream is `.error(.closed)`, so no caller takes it for a quiet moment.
pub const Stream.receive := fn(stream: *Stream, into: Slice(*mut u8)) -> Result(?u64, Error)
requires into.count > 0
{
    @trace("net.receive") {
        let received := context.network.receive(stream.socket, into);
        let count := stream.checked(.receive, received)!;
        received_count(stream.object, count);
        return count;
    }
};

/// Says this end sends nothing more, and keeps receiving. The peer reads the end of the stream.
pub const Stream.close_send := fn(stream: *Stream) {
    context.network.close_send(stream.socket);
    stream.state_set(.send_closed);
};

/// Sends small writes at once instead of gathering them, Nagle's algorithm off.
pub const Stream.set_no_delay := fn(stream: *Stream, is_on: b8) -> Result(void, Error) {
    return stream.checked(.configure, context.network.set_no_delay(stream.socket, is_on));
};

pub const Stream.address := fn(stream: *Stream) -> Result(Address, Error) {
    return stream.checked(.configure, context.network.address(stream.socket));
};

/// A bound datagram socket.
pub const Datagram := struct {
    socket: Socket;
    /// Its place in `context.live`.
    object: live.Object;
};

pub const Datagram.open := fn(options: BindOptions, site: meta.Location = meta.caller()) -> Result(Datagram, Error) {
    @trace("net.bind") {
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        let wanted := bind_text(options.host, options.port);
        let socket := opened_checked(.bind, options.name, wanted, site, context.network.bind(options))!;
        let object := object_open(&DATAGRAM, options.name, local_text(socket), site, .some(socket));
        return .{ socket, object };
    }
};

#resource.Release
pub const Datagram.close := fn(datagram: *mut Datagram, site: meta.Location = meta.caller()) {
    socket_close(datagram.socket, datagram.object, site);
};

/// Hands the host one whole datagram, `false` when it has no room now. Whether it arrives is the network's business.
pub const Datagram.send := fn(datagram: *Datagram, to: Address, bytes: Slice(*u8)) -> Result(b8, Error) {
    @trace("net.send") {
        let sent := context.network.send_to(datagram.socket, to, bytes);
        let is_sent := checked(datagram.object, .send, datagram.socket, sent)!;
        sent_count(datagram.object, if is_sent { .some(bytes.count) } else { .none });
        return is_sent;
    }
};

/// Takes the next datagram and says how long it is and who sent it, `.none` when none waits. What does not fit into
/// `into` is lost.
pub const Datagram.receive := fn(datagram: *Datagram, into: Slice(*mut u8)) -> Result(?(u64, Address), Error) {
    @trace("net.receive") {
        let received := context.network.receive_from(datagram.socket, into);
        let taken := checked(datagram.object, .receive, datagram.socket, received)!;
        received_count(datagram.object, taken.map(fn(datagram_taken) datagram_taken.0));
        return taken;
    }
};

pub const Datagram.address := fn(datagram: *Datagram) -> Result(Address, Error) {
    return checked(datagram.object, .configure, datagram.socket, context.network.address(datagram.socket));
};

/// Lets this process hold `wanted` sockets as far as the host allows, and returns how many it may, at most `wanted`.
pub const socket_limit_raise := fn(wanted: u64, site: meta.Location = meta.caller()) -> Result(u64, Error) {
    let granted := opened_checked(.configure, "", "socket limit", site, context.network.socket_limit_raise(wanted))!;
    if granted < wanted {
        log.warn("the system allows fewer sockets than wanted", .{ granted, wanted });
    }
    log.gauge("net.socket_limit", granted);
    return granted;
};

// Waiting.

pub const Interest := struct {
    readable: b1 = false;
    writable: b1 = false;
};

pub const Ready := struct {
    readable: b1 = false;
    writable: b1 = false;
    /// The connection ended or broke. Apart from `readable`, which a stream at its end is forever.
    closed: b1 = false;
};

pub const Watch := struct {
    socket: Socket;
    interest: Interest;
    /// Written by every wait.
    ready: Ready = .{};
};

/// Sleeps until a socket of `watches` is ready or `timeout` passes, `.none` being no timeout, and returns how many are.
/// 0 is the timeout, or a signal that ended the wait early. Over no sockets it sleeps the timeout.
pub const wait := fn(watches: Slice(*mut Watch), timeout: ?time.Duration) -> Result(u64, Error) {
    @trace("net.wait") {
        let waited := context.network.wait(watches, timeout);
        if let .error(failure) := waited {
            log.count("net.errors", 1);
            log.warn("network wait failed", .{ sockets = watches.count, reason = failure });
        }
        return waited;
    }
};

pub const Event := struct {
    /// The key the socket was watched under.
    key: u64;
    ready: Ready;
};

/// A set of sockets the host keeps, whose wait costs what is ready and not what is in it. A socket read only in part is
/// reported again. Only one thread may wait at a time, asserted wherever a second would lose events. Another may watch
/// and unwatch meanwhile, and what it watched counts at once: where the system reads the set only when a wait begins,
/// that wait ends early with 0.
pub const Watcher := struct {
    state: meta.Any;
    /// Its place in `context.live`.
    object: live.Object;
};

/// Opens a watcher of at most `capacity` sockets, listed under `name` with what the host waits through.
pub const Watcher.open := fn(
    capacity: u32,
    name: String = "",
    site: meta.Location = meta.caller(),
) -> Result(Watcher, Error)
requires capacity > 0
{
    @trace("net.watcher_open") {
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        let state := opened_checked(.watch, name, "watcher", site, context.network.watcher_open(capacity))!;
        let backend := context.network.watcher_condition(state).backend;
        let object := object_open(&WATCHER, name, f"over {backend}", site);
        context.live.capacity_set(object, WATCHED, capacity);
        return .{ state, object };
    }
};

/// Leaves the watched sockets open.
#resource.Release
pub const Watcher.close := fn(watcher: *mut Watcher, site: meta.Location = meta.caller()) {
    if context.live.close(watcher.object, site) {
        context.network.watcher_close(watcher.state);
    }
};

/// Watches `socket` under `key`, replacing what it was watched for. An empty `interest` stops watching it, since a host
/// reports a closed socket whatever was asked. Fails with `.full` past the capacity. A failure leaves the set as it
/// was: a new socket is not watched, and one already in it keeps its key and interest.
pub const Watcher.watch := fn(watcher: *Watcher, socket: Socket, key: u64, interest: Interest) -> Result(void, Error) {
    if not (interest.readable or interest.writable) {
        watcher.unwatch(socket);
        return .value(.{});
    }
    let watched := context.network.watcher_watch(watcher.state, socket, key, interest);
    watcher.count_watched();
    return checked(watcher.object, .watch, socket, watched);
};

/// Stops watching `socket`, one that is not watched included. Comes before the socket's `close`: a new socket may take
/// the closed one's handle and would then never be reported.
pub const Watcher.unwatch := fn(watcher: *Watcher, socket: Socket) {
    context.network.watcher_unwatch(watcher.state, socket);
    watcher.count_watched();
};

const Watcher.count_watched := fn(watcher: *Watcher) {
    context.live.set(watcher.object, WATCHED, context.network.watcher_condition(watcher.state).watched);
};

/// Sleeps until a watched socket is ready or `timeout` passes, `.none` being no timeout, and returns how many `events`
/// it wrote. 0 is the timeout, or a wait that ended early. More than fit are reported by the next wait. One thread at a
/// time.
pub const Watcher.wait := fn(
    watcher: *Watcher,
    events: Slice(*mut Event),
    timeout: ?time.Duration,
) -> Result(u64, Error)
requires events.count > 0
{
    @trace("net.wait") {
        context.live.add(watcher.object, WAITS, 1);
        context.live.state_set(watcher.object, WATCHER_WAITING);
        let waited := context.network.watcher_wait(watcher.state, events, timeout);
        context.live.state_set(watcher.object, WATCHER_IDLE);
        let count := switch waited {
            case .value(written): { written };
            case .error(failure): {
                failure_note(watcher.object, .wait, failure);
                log.warn("network watcher wait failed", .{ reason = failure });
                return .error(failure);
            };
        };
        context.live.add(watcher.object, if count == 0 { WAITS_EMPTY } else { EVENTS }, math.max(count, 1));
        log.histogram("net.wait_events", count);
        return count;
    }
};

// Lookups.

/// A name on its way to an address, which never blocks its caller.
pub const Lookup := struct {
    port: u16;
    state: union {
        known: Host;
        asked: struct {
            request: meta.Any;
            /// Its place in `context.live`, under the name asked for.
            object: live.Object;
            started: time.Duration;
        };
    };
};

/// Starts looking `name` up. The address will hold `port`. `family` picks one when a name has both, `.none` taking the
/// host's first. An address written out, `127.0.0.1` or `::1`, asks nobody.
pub const Lookup.start := fn(
    name: String,
    port: u16,
    family: ?Family = .none,
    site: meta.Location = meta.caller(),
) -> Result(Lookup, Error) {
    @trace("net.look_up") {
        if let .some(host) := opened_checked(.look_up, "", name, site, host_written(name, family))! {
            return .{ port, state = .known(host) };
        }
        let asked := context.network.lookup_start(name, family);
        let request := opened_checked(.look_up, "", name, site, asked)!;
        let object := object_open(&LOOKUP, "", name, site);
        return .{ port, state = .asked(.{ request, object, started = context.clock.elapsed() }) };
    }
};

/// The host `name` writes out, `.none` when it is a name to ask for.
const host_written := fn(name: String, family: ?Family) -> Result(?Host, Error) {
    let bytes := name.bytes();
    let has_zero := bytes |> iter.any(fn(byte) byte == 0);
    if bytes.count == 0 or bytes.count > NAME_BYTES_MAX or has_zero {
        return .error(.name_invalid);
    }
    let .value(host) := Host.parse(name) else {
        return .none;
    };
    if host.family() != family.or(host.family()) {
        return .error(.unresolved);
    }
    return host;
};

/// The system's first address once there is one, `.none` until then. Each later call answers the same.
pub const Lookup.poll := fn(lookup: *Lookup) -> Result(?Address, Error) {
    let mut first := meta.unwritten(Address[1]);
    let count := lookup.poll_all(first[..])!;
    return .value(if count is .some(_) { .some(first[0]) } else { .none });
};

/// As `poll`, but writes every address into `found` as far as it reaches, the best first in the system's judgement, and
/// returns how many. A peer that does not answer on one may on the next.
pub const Lookup.poll_all := fn(lookup: *Lookup, found: Slice(*mut Address)) -> Result(?u64, Error)
requires found.count > 0
{
    let asked := switch lookup.state {
        case .known(host): {
            found[0] = .{ host, port = lookup.port };
            return .some(1);
        };
        case .asked(asked): { asked };
    };
    // Only what the system wrote is read, so the array is not made zero first.
    let mut hosts := meta.unwritten(Host[LOOKUP_HOSTS_MAX]);
    let answer := context.network.lookup_poll(asked.request, hosts[..]);
    if answer == .value(.none) {
        return .none;
    }
    let best := hosts[0];
    lookup_note(asked.object, asked.started, answer.map(fn[best](_) best));
    let .some(host_count) := answer! else {
        return .none;
    };
    let count := math.min(host_count, found.count);
    for index in 0 .. count {
        found[index] = .{ host = hosts[index], port = lookup.port };
    }
    return .some(count);
};

/// Notes an answer the first time it is read.
const lookup_note := fn(object: live.Object, started: time.Duration, answer: Result(Host, Error)) {
    let .some(resource) := context.live.read(object) else {
        return;
    };
    if resource.state != LOOKUP_ASKING {
        return;
    }
    let taken := context.clock.elapsed() - started;
    log.histogram("net.look_up_seconds", taken.seconds());
    switch answer {
        case .value(host): {
            context.live.state_set(object, LOOKUP_FOUND);
            log.debug("network name found", .{ name = resource.name(), host, taken });
        };
        case .error(failure): {
            context.live.state_set(object, LOOKUP_FAILED);
            failure_note(object, .look_up, failure);
            log.warn("network lookup failed", .{ name = resource.name(), reason = failure, taken });
        };
    }
};

/// Lets a lookup go, one still under way included, without waiting for it.
#resource.Release
pub const Lookup.close := fn(lookup: *mut Lookup, site: meta.Location = meta.caller()) {
    switch lookup.state {
        case .known(_): {};
        case .asked(asked): {
            if context.live.close(asked.object, site) {
                context.network.lookup_close(asked.request);
            }
        };
    }
};

// Faults.

/// What a simulated network does wrong. `std/sim` draws them by weight from the run's seed, R-264, and stops them
/// before a run ends. A partition lasts until it heals, and every other strikes one call.
pub const Fault := enum {
    /// A datagram is taken and never arrives.
    lost;
    /// A datagram arrives twice.
    duplicated;
    /// Bytes, a datagram or a connection arrive later, by a drawn time of the simulated clock.
    delayed;
    /// A datagram arrives after ones sent later.
    reordered;
    /// One bit of a datagram arrives turned over.
    corrupted;
    /// Nothing passes between two sets of hosts, both ways or one.
    partitioned;
    /// The connection breaks at both ends and stays broken.
    reset;
    /// `connect` finds nobody.
    refused;
    /// There is no route to the address.
    unreachable;
    /// `send` takes only the first bytes, never none.
    short_send;
    /// `receive` gives only the first bytes, never none.
    short_receive;
    /// The host says it has no room, nothing arrived or nobody waits, though it is not so.
    blocked;
    /// `accept` fails with a connection waiting, as at the process's limit of sockets, and the next one gets it.
    accept_failed;
    wait_failed;
    /// A wait ends early with nothing ready, as when a signal comes.
    wait_interrupted;
    /// The name does not resolve.
    unresolved;
};

/// Whether `fault` can strike a call of `operation`, on a datagram socket or on a stream or listener.
pub const Fault.strikes := fn(fault: Fault, operation: Operation, is_datagram: b8) -> b8 {
    let is_send := operation == .send;
    let is_transfer := is_send or operation == .receive;
    return switch fault {
        case .lost, .corrupted: { is_datagram and is_transfer };
        case .duplicated, .reordered: { is_datagram and is_send };
        case .delayed, .partitioned: { is_send or operation == .connect };
        case .reset: { is_transfer and not is_datagram };
        case .refused: { operation == .connect };
        case .unreachable: { operation == .connect or (is_datagram and is_send) };
        case .short_send: { is_send and not is_datagram };
        case .short_receive: { operation == .receive and not is_datagram };
        case .blocked: { is_transfer or operation == .accept };
        case .accept_failed: { operation == .accept };
        case .wait_failed, .wait_interrupted: { operation == .wait };
        case .unresolved: { operation == .look_up };
    };
};

// The effect table.

/// What `context.network` points at, R-224: one function per operation above, the system's own as the defaults, so
/// `Network.{}` is the real network. A simulated one replaces them and keeps its sockets behind `state`, and one that
/// injects faults forwards to `inner`. A `Socket`, a watcher's state and a lookup's request mean something only to the
/// table that made them.
@synchronizes
pub const Network := struct {
    inner: ?*mut Network = .none;
    state: ?meta.Any = .none;
    /// The system's own count of the names it is being asked for, made by the first lookup.
    resolver: atomic.Atomic(?*system.Resolver) = .{};

    listen: fn(network: *mut Network, options: ListenOptions) -> Result(Socket, Error) = system.listen;
    bind: fn(network: *mut Network, options: BindOptions) -> Result(Socket, Error) = system.bind;
    connect: fn(network: *mut Network, address: Address, options: ConnectOptions) -> Result(Socket, Error) =
        system.connect;
    accept: fn(network: *mut Network, listener: Socket) -> Result(?(Socket, Address), Error) = system.accept;
    close: fn(network: *mut Network, socket: Socket) = system.close;
    close_send: fn(network: *mut Network, socket: Socket) = system.close_send;

    send: fn(network: *mut Network, socket: Socket, bytes: Slice(*u8)) -> Result(?u64, Error) = system.send;
    receive: fn(network: *mut Network, socket: Socket, into: Slice(*mut u8)) -> Result(?u64, Error) = system.receive;
    send_to: fn(network: *mut Network, socket: Socket, to: Address, bytes: Slice(*u8)) -> Result(b8, Error) =
        system.send_to;
    receive_from: fn(
        network: *mut Network,
        socket: Socket,
        into: Slice(*mut u8),
    ) -> Result(?(u64, Address), Error) = system.receive_from;

    /// What the system says of a socket and of a watcher now. A walk of `context.live` asks `condition` with the
    /// registry locked, so it opens, logs and waits for nothing.
    condition: fn(network: *mut Network, socket: Socket) -> Condition = system.condition;
    watcher_condition: fn(network: *mut Network, watcher: meta.Any) -> WatcherCondition = system.watcher_condition;

    /// Takes the error a socket holds, where a connection that failed under way leaves its reason.
    pending_error: fn(network: *mut Network, socket: Socket) -> Result(void, Error) = system.pending_error;
    address: fn(network: *mut Network, socket: Socket) -> Result(Address, Error) = system.local_address;
    set_no_delay: fn(network: *mut Network, socket: Socket, is_on: b8) -> Result(void, Error) = system.set_no_delay;
    socket_limit_raise: fn(network: *mut Network, wanted: u64) -> Result(u64, Error) = system.socket_limit_raise;

    wait: fn(network: *mut Network, watches: Slice(*mut Watch), timeout: ?time.Duration) -> Result(u64, Error) =
        system.wait;
    watcher_open: fn(network: *mut Network, capacity: u32) -> Result(meta.Any, Error) = system.watcher_open;
    watcher_close: fn(network: *mut Network, watcher: meta.Any) = system.watcher_close;
    watcher_watch: fn(
        network: *mut Network,
        watcher: meta.Any,
        socket: Socket,
        key: u64,
        interest: Interest,
    ) -> Result(void, Error) = system.watcher_watch;
    watcher_unwatch: fn(network: *mut Network, watcher: meta.Any, socket: Socket) = system.watcher_unwatch;
    watcher_wait: fn(
        network: *mut Network,
        watcher: meta.Any,
        events: Slice(*mut Event),
        timeout: ?time.Duration,
    ) -> Result(u64, Error) = system.watcher_wait;

    lookup_start: fn(network: *mut Network, name: String, family: ?Family) -> Result(meta.Any, Error) =
        system.lookup_start;
    /// Writes the hosts it found, the best first, and returns how many, never 0. `.none` until then.
    lookup_poll: fn(network: *mut Network, request: meta.Any, hosts: Slice(*mut Host)) -> Result(?u64, Error) =
        system.lookup_poll;
    lookup_close: fn(network: *mut Network, request: meta.Any) = system.lookup_close;
};
