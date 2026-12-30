//! A network in memory behind `context.network`: streams, datagrams, watchers and lookups between any hosts, with latency,
//! loss, reordering, partitions and resets. `Wires.sockets`, `Wires.partitions` and `Socket.arriving`, through its `live`,
//! are readable at any time.
//!
//! ```nya
//! let names := .{ .{ name = "database", host = DATABASE } };
//! let mut simulated := sim.platform(.{ seed = 3, network = .{ names } });
//! simulated.wires.partition(SERVER, DATABASE, .both);
//! ```
//!
//! A stream is bytes and no messages, as TCP's is: what one `send` takes goes out in segments, each of which arrives by
//! itself, so one `receive` gives a part of it or the end of one and the start of the next. That a `send` succeeded says
//! nothing about its arrival: one to a peer that is gone succeeds too, and the reset comes after the way there and back.
//! A connection attempt that nobody answers, since the listener's backlog is full or the host is down, is made again
//! after 1 s, 2 s, 4 s and so on, as Linux does.
scope wire;

const arena := scope "std/arena";
const code := scope "std/os/linux/code";
const convert := scope "std/convert";
const faults := scope "std/sim/fault";
const list := scope "std/list";
const map := scope "std/map";
const math := scope "std/math";
const meta := scope "std/meta";
const net := scope "std/net";
const storage := scope "std/memory";
const time := scope "std/time";
const worlds := scope "std/sim/world";

/// What a stream or a datagram socket holds before its sender is stopped or a datagram is thrown away.
pub const BUFFER_BYTES: u64 = 262144;

/// What one segment carries over Ethernet.
const SEGMENT_BYTES: u64 = 1460;

/// The most of them that arrive at one moment, as a network card hands them over together.
const SEGMENTS_JOINED_MAX: u64 = 16;

/// How long after an attempt to connect the next is made, and how many are, as on Linux.
const ATTEMPT_NANOSECONDS: u64 = 1000000000;
const ATTEMPTS_MAX: u32 = 7;

/// The largest datagram, as over IPv4.
const DATAGRAM_BYTES_MAX: u64 = 65507;

const PORT_EPHEMERAL_FIRST: u16 = 49152;
/// Ports below it need a permission the simulated process has unless `is_unprivileged` is set.
const PORT_FREE_FIRST: u16 = 1024;

const SOCKETS_LIMIT_DEFAULT: u64 = 1048576;

/// Linux's numbers for a datagram over the limit and for a host that never answers.
const MESSAGE_TOO_LONG: s32 = 90;
const TIMED_OUT: s32 = 110;

pub const SocketKind := enum u8 {
    listener;
    stream;
    datagram;
};

pub const PacketKind := enum u8 {
    /// The other end took or refused the connection.
    connected;
    refused;
    data;
    /// The other end sends nothing more.
    end;
    reset;
};

/// The packets on their way to a socket and not yet received, a queue that takes from its front. What a send and a
/// readiness check ask of it stands in counts, so none of them walks the queue.
pub const Arrivals := struct {
    /// Those before `head` are received.
    packets: Packet[];
    head: u64 = 0;
    /// What is sent and not received, arrived or not.
    queued_bytes: u64 = 0;
    /// Whether a reset was queued since the last `clear`: the only packet that `Socket.reset_find` looks for.
    has_reset: b8 = false;
    /// What the last walk at some moment found: the bytes that had arrived, and when the next packet arrives, the
    /// largest number for none. It holds until a packet changes, or until that moment comes.
    is_walk_fresh: b8 = false;
    arrived_bytes: u64 = 0;
    arrived_count: u64 = 0;
    next_arrival: u64 = 0;
};

/// The packets not yet received, the first to arrive in line first.
pub const Arrivals.live := fn(arrivals: *Arrivals) -> Slice(*Packet) {
    return arrivals.packets[arrivals.head .. arrivals.packets.items.count];
};

const Arrivals.live_mut := fn(arrivals: *mut Arrivals) -> Slice(*mut Packet) {
    return arrivals.packets[arrivals.head .. arrivals.packets.items.count];
};

const Arrivals.count := fn(arrivals: *Arrivals) -> u64 {
    return arrivals.packets.items.count - arrivals.head;
};

/// Says that a packet was changed from outside, as a partition that let go of it does.
const Arrivals.invalidate := fn(arrivals: *mut Arrivals) {
    arrivals.is_walk_fresh = false;
};

const Arrivals.push := fn(arrivals: *mut Arrivals, packet: Packet) -> Result(void, arena.OutOfMemory) {
    arrivals.packets.push(packet)!;
    arrivals.queued_bytes += packet.bytes.count - packet.taken;
    arrivals.has_reset = arrivals.has_reset or packet.kind == .reset;
    arrivals.is_walk_fresh = false;
};

/// `count` more bytes of the packet are received.
const Arrivals.take := fn(arrivals: *mut Arrivals, packet: *mut Packet, count: u64) {
    packet.taken += count;
    arrivals.queued_bytes -= count;
    arrivals.is_walk_fresh = false;
};

/// Drops the first packet, and the ones before it that were received, once they are half of the array.
const Arrivals.pop_front := fn(arrivals: *mut Arrivals) {
    let first := &arrivals.packets[arrivals.head];
    arrivals.queued_bytes -= first.bytes.count - first.taken;
    arrivals.head += 1;
    arrivals.is_walk_fresh = false;
    let total := arrivals.packets.items.count;
    if arrivals.head == total {
        arrivals.packets.clear();
        arrivals.head = 0;
    } else if arrivals.head >= COMPACT_AFTER and arrivals.head * 2 >= total {
        arrivals.packets.remove_range(0 .. arrivals.head);
        arrivals.head = 0;
    }
};

/// Takes the packet `index` places after the first out. One from the middle moves those behind it.
const Arrivals.remove := fn(arrivals: *mut Arrivals, index: u64) -> Packet {
    let packet := arrivals.live()[index];
    if index == 0 {
        arrivals.pop_front();
        return packet;
    }
    arrivals.queued_bytes -= packet.bytes.count - packet.taken;
    arrivals.is_walk_fresh = false;
    _ = arrivals.packets.remove(arrivals.head + index);
    return packet;
};

const Arrivals.clear := fn(arrivals: *mut Arrivals) {
    arrivals.packets.clear();
    arrivals.head = 0;
    arrivals.queued_bytes = 0;
    arrivals.has_reset = false;
    arrivals.is_walk_fresh = false;
};

/// Looks at every packet again if one changed or one has arrived since the last look.
const Arrivals.walk_refresh := fn(arrivals: *mut Arrivals, now: u64) {
    if arrivals.is_walk_fresh and now < arrivals.next_arrival {
        return;
    }
    let mut arrived: u64 = 0;
    let mut arrived_count: u64 = 0;
    let mut next: u64 = u64.maximum;
    for packet in arrivals.live() {
        let moment := packet.arrives.or(u64.maximum);
        if moment <= now {
            arrived += packet.bytes.count - packet.taken;
            arrived_count += 1;
        } else {
            next = math.min(next, moment);
        }
    }
    arrivals.arrived_bytes = arrived;
    arrivals.arrived_count = arrived_count;
    arrivals.next_arrival = next;
    arrivals.is_walk_fresh = true;
};

/// Received packets stay in front of the array until this many, so that taking one moves nothing.
const COMPACT_AFTER: u64 = 32;

/// Something on its way or arrived and not yet received.
pub const Packet := struct {
    kind: PacketKind;
    from: net.Address;
    bytes: Slice(*u8) = .{};
    /// How much of `bytes` is received.
    taken: u64 = 0;
    /// The simulated nanoseconds it arrives at, `.none` while a partition holds it back.
    arrives: ?u64;
    /// It answers something that had to get there first, so a partition of either direction holds it.
    is_answer: b8 = false;
};

pub const Socket := struct {
    kind: SocketKind;
    /// Whose it is.
    machine: u32;
    address: net.Address;
    peer_address: ?net.Address = .none;
    /// The other end of a stream, its number.
    peer: ?u64 = .none;
    is_open: b8 = true;
    /// The power took it, so nobody closes it twice who closes it now.
    is_lost: b8 = false;
    is_connected: b8 = false;
    is_send_closed: b8 = false;
    is_ended: b8 = false;
    is_reset: b8 = false;
    /// What `pending_error` takes.
    error: ?net.Error = .none;
    /// In the order they arrive, but for datagrams that overtake each other.
    arriving: Arrivals;
    /// Connections nobody accepted yet, the numbers of this side's sockets.
    waiting: u64[];
    backlog: u64 = 0;
    is_no_delay: b8 = false;
    /// What it sent to a peer that is gone. The first of it is answered with a reset.
    lost_bytes: u64 = 0;
    sent_bytes: u64 = 0;
    received_bytes: u64 = 0;
    dropped: u64 = 0;
    /// The next socket, by number, that was opened at the same machine, kind and port, 0 for none.
    bound_next: u64 = 0;
    /// What `Wires.subject` printed for it, kept until its addresses change.
    subject: String = "";
    has_subject: b8 = false;
};

/// A connection asked for and not answered yet.
pub const Attempt := struct {
    /// The number of the client's socket.
    socket: u64;
    to: net.Address;
    /// When it reaches the other host, `.none` while a partition holds it back.
    arrives: ?u64;
    /// How often it was made.
    count: u32 = 1;
    /// A fault has it refused wherever it goes.
    is_refused: b8 = false;
};

/// A host on the network.
const Machine := struct {
    /// Every address no other machine has belongs to machine 0.
    address: ?net.Host = .none;
    open_count: u64 = 0;
};

pub const Direction := enum u8 {
    both;
    /// Only what `from` sends to `to` is stopped.
    one;
};

pub const Partition := struct {
    from: net.Host;
    to: net.Host;
    direction: Direction;
    /// The simulated nanoseconds it heals at by itself.
    until: ?u64 = .none;
};

/// A name lookups find.
pub const Name := struct {
    name: String;
    host: net.Host;
};

const Watched := struct {
    socket: u64;
    key: u64;
    interest: net.Interest;
};

const Watcher := struct {
    capacity: u64;
    watched: Watched[];
    /// Where each socket number stands in `watched`.
    positions: map.Map(u64, u64);
    is_open: b8 = true;
};

const Lookup := struct {
    answer: Result(Slice(*net.Host), net.Error);
    ready_at: u64;
};

pub const WireOptions := struct {
    names: Slice(*Name) = .{};
    /// What every packet takes at least and at most.
    latency: Range(time.Duration) = time.microseconds(50) .. time.milliseconds(2);
    /// Refuses ports below 1024.
    is_unprivileged: b8 = false;
    sockets_max: u64 = SOCKETS_LIMIT_DEFAULT;
};

pub const Wires := struct {
    world: *mut worlds.World;
    options: WireOptions;
    /// By number less one, those that are closed included.
    sockets: list.DynamicArray(*mut Socket);
    /// The numbers of the sockets that were opened and may still be, so a walk over the open ones skips the closed.
    open: list.DynamicArray(u64);
    /// The first listener or datagram socket of each machine, kind and port, by `bound_key`, and the rest through
    /// `Socket.bound_next`, in the order they were made. Closed ones leave it when a lookup passes them.
    bound: map.Map(u64, u64);
    machines: Slice(*mut Machine);
    attempts: Attempt[];
    partitions: Partition[];
    port_next: u16 = PORT_EPHEMERAL_FIRST;
};

/// `addresses` are those of the hosts, by their number.
pub const create := fn(world: *mut worlds.World, options: WireOptions, addresses: Slice(*?net.Host)) -> *mut Wires {
    let memory := &mut world.memory;
    let wires := worlds.kept(memory.push_uninitialized(Wires, 1)).start;
    *wires = .{
        world,
        options,
        sockets = .create(memory),
        open = .create(memory),
        bound = .create(memory),
        machines = worlds.kept(memory.push_uninitialized(Machine, addresses.count)),
        attempts = .create(memory),
        partitions = .create(memory),
    };
    for index in 0 .. addresses.count {
        wires.machines[index] = .{ address = addresses[index] };
    }
    wires.options.names = worlds.kept(memory.copy(options.names));
    return wires;
};

/// Every wait of the network is for this key, and looks again when anything on it changed.
const Wires.key := fn(wires: *Wires) -> u64 {
    return meta.address(wires);
};

const Wires.changed := fn(wires: *mut Wires) {
    wires.world.schedule.wake(wires.key(), u32.maximum);
};

// Partitions.

/// Stops what passes between two hosts until `heal`. A stream's bytes wait, a datagram is lost.
pub const Wires.partition := fn(wires: *mut Wires, from: net.Host, to: net.Host, direction: Direction = .both) {
    worlds.kept(wires.partitions.push(.{ from, to, direction }));
};

/// Ends every partition, and what they held back is on its way.
pub const Wires.heal := fn(wires: *mut Wires) {
    wires.partitions.clear();
    wires.held_release();
    wires.changed();
};

const Partition.stops := fn(partition: *Partition, from: net.Host, to: net.Host) -> b8 {
    let is_forward := partition.from == from and partition.to == to;
    let is_backward := partition.from == to and partition.to == from;
    return is_forward or (partition.direction == .both and is_backward);
};

const Wires.is_partitioned := fn(wires: *Wires, from: net.Host, to: net.Host) -> b8 {
    for partition in wires.partitions.items {
        if partition.stops(from, to) {
            return true;
        }
    }
    return false;
};

/// Drops the partitions whose time is over.
const Wires.partitions_expire := fn(wires: *mut Wires) {
    let now := wires.world.time.elapsed;
    let count := wires.partitions.items.count;
    wires.partitions.retain(fn[now](partition) partition.until.or(u64.maximum) > now);
    if wires.partitions.items.count < count {
        wires.held_release();
    }
};

/// Whether a partition stops what goes from one host to the other, or what comes back when an answer is waited for.
const Wires.is_held := fn(wires: *Wires, from: net.Host, to: net.Host, is_answer: b8) -> b8 {
    return wires.is_partitioned(from, to) or (is_answer and wires.is_partitioned(to, from));
};

/// Sends on what no partition holds back any more, in its old order.
const Wires.held_release := fn(wires: *mut Wires) {
    wires.open_compact();
    for number in wires.open.items {
        let socket := wires.sockets.items[*number - 1];
        let own_host := socket.address.host;
        let mut last: u64 = wires.world.time.elapsed;
        for packet in socket.arriving.live_mut() {
            if let .some(arrives) := packet.arrives {
                // What comes after it on the way does not get there before it.
                last = math.max(last, arrives);
            } else if not wires.is_held(packet.from.host, own_host, packet.is_answer) {
                last = math.max(last, wires.arrival_draw());
                packet.arrives = .some(last);
            }
        }
        socket.arriving.invalidate();
    }
    for index in 0 .. wires.attempts.items.count {
        let attempt := &mut wires.attempts[index];
        let from := wires.sockets.items[attempt.socket - 1].address.host;
        if attempt.arrives is .none and not wires.is_held(from, attempt.to.host, true) {
            attempt.arrives = .some(wires.arrival_draw());
        }
    }
};

/// The programs of a host are gone, so every socket there is. Nobody else is told: a peer learns it from the answer to
/// what it sends, once the host is up again.
pub const Wires.power_lose := fn(wires: *mut Wires, machine: u32) {
    wires.open_compact();
    for number in wires.open.items {
        let socket := wires.sockets.items[*number - 1];
        if socket.is_open and socket.machine == machine {
            socket.is_open = false;
            socket.is_lost = true;
        }
    }
    wires.machines[machine].open_count = 0;
    wires.changed();
};

/// The program of a host has left, and the system closes every socket it had.
pub const Wires.program_end := fn(wires: *mut Wires, machine: u32) {
    wires.open_compact();
    for number in wires.open.items {
        let socket := wires.sockets.items[*number - 1];
        if socket.is_open and socket.machine == machine {
            wires.close(handle_of(*number, socket.address));
            socket.is_lost = true;
        }
    }
    wires.changed();
};

/// Takes the sockets that were closed since out of `open`. The order of the rest does not matter.
const Wires.open_compact := fn(wires: *mut Wires) {
    let sockets := wires.sockets.items;
    wires.open.retain(fn[sockets](number) sockets[*number - 1].is_open);
};

/// The machine an address leads to from another.
const Wires.machine_of := fn(wires: *Wires, host: net.Host, from: u32) -> u32 {
    if is_any(host) or is_loopback(host) {
        return from;
    }
    for index in 0 .. wires.machines.count {
        if wires.machines[index].address == .some(host) {
            return convert.exact(u32, index);
        }
    }
    return 0;
};

const Wires.arrival_draw := fn(wires: *mut Wires) -> u64 {
    let latency := &wires.options.latency;
    let least := convert.saturate(u64, latency.start.nanoseconds());
    let most := math.max(convert.saturate(u64, latency.end.nanoseconds()), least + 1);
    return wires.world.time.elapsed + wires.world.jitter.range(least .. most);
};

// Sockets.

const handle_of := fn(number: u64, address: net.Address) -> net.Socket {
    return .{ handle = number, family = address.host.family() };
};

const Wires.socket := fn(wires: *Wires, socket: net.Socket) -> Result(*mut Socket, net.Error) {
    if socket.handle == 0 or socket.handle > wires.sockets.items.count {
        return .error(.failed(.{ operation = .configure, code = code.BAD_DESCRIPTOR }));
    }
    let found := wires.sockets.items[socket.handle - 1];
    if not found.is_open {
        return .error(.failed(.{ operation = .configure, code = code.BAD_DESCRIPTOR }));
    }
    return found;
};

/// The number of a new socket.
const Wires.socket_add := fn(wires: *mut Wires, kind: SocketKind, address: net.Address) -> Result(u64, net.Error) {
    let machine := context.simulated.host;
    if wires.machines[machine].open_count >= wires.options.sockets_max {
        return .error(.exhausted);
    }
    let memory := &mut wires.world.memory;
    let added := worlds.kept(memory.push_uninitialized(Socket, 1)).start;
    *added = .{ kind, machine, address, arriving = .{ packets = .create(memory) }, waiting = .create(memory) };
    worlds.kept(wires.sockets.push(added));
    let number := wires.sockets.items.count;
    worlds.kept(wires.open.push(number));
    wires.bound_add(added, number);
    wires.machines[machine].open_count += 1;
    return number;
};

/// The key of the sockets of one kind at one port of a machine.
const bound_key := fn(machine: u32, kind: SocketKind, port: u16) -> u64 {
    return (u64.(machine) << 32) | (u64.(meta.enum_value(kind)) << 16) | u64.(port);
};

/// Lists a listener or datagram socket where `bound_find` looks, behind those made before it with the same port.
const Wires.bound_add := fn(wires: *mut Wires, added: *mut Socket, number: u64) {
    if added.kind == .stream {
        return;
    }
    let key := bound_key(added.machine, added.kind, added.address.port);
    let .some(first) := wires.bound.get(key) else {
        worlds.kept(wires.bound.put(key, number));
        return;
    };
    let mut last := wires.sockets.items[first - 1];
    while last.bound_next != 0 limit none {
        last = wires.sockets.items[last.bound_next - 1];
    }
    last.bound_next = number;
};

const is_any := fn(host: net.Host) -> b8 {
    return host == net.Host.any_v4 or host == net.Host.any_v6;
};

const is_loopback := fn(host: net.Host) -> b8 {
    return switch host {
        case .v4(bytes): { bytes[0] == 127 };
        case .v6(_): { host == net.Host.loopback_v6 };
    };
};

const meets := fn(bound: net.Address, wanted: net.Address) -> b8 {
    let is_host := bound.host == wanted.host or is_any(bound.host) or is_any(wanted.host);
    return bound.port == wanted.port and is_host;
};

/// The open listener or datagram socket at an address of a machine. The first made that meets it, as a scan of every
/// socket would find, but only those of its port are looked at, and the closed ones among them leave the list.
const Wires.bound_find := fn(wires: *mut Wires, kind: SocketKind, machine: u32, address: net.Address) -> ?*mut Socket {
    if kind == .stream {
        return .none;
    }
    let key := bound_key(machine, kind, address.port);
    let .some(first) := wires.bound.get(key) else {
        return .none;
    };
    let mut previous: ?*mut Socket = .none;
    let mut number := first;
    while number != 0 limit none {
        let socket := wires.sockets.items[number - 1];
        let after := socket.bound_next;
        if not socket.is_open {
            wires.bound_unlink(key, previous, after);
        } else if meets(socket.address, address) {
            return .some(socket);
        } else {
            previous = .some(socket);
        }
        number = after;
    }
    return .none;
};

/// Takes the socket behind `previous` out of the list of its port: the one after `previous`, or the first for `.none`.
const Wires.bound_unlink := fn(wires: *mut Wires, key: u64, previous: ?*mut Socket, after: u64) {
    if let .some(before) := previous {
        before.bound_next = after;
        return;
    }
    if after == 0 {
        _ = wires.bound.remove(key);
        return;
    }
    worlds.kept(wires.bound.put(key, after));
};

const Wires.address_take := fn(
    wires: *mut Wires,
    kind: SocketKind,
    host: ?net.Host,
    port: u16,
) -> Result(net.Address, net.Error) {
    let chosen := host.or(net.Host.any_v4);
    let machine := context.simulated.host;
    if port == 0 {
        for _ in 0 .. u32.(u16.maximum - PORT_EPHEMERAL_FIRST) {
            let address: net.Address = .{ host = chosen, port = wires.port_next };
            wires.port_next = if wires.port_next == u16.maximum { PORT_EPHEMERAL_FIRST } else { wires.port_next + 1 };
            if wires.bound_find(kind, machine, address) is .none {
                return address;
            }
        }
        return .error(.in_use);
    }
    if port < PORT_FREE_FIRST and wires.options.is_unprivileged {
        return .error(.denied);
    }
    let address: net.Address = .{ host = chosen, port };
    return if wires.bound_find(kind, machine, address) is .some(_) { .error(.in_use) } else { .value(address) };
};

/// Puts a packet on its way to `to`. A stream's come in their order, and what a partition holds back waits behind it.
const Wires.deliver := fn(wires: *mut Wires, to: *mut Socket, sent: Packet, delay: u64) {
    let mut packet := sent;
    let is_held := wires.is_held(packet.from.host, to.address.host, packet.is_answer);
    let mut arrives: ?u64 = if is_held { .none } else { .some(wires.arrival_draw() + delay) };
    if to.kind == .stream and to.arriving.count() > 0 {
        let live := to.arriving.live();
        let last := live[live.count - 1].arrives;
        arrives = if let (.some(before), .some(moment)) := (last, arrives) {
            .some(math.max(before, moment))
        } else {
            .none
        };
    }
    packet.arrives = arrives;
    worlds.kept(to.arriving.push(packet));
    let now := wires.world.time.elapsed;
    wires.world.happened(
        .packet,
        fn[to, packet, now](memory) {
            let moment := packet.arrives.or(now);
            let left := time.nanoseconds(convert.saturate(s64, moment - now));
            let when := if packet.arrives is .some(_) { f"there in {left}" } else { "held by a partition" };
            let count := packet.bytes.count;
            return arena.print(memory, f"{packet.kind} of {count} bytes, {packet.from} to {to.address}, {when}");
        },
    );
};

/// Puts bytes on their way over a stream, each segment or a few of them by itself.
const Wires.stream := fn(wires: *mut Wires, to: *mut Socket, from: net.Address, bytes: Slice(*u8), delay: u64) {
    let jitter := &mut wires.world.jitter;
    let mut start: u64 = 0;
    while start < bytes.count limit none {
        let left := bytes.count - start;
        let whole := SEGMENT_BYTES * jitter.range(1 ..= SEGMENTS_JOINED_MAX);
        // Seldom a cut anywhere, as after a lost segment or for a small window.
        let part := if jitter.below(u32.(8)) == 0 { jitter.range(1 ..= left) } else { math.min(left, whole) };
        let packet: Packet = .{ kind = .data, from, bytes = bytes[start .. start + part], arrives = .none };
        wires.deliver(to, packet, delay);
        start += part;
    }
};

/// Everything that has reached a host and is answered there without a program, before anyone looks.
const Wires.advance := fn(wires: *mut Wires) {
    wires.partitions_expire();
    let now := wires.world.time.elapsed;
    let mut index: u64 = 0;
    while index < wires.attempts.items.count limit none {
        let attempt := wires.attempts[index];
        if attempt.arrives.or(u64.maximum) > now {
            index += 1;
        } else if wires.answer(&attempt) {
            _ = wires.attempts.remove(index);
        } else {
            let mut again := attempt;
            again.arrives = .some(now + (ATTEMPT_NANOSECONDS << (attempt.count - 1)));
            again.count += 1;
            wires.attempts[index] = again;
            index += 1;
        }
    }
};

/// Whether the attempt is over, by a connection, a refusal or the client's own end.
const Wires.answer := fn(wires: *mut Wires, attempt: *Attempt) -> b8 {
    let client := wires.sockets.items[attempt.socket - 1];
    if not client.is_open {
        return true;
    }
    let machine := wires.machine_of(attempt.to.host, client.machine);
    if wires.world.up_at(machine) <= wires.world.time.elapsed {
        let listener := if attempt.is_refused { .none } else { wires.bound_find(.listener, machine, attempt.to) };
        let .some(heard) := listener else {
            wires.deliver(client, .{ kind = .refused, from = attempt.to, arrives = .none }, 0);
            return true;
        };
        let place := &mut wires.machines[machine];
        if heard.waiting.items.count < heard.backlog and place.open_count < wires.options.sockets_max {
            wires.connected(attempt, client, heard);
            return true;
        }
        heard.dropped += 1;
    }
    if attempt.count == ATTEMPTS_MAX {
        client.error = .some(.failed(.{ operation = .connect, code = TIMED_OUT }));
        return true;
    }
    return false;
};

const Wires.connected := fn(wires: *mut Wires, attempt: *Attempt, client: *mut Socket, heard: *mut Socket) {
    let memory := &mut wires.world.memory;
    let server := worlds.kept(memory.push_uninitialized(Socket, 1)).start;
    *server = .{
        kind = .stream,
        machine = heard.machine,
        address = attempt.to,
        peer_address = .some(client.address),
        peer = .some(attempt.socket),
        is_connected = true,
        arriving = .{ packets = .create(memory) },
        waiting = .create(memory),
    };
    worlds.kept(wires.sockets.push(server));
    let number := wires.sockets.items.count;
    worlds.kept(wires.open.push(number));
    wires.machines[heard.machine].open_count += 1;
    client.peer = .some(number);
    worlds.kept(heard.waiting.push(number));
    wires.deliver(client, .{ kind = .connected, from = attempt.to, arrives = .none }, 0);
};

const Packet.is_there := fn(packet: *Packet, now: u64) -> b8 {
    return if let .some(moment) := packet.arrives { moment <= now } else { false };
};

/// Takes in what has arrived and changes the socket: the end of a connection attempt, an end and a reset. Data stays.
const Wires.settle := fn(wires: *mut Wires, socket: *mut Socket) {
    let now := wires.world.time.elapsed;
    if socket.kind != .stream {
        return;
    }
    while socket.arriving.count() > 0 limit none {
        let packet := socket.arriving.live()[0];
        if not packet.is_there(now) {
            return;
        }
        switch packet.kind {
            case .connected: {
                socket.is_connected = true;
                socket.address.host = if is_any(socket.address.host) { packet.from.host } else { socket.address.host };
                socket.has_subject = false;
            };
            case .refused: { socket.error = .some(.refused); };
            case .reset: {
                socket.is_reset = true;
                socket.error = .some(.reset);
                socket.arriving.clear();
                return;
            };
            case .end: { socket.is_ended = true; };
            case .data: { return; };
        }
        socket.arriving.pop_front();
    }
};

const Socket.has_failed := fn(socket: *Socket) -> b8 {
    return socket.is_reset or socket.error is .some(_);
};

/// Whether a reset waits among what has arrived, which throws the data before it away.
const Socket.reset_find := fn(socket: *mut Socket, now: u64) -> b8 {
    if not socket.arriving.has_reset {
        return false;
    }
    for packet in socket.arriving.live() {
        if packet.kind == .reset and packet.is_there(now) {
            socket.is_reset = true;
            socket.error = .some(.reset);
            socket.arriving.clear();
            return true;
        }
    }
    return false;
};

/// What arrived and is not received.
const Socket.unread_bytes := fn(socket: *mut Socket, now: u64) -> u64 {
    socket.arriving.walk_refresh(now);
    return socket.arriving.arrived_bytes;
};

/// All that is sent to the socket and not received, arrived or not.
const Socket.queued_bytes := fn(socket: *Socket) -> u64 {
    return socket.arriving.queued_bytes;
};

const Wires.peer_of := fn(wires: *Wires, socket: *Socket) -> ?*mut Socket {
    let .some(number) := socket.peer else {
        return .none;
    };
    let peer := wires.sockets.items[number - 1];
    return if peer.is_open { .some(peer) } else { .none };
};

const Wires.send_room := fn(wires: *Wires, socket: *Socket) -> u64 {
    let .some(peer) := wires.peer_of(socket) else {
        return math.subtract_saturate(BUFFER_BYTES, socket.lost_bytes);
    };
    return math.subtract_saturate(BUFFER_BYTES, peer.queued_bytes());
};

const Wires.readiness := fn(wires: *mut Wires, socket: *mut Socket) -> net.Ready {
    let now := wires.world.time.elapsed;
    wires.settle(socket);
    let is_closed := socket.is_reset or socket.error is .some(_) or (socket.is_ended and socket.is_send_closed);
    return switch socket.kind {
        case .listener: {
            .{ readable = socket.waiting.items.count > 0 }
        };
        case .datagram: { .{ readable = socket.has_arrived(now), writable = true } };
        case .stream: {
            .{
                readable = is_closed or socket.is_ended or socket.unread_bytes(now) > 0,
                writable = is_closed or (socket.is_connected and wires.send_room(socket) > 0),
                closed = is_closed,
            }
        };
    };
};

/// Whether a packet has arrived and is not received.
const Socket.has_arrived := fn(socket: *mut Socket, now: u64) -> b8 {
    socket.arriving.walk_refresh(now);
    return socket.arriving.arrived_count > 0;
};

/// The datagram that arrived first.
const Socket.unread_find := fn(socket: *Socket, now: u64) -> ?u64 {
    let mut first: ?(u64, u64) = .none;
    for (packet, index) in socket.arriving.live() {
        if not packet.is_there(now) {
            continue;
        }
        let moment := packet.arrives.or(0);
        if let .some((_, earliest)) := first and earliest <= moment {
            continue;
        }
        first = .some((index, moment));
    }
    return if let .some((index, _)) := first { .some(index) } else { .none };
};

/// When something next arrives anywhere or a partition heals, which is when a wait has to look again.
const Wires.next_change := fn(wires: *mut Wires) -> ?u64 {
    let now := wires.world.time.elapsed;
    let mut next: u64 = u64.maximum;
    wires.open_compact();
    for number in wires.open.items {
        let socket := wires.sockets.items[*number - 1];
        socket.arriving.walk_refresh(now);
        next = math.min(next, socket.arriving.next_arrival);
    }
    for attempt in wires.attempts.items {
        next = math.min(next, attempt.arrives.or(u64.maximum));
    }
    for partition in wires.partitions.items {
        next = math.min(next, partition.until.or(u64.maximum));
    }
    return if next == u64.maximum { .none } else { .some(next) };
};

const Wires.connect := fn(
    wires: *mut Wires,
    address: net.Address,
    options: net.ConnectOptions,
    fault: ?net.Fault,
) -> Result(net.Socket, net.Error) {
    if fault == .some(.unreachable) {
        return .error(.unreachable);
    }
    let is_own := is_any(address.host) or is_loopback(address.host);
    let own_host := options.from.or(
        if is_own {
            loopback(address.host.family())
        } else {
            // A machine without an address of its own seems to call from the one it calls.
            wires.machines[context.simulated.host].address.or(address.host)
        },
    );
    let own := wires.address_take(.stream, .some(own_host), 0)!;
    let number := wires.socket_add(.stream, own)!;
    let client := wires.sockets.items[number - 1];
    client.peer_address = .some(address);
    wires.partition_strike(fault, own.host, address.host);
    let delay := if fault == .some(.delayed) { wires.world.delay_draw() } else { 0 };

    let is_held := wires.is_held(own.host, address.host, true);
    worlds.kept(
        wires.attempts.push(
            .{
                socket = number,
                to = address,
                arrives = if is_held { .none } else { .some(wires.arrival_draw() + delay) },
                is_refused = fault == .some(.refused),
            },
        ),
    );
    return handle_of(number, own);
};

const loopback := fn(family: net.Family) -> net.Host {
    return switch family {
        case .v4: { net.Host.loopback_v4 };
        case .v6: { net.Host.loopback_v6 };
    };
};

/// Cuts the two hosts apart for a drawn time when the fault says so.
const Wires.partition_strike := fn(wires: *mut Wires, fault: ?net.Fault, from: net.Host, to: net.Host) {
    if fault != .some(.partitioned) {
        return;
    }
    let is_one_way := wires.world.jitter.below(u32.(2)) == 0;
    let until := wires.world.time.elapsed + wires.world.delay_draw() * 10;
    let direction: Direction = if is_one_way { .one } else { .both };
    worlds.kept(wires.partitions.push(.{ from, to, direction, until = .some(until) }));
};

/// Breaks a connection at both ends. What was on its way is lost.
const Wires.break := fn(wires: *mut Wires, socket: *mut Socket) {
    socket.is_reset = true;
    socket.arriving.clear();
    if let .some(peer) := wires.peer_of(socket) {
        peer.arriving.clear();
        wires.deliver(peer, .{ kind = .reset, from = socket.address, arrives = .none }, 0);
    }
};

const Wires.accept := fn(
    wires: *mut Wires,
    listener: net.Socket,
    fault: ?net.Fault,
) -> Result(?(net.Socket, net.Address), net.Error) {
    let heard := wires.socket(listener)!;
    if fault == .some(.accept_failed) {
        return .error(.exhausted);
    }
    if fault == .some(.blocked) {
        return .value(.none);
    }
    if heard.waiting.items.count == 0 {
        return .value(.none);
    }
    let number := heard.waiting.remove(0);
    let accepted := wires.sockets.items[number - 1];
    let from := accepted.peer_address.or(accepted.address);
    return .value(.some((handle_of(number, accepted.address), from)));
};

const Wires.close := fn(wires: *mut Wires, socket: net.Socket) {
    let .value(closing) := wires.socket(socket) else {
        let is_known := socket.handle > 0 and socket.handle <= wires.sockets.items.count;
        if not (is_known and wires.sockets.items[socket.handle - 1].is_lost) {
            wires.world.misused("a socket is closed twice, and the second time shuts whatever has its number by then");
        }
        return;
    };
    wires.settle(closing);
    let has_unread := closing.kind == .stream and closing.unread_bytes(wires.world.time.elapsed) > 0;
    if closing.kind == .stream and let .some(peer) := wires.peer_of(closing) {
        // Data nobody read turns the end into a reset, as TCP has it.
        let kind: PacketKind = if has_unread or not closing.is_connected { .reset } else { .end };
        if not closing.is_reset and not (kind == .end and closing.is_send_closed) {
            wires.deliver(peer, .{ kind, from = closing.address, arrives = .none }, 0);
        }
    }
    for waiting in closing.waiting.items {
        let nobody := wires.sockets.items[*waiting - 1];
        wires.break(nobody);
        nobody.is_open = false;
        wires.machines[nobody.machine].open_count -= 1;
    }
    closing.is_open = false;
    wires.machines[closing.machine].open_count -= 1;
};

const Wires.send := fn(
    wires: *mut Wires,
    socket: net.Socket,
    bytes: Slice(*u8),
    fault: ?net.Fault,
) -> Result(?u64, net.Error) {
    let sender := wires.socket(socket)!;
    wires.settle(sender);
    if fault == .some(.reset) {
        wires.break(sender);
    }
    if sender.is_reset or sender.reset_find(wires.world.time.elapsed) {
        return .error(.reset);
    }
    if sender.is_send_closed {
        return .error(.closed);
    }
    if let .some(failure) := sender.error {
        return .error(failure);
    }
    let room := wires.send_room(sender);
    if not sender.is_connected or room == 0 or fault == .some(.blocked) {
        return .value(.none);
    }
    let mut count := math.min(bytes.count, room);
    if fault == .some(.short_send) {
        count = wires.world.part_draw(count);
    }
    let there := sender.peer_address.or(sender.address);
    wires.partition_strike(fault, sender.address.host, there.host);
    let delay := if fault == .some(.delayed) { wires.world.delay_draw() } else { 0 };
    sender.sent_bytes += count;
    wires.world.trail.write(bytes[..count]);
    if let .some(peer) := wires.peer_of(sender) {
        let kept := worlds.kept(wires.world.memory.copy(bytes[..count]));
        wires.stream(peer, sender.address, kept, delay);
        return .value(.some(count));
    }
    sender.lost_bytes += count;
    if sender.lost_bytes == count and count > 0 {
        // The bytes get there and nobody knows them. A host that is down answers once it is up.
        let machine := wires.machine_of(there.host, sender.machine);
        let down := math.subtract_saturate(wires.world.up_at(machine), wires.world.time.elapsed);
        let way := wires.arrival_draw() - wires.world.time.elapsed;
        let answer: Packet = .{ kind = .reset, from = there, arrives = .none, is_answer = true };
        wires.deliver(sender, answer, down + way + delay);
    }
    return .value(.some(count));
};

const Wires.receive := fn(
    wires: *mut Wires,
    socket: net.Socket,
    into: Slice(*mut u8),
    fault: ?net.Fault,
) -> Result(?u64, net.Error) {
    let receiver := wires.socket(socket)!;
    let now := wires.world.time.elapsed;
    if fault == .some(.reset) {
        wires.break(receiver);
    }
    if receiver.is_reset or receiver.reset_find(now) {
        return .error(.reset);
    }
    wires.settle(receiver);
    if fault == .some(.blocked) {
        return .value(.none);
    }
    let room := if fault == .some(.short_receive) {
        wires.world.part_draw(math.min(into.count, receiver.unread_bytes(now)))
    } else {
        into.count
    };
    let mut count: u64 = 0;
    while count < room and receiver.arriving.count() > 0 limit none {
        let packet := &mut receiver.arriving.live_mut()[0];
        if packet.kind != .data or not packet.is_there(now) {
            break;
        }
        let part := math.min(room - count, packet.bytes.count - packet.taken);
        storage.copy(into[count .. count + part], packet.bytes[packet.taken .. packet.taken + part]);
        receiver.arriving.take(packet, part);
        count += part;
        if packet.taken == packet.bytes.count {
            receiver.arriving.pop_front();
        }
    }
    receiver.received_bytes += count;
    if count > 0 {
        return .value(.some(count));
    }
    return if receiver.is_ended { .error(.closed) } else { .value(.none) };
};

const Wires.send_to := fn(
    wires: *mut Wires,
    socket: net.Socket,
    to: net.Address,
    bytes: Slice(*u8),
    fault: ?net.Fault,
) -> Result(b8, net.Error) {
    let sender := wires.socket(socket)!;
    if bytes.count > DATAGRAM_BYTES_MAX {
        return .error(.failed(.{ operation = .send, code = MESSAGE_TOO_LONG }));
    }
    switch fault {
        case .some(.unreachable): { return .error(.unreachable); };
        case .some(.blocked): { return false; };
        case _: {};
    }
    wires.partition_strike(fault, sender.address.host, to.host);
    sender.sent_bytes += bytes.count;
    let own_host := wires.machines[sender.machine].address.or(to.host);
    let from: net.Address = .{
        host = if not is_any(sender.address.host) {
            sender.address.host
        } else if is_loopback(to.host) {
            to.host
        } else {
            own_host
        },
        port = sender.address.port,
    };
    wires.world.trail.write(bytes);
    let .some(receiver) := wires.bound_find(.datagram, wires.machine_of(to.host, sender.machine), to) else {
        return true;
    };
    let is_lost := fault == .some(.lost) or wires.is_partitioned(from.host, to.host);
    if is_lost or receiver.queued_bytes() + bytes.count > BUFFER_BYTES {
        receiver.dropped += 1;
        return true;
    }
    let kept := worlds.kept(wires.world.memory.push_uninitialized(u8, bytes.count));
    storage.copy(kept, bytes);
    if fault == .some(.corrupted) {
        wires.world.corrupt(kept);
    }
    // One that is overtaken is late by more than any other takes.
    let latency_most := convert.saturate(u64, wires.options.latency.end.nanoseconds());
    let delay := switch fault {
        case .some(.delayed): { wires.world.delay_draw() };
        case .some(.reordered): { latency_most + wires.world.delay_draw() };
        case _: { 0 };
    };
    let packet: Packet = .{ kind = .data, from, bytes = kept, arrives = .none };
    wires.deliver(receiver, packet, delay);
    if fault == .some(.duplicated) {
        wires.deliver(receiver, packet, delay);
    }
    return true;
};

const Wires.receive_from := fn(
    wires: *mut Wires,
    socket: net.Socket,
    into: Slice(*mut u8),
    fault: ?net.Fault,
) -> Result(?(u64, net.Address), net.Error) {
    let receiver := wires.socket(socket)!;
    if fault == .some(.blocked) {
        return .value(.none);
    }
    let .some(index) := receiver.unread_find(wires.world.time.elapsed) else {
        return .value(.none);
    };
    let packet := receiver.arriving.remove(index);
    if fault == .some(.lost) {
        receiver.dropped += 1;
        return .value(.none);
    }
    // A datagram longer than the room for it is cut, as every system does.
    let count := math.min(into.count, packet.bytes.count);
    storage.copy(into[..count], packet.bytes[..count]);
    if fault == .some(.corrupted) {
        wires.world.corrupt(into[..count]);
    }
    receiver.received_bytes += count;
    return .value(.some((count, packet.from)));
};

// The table.

pub const table_of := fn(wires: *mut Wires) -> net.Network {
    return .{
        listen = wire_listen,
        bind = wire_bind,
        connect = wire_connect,
        accept = wire_accept,
        close = wire_close,
        close_send = wire_close_send,
        send = wire_send,
        receive = wire_receive,
        send_to = wire_send_to,
        receive_from = wire_receive_from,
        condition = wire_condition,
        watcher_condition = wire_watcher_condition,
        pending_error = wire_pending_error,
        address = wire_address,
        set_no_delay = wire_set_no_delay,
        socket_limit_raise = wire_socket_limit_raise,
        wait = wire_wait,
        watcher_open = wire_watcher_open,
        watcher_close = wire_watcher_close,
        watcher_watch = wire_watcher_watch,
        watcher_unwatch = wire_watcher_unwatch,
        watcher_wait = wire_watcher_wait,
        lookup_start = wire_lookup_start,
        lookup_poll = wire_lookup_poll,
        lookup_close = wire_lookup_close,
        state = .some(meta.any(wires)),
    };
};

const wires_of := fn(network: *mut net.Network) -> *mut Wires {
    return worlds.state_of(Wires, network.state);
};

/// One call: the fault first, then `body` in one piece, and who waits for the network looks again.
const Wires.call := fn(
    wires: *mut Wires,
    operation: faults.Operation,
    subject: String,
    $body: fn(fault: ?net.Fault) -> $R,
) -> R {
    let fault := if let .some(struck) := wires.world.cross(operation, subject) { struck.network() } else { .none };
    let result := wires.world.quietly(
        fn[wires, fault]() {
            wires.advance();
            return body(fault);
        },
    );
    wires.changed();
    return result;
};

/// The addresses of a socket as a fault's line shows them. Printed once for a socket, and again when its address changes.
const Wires.subject := fn(wires: *mut Wires, socket: net.Socket) -> String {
    return wires.world.quietly(
        fn[wires, socket]() {
            let .value(found) := wires.socket(socket) else {
                return "a closed socket";
            };
            if found.has_subject {
                return found.subject;
            }
            let memory := &mut wires.world.memory;
            found.subject = if let .some(peer) := found.peer_address {
                worlds.kept(arena.print(memory, f"{found.address} to {peer}"))
            } else {
                worlds.kept(arena.print(memory, f"{found.address}"))
            };
            found.has_subject = true;
            return found.subject;
        },
    );
};

const wire_listen := fn(network: *mut net.Network, options: net.ListenOptions) -> Result(net.Socket, net.Error) {
    let wires := wires_of(network);
    return wires.call(
        .network_listen,
        options.name,
        fn[wires, options](_) {
            let address := wires.address_take(.listener, options.host, options.port)!;
            let number := wires.socket_add(.listener, address)!;
            wires.sockets.items[number - 1].backlog = math.max(options.backlog, 1);
            return .value(handle_of(number, address));
        },
    );
};

const wire_bind := fn(network: *mut net.Network, options: net.BindOptions) -> Result(net.Socket, net.Error) {
    let wires := wires_of(network);
    return wires.call(
        .network_bind,
        options.name,
        fn[wires, options](_) {
            let address := wires.address_take(.datagram, options.host, options.port)!;
            return .value(handle_of(wires.socket_add(.datagram, address)!, address));
        },
    );
};

const wire_connect := fn(
    network: *mut net.Network,
    address: net.Address,
    options: net.ConnectOptions,
) -> Result(net.Socket, net.Error) {
    let wires := wires_of(network);
    let subject := wires.world.quietly(
        fn[wires, address]() worlds.kept(arena.print(&mut wires.world.memory, f"{address}")),
    );
    return wires.call(
        .network_connect,
        subject,
        fn[wires, address, options](fault) wires.connect(address, options, fault),
    );
};

const wire_accept := fn(
    network: *mut net.Network,
    listener: net.Socket,
) -> Result(?(net.Socket, net.Address), net.Error) {
    let wires := wires_of(network);
    let subject := wires.subject(listener);
    return wires.call(.network_accept, subject, fn[wires, listener](fault) wires.accept(listener, fault));
};

const wire_close := fn(network: *mut net.Network, socket: net.Socket) {
    let wires := wires_of(network);
    wires.world.schedule.step();
    wires.world.quietly(fn[wires, socket]() { wires.close(socket); });
    wires.changed();
};

const wire_close_send := fn(network: *mut net.Network, socket: net.Socket) {
    let wires := wires_of(network);
    wires.world.schedule.step();
    wires.world.quietly(
        fn[wires, socket]() {
            let .value(sender) := wires.socket(socket) else {
                return;
            };
            if not sender.is_send_closed and let .some(peer) := wires.peer_of(sender) {
                wires.deliver(peer, .{ kind = .end, from = sender.address, arrives = .none }, 0);
            }
            sender.is_send_closed = true;
        },
    );
    wires.changed();
};

const wire_send := fn(network: *mut net.Network, socket: net.Socket, bytes: Slice(*u8)) -> Result(?u64, net.Error) {
    let wires := wires_of(network);
    let subject := wires.subject(socket);
    return wires.call(.network_send, subject, fn[wires, socket, bytes](fault) wires.send(socket, bytes, fault));
};

const wire_receive := fn(
    network: *mut net.Network,
    socket: net.Socket,
    into: Slice(*mut u8),
) -> Result(?u64, net.Error) {
    let wires := wires_of(network);
    let subject := wires.subject(socket);
    return wires.call(.network_receive, subject, fn[wires, socket, into](fault) wires.receive(socket, into, fault));
};

const wire_send_to := fn(
    network: *mut net.Network,
    socket: net.Socket,
    to: net.Address,
    bytes: Slice(*u8),
) -> Result(b8, net.Error) {
    let wires := wires_of(network);
    let subject := wires.subject(socket);
    return wires.call(
        .network_send_to,
        subject,
        fn[wires, socket, to, bytes](fault) wires.send_to(socket, to, bytes, fault),
    );
};

const wire_receive_from := fn(
    network: *mut net.Network,
    socket: net.Socket,
    into: Slice(*mut u8),
) -> Result(?(u64, net.Address), net.Error) {
    let wires := wires_of(network);
    let subject := wires.subject(socket);
    return wires.call(
        .network_receive_from,
        subject,
        fn[wires, socket, into](fault) wires.receive_from(socket, into, fault),
    );
};

/// Asked with the registry of `context.live` locked, so it only reads.
const wire_condition := fn(network: *mut net.Network, socket: net.Socket) -> net.Condition {
    let wires := wires_of(network);
    let .value(found) := wires.socket(socket) else {
        return .{};
    };
    let now := wires.world.time.elapsed;
    if found.kind == .listener {
        return .{
            accept_waiting = .some(found.waiting.items.count),
            accept_waiting_max = .some(found.backlog),
            dropped = .some(found.dropped),
        };
    }
    let on_the_way: ?u64 = if let .some(peer) := wires.peer_of(found) { .some(peer.queued_bytes()) } else { .none };
    return .{
        unread_bytes = .some(found.unread_bytes(now)),
        receive_queued_bytes = .some(found.queued_bytes()),
        receive_buffer_bytes = .some(BUFFER_BYTES),
        unacknowledged_bytes = on_the_way,
        send_queued_bytes = on_the_way,
        send_buffer_bytes = .some(BUFFER_BYTES),
        dropped = if found.kind == .datagram { .some(found.dropped) } else { .none },
        round_trip = if found.kind == .stream {
            .some(wires.options.latency.start + wires.options.latency.end)
        } else {
            .none
        },
    };
};

const wire_pending_error := fn(network: *mut net.Network, socket: net.Socket) -> Result(void, net.Error) {
    let wires := wires_of(network);
    wires.world.schedule.step();
    let found := wires.socket(socket)!;
    wires.world.quietly(
        fn[wires, found]() {
            wires.advance();
            wires.settle(found);
        },
    );
    let held := found.error;
    found.error = .none;
    return if let .some(failure) := held { .error(failure) } else { .value(.{}) };
};

const wire_address := fn(network: *mut net.Network, socket: net.Socket) -> Result(net.Address, net.Error) {
    return wires_of(network).socket(socket)!.address;
};

const wire_set_no_delay := fn(network: *mut net.Network, socket: net.Socket, is_on: b8) -> Result(void, net.Error) {
    wires_of(network).socket(socket)!.is_no_delay = is_on;
};

const wire_socket_limit_raise := fn(network: *mut net.Network, wanted: u64) -> Result(u64, net.Error) {
    let wires := wires_of(network);
    wires.options.sockets_max = math.max(wires.options.sockets_max, math.min(wanted, SOCKETS_LIMIT_DEFAULT));
    return wires.options.sockets_max;
};

/// Sleeps until `look` finds something, `timeout` passes or a fault ends the wait.
const Wires.wait_for := fn(wires: *mut Wires, timeout: ?time.Duration, $look: fn() -> u64) -> Result(u64, net.Error) {
    let world := wires.world;
    switch world.cross(.network_wait, "a wait") {
        case .some(.wait_fails): { return .error(.failed(.{ operation = .wait, code = code.NO_MEMORY })); };
        case .some(.wait_interrupted): { return 0; };
        case _: {};
    }
    let end: u64 = if let .some(duration) := timeout {
        math.add_saturate(world.time.elapsed, convert.saturate(u64, duration.nanoseconds()))
    } else {
        u64.maximum
    };
    loop limit none {
        let found := world.quietly(
            fn[wires]() {
                wires.advance();
                return look();
            },
        );
        if found > 0 or world.time.elapsed >= end {
            return found;
        }
        let until := math.min(end, wires.next_change().or(u64.maximum));
        _ = world.schedule.block(wires.key(), if until == u64.maximum { .none } else { .some(until) });
    }
};

/// What of `ready` was asked for. The end of a socket is told whatever was asked.
const asked_of := fn(ready: net.Ready, interest: net.Interest) -> net.Ready {
    return .{
        readable = ready.readable and interest.readable,
        writable = ready.writable and interest.writable,
        closed = ready.closed,
    };
};

const is_empty := fn(ready: net.Ready) -> b8 {
    return not (ready.readable or ready.writable or ready.closed);
};

const wire_wait := fn(
    network: *mut net.Network,
    watches: Slice(*mut net.Watch),
    timeout: ?time.Duration,
) -> Result(u64, net.Error) {
    let wires := wires_of(network);
    return wires.wait_for(
        timeout,
        fn[wires, watches]() {
            let mut count: u64 = 0;
            for index in 0 .. watches.count {
                let watch := &mut watches[index];
                watch.ready = switch wires.socket(watch.socket) {
                    case .value(socket): { asked_of(wires.readiness(socket), watch.interest) };
                    case .error(_): { .{ closed = true } };
                };
                count += if is_empty(watch.ready) { 0 } else { 1 };
            }
            return count;
        },
    );
};

const watcher_of := fn(watcher: meta.Any) -> *mut Watcher {
    return worlds.state_of(Watcher, .some(watcher));
};

const wire_watcher_open := fn(network: *mut net.Network, capacity: u32) -> Result(meta.Any, net.Error) {
    let wires := wires_of(network);
    return wires.call(
        .network_watch,
        "a watcher",
        fn[wires, capacity](_) {
            let memory := &mut wires.world.memory;
            let watcher := worlds.kept(memory.push_uninitialized(Watcher, 1)).start;
            *watcher = .{ capacity, watched = .create(memory), positions = .create(memory) };
            return .value(meta.any(watcher));
        },
    );
};

const wire_watcher_close := fn(network: *mut net.Network, watcher: meta.Any) {
    let wires := wires_of(network);
    let closing := watcher_of(watcher);
    wires.world.schedule.step();
    closing.is_open = false;
    closing.watched.clear();
    closing.positions.clear();
    wires.changed();
};

const wire_watcher_condition := fn(_: *mut net.Network, watcher: meta.Any) -> net.WatcherCondition {
    let asked := watcher_of(watcher);
    return .{ backend = .simulated, watched = asked.watched.items.count, capacity = asked.capacity };
};

const wire_watcher_watch := fn(
    network: *mut net.Network,
    watcher: meta.Any,
    socket: net.Socket,
    key: u64,
    interest: net.Interest,
) -> Result(void, net.Error) {
    let wires := wires_of(network);
    let watching := watcher_of(watcher);
    return wires.call(
        .network_watch,
        "a watcher",
        fn[wires, watching, socket, key, interest](_) {
            _ = wires.socket(socket)!;
            if let .some(position) := watching.positions.get(socket.handle) {
                watching.watched[position] = .{ socket = socket.handle, key, interest };
                return .value(.{});
            }
            if watching.watched.items.count >= watching.capacity {
                return .error(.full);
            }
            worlds.kept(watching.positions.put(socket.handle, watching.watched.items.count));
            worlds.kept(watching.watched.push(.{ socket = socket.handle, key, interest }));
            return .value(.{});
        },
    );
};

const wire_watcher_unwatch := fn(network: *mut net.Network, watcher: meta.Any, socket: net.Socket) {
    wires_of(network).world.schedule.step();
    let watching := watcher_of(watcher);
    let .some(position) := watching.positions.remove(socket.handle) else {
        return;
    };
    // The last one takes its place.
    _ = watching.watched.remove_swap(position);
    if position < watching.watched.items.count {
        worlds.kept(watching.positions.put(watching.watched[position].socket, position));
    }
};

const wire_watcher_wait := fn(
    network: *mut net.Network,
    watcher: meta.Any,
    events: Slice(*mut net.Event),
    timeout: ?time.Duration,
) -> Result(u64, net.Error) {
    let wires := wires_of(network);
    let watching := watcher_of(watcher);
    return wires.wait_for(
        timeout,
        fn[wires, watching, events]() {
            let count := watching.watched.items.count;
            let mut found: u64 = 0;
            // From a drawn place, since no system promises an order, and past the room for events the rest wait.
            let first := if count > 0 { wires.world.jitter.below(count) } else { 0 };
            for step in 0 .. count {
                let watched := watching.watched[(first + step) % count];
                let socket := wires.sockets.items[watched.socket - 1];
                if found == events.count or not socket.is_open {
                    continue;
                }
                let ready := asked_of(wires.readiness(socket), watched.interest);
                if not is_empty(ready) {
                    events[found] = .{ key = watched.key, ready };
                    found += 1;
                }
            }
            return found;
        },
    );
};

const wire_lookup_start := fn(
    network: *mut net.Network,
    name: String,
    family: ?net.Family,
) -> Result(meta.Any, net.Error) {
    let wires := wires_of(network);
    return wires.call(
        .network_look_up,
        name,
        fn[wires, name, family](fault) {
            let lookup := worlds.kept(wires.world.memory.push_uninitialized(Lookup, 1)).start;
            let answer: Result(Slice(*net.Host), net.Error) = if fault == .some(.unresolved) {
                .error(.unresolved)
            } else {
                wires.name_hosts(name, family)
            };
            *lookup = .{ answer, ready_at = wires.arrival_draw() };
            return .value(meta.any(lookup));
        },
    );
};

/// Every host of `name`, in the order the options list them.
const Wires.name_hosts := fn(
    wires: *mut Wires,
    name: String,
    family: ?net.Family,
) -> Result(Slice(*net.Host), net.Error) {
    let mut found: net.Host[] = .create(&mut wires.world.memory);
    for entry in wires.options.names {
        if entry.name == name and family.or(entry.host.family()) == entry.host.family() {
            worlds.kept(found.push(entry.host));
        }
    }
    if found.items.count == 0 {
        if name != "localhost" {
            return .error(.unresolved);
        }
        worlds.kept(found.push(loopback(family.or(.v4))));
    }
    return .value(found.items);
};

const wire_lookup_poll := fn(
    network: *mut net.Network,
    request: meta.Any,
    hosts: Slice(*mut net.Host),
) -> Result(?u64, net.Error) {
    let wires := wires_of(network);
    let lookup := worlds.state_of(Lookup, .some(request));
    wires.world.schedule.step();
    if wires.world.time.elapsed < lookup.ready_at {
        // A caller that polls in a loop is what makes the time pass.
        wires.world.schedule.sleep(math.min(lookup.ready_at - wires.world.time.elapsed, POLL_NANOSECONDS));
        return .value(.none);
    }
    let answer := lookup.answer!;
    let count := math.min(answer.count, hosts.count);
    for index in 0 .. count {
        hosts[index] = answer[index];
    }
    return .value(.some(count));
};

/// What one empty poll of a lookup takes.
const POLL_NANOSECONDS: u64 = 1000;

const wire_lookup_close := fn(network: *mut net.Network, _: meta.Any) {
    wires_of(network).world.schedule.step();
};
