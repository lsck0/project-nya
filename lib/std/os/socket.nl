//! The system's sockets, the defaults of `net.Network`: Berkeley's calls on Linux and Android, Winsock on Windows. What
//! the hosts spell differently is `Native`, one table each, and everything they share is here.
scope socket;

const atomic := scope "std/atomic";
const bits := scope "std/bits";
const build := scope "std/build";
const convert := scope "std/convert";
const linux := scope "std/os/socket_linux";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const net := scope "std/net";
const slice := scope "std/slice";
const time := scope "std/time";
const windows := scope "std/os/socket_windows";

pub const Kind := enum {
    stream;
    datagram;
};

pub const Setting := enum {
    /// Whether an IPv6 socket refuses IPv4 peers.
    v6_only;
    receive_buffer;
    segment;
    no_delay;
    /// Picks the port of a bound source address at `connect`, per destination, where at `bind` it is unique per source.
    port_at_connect;
};

/// An address as every host here takes it, `sockaddr_in` and `sockaddr_in6` in one: IPv4's bytes lie where IPv6 has its
/// flow label, which is 0.
@c_layout
pub const SocketAddress := struct {
    family: u16 = 0;
    /// In network order.
    port: u16 = 0;
    v4: u8[4] = .{};
    v6: u8[16] = .{};
    zone: u32 = 0;
};

const KIND_STREAM: s32 = 1;
const FAMILY_V4: u16 = 2;
const V4_BYTES: u32 = 16;
const V6_BYTES: u32 = 28;
/// What an IPv4 address starts with inside an IPv6 one, `::ffff:1.2.3.4`.
const V4_MAPPED: u8[12] = .{ 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF };

/// One entry of `getaddrinfo`'s list. The C library of Linux puts the address before the canonical name, the others put
/// it after, and the name is never asked for.
@c_layout
pub const AddressInfo := struct {
    flags: s32 = 0;
    family: s32 = 0;
    kind: s32 = 0;
    protocol: s32 = 0;
    address_bytes: u32 = 0;
    first: ?*SocketAddress = .none;
    second: ?*SocketAddress = .none;
    next: ?*AddressInfo = .none;
};

/// The calls each host spells its own way. A handle is the host's own, never blocks and is not inherited by a child
/// process, and an error is the host's code.
pub const Native := struct {
    /// What the host numbers IPv6.
    family_v6: u16;

    open: fn(family: u16, kind: Kind) -> Result(u64, s32);
    close: fn(handle: u64);
    /// Makes the port the socket is about to bind its own, and one a restarted server gets again.
    claim: fn(handle: u64, kind: Kind);
    bind: fn(handle: u64, address: *SocketAddress, address_bytes: u32) -> Result(void, s32);
    listen: fn(handle: u64, backlog: u32) -> Result(void, s32);
    connect: fn(handle: u64, address: *SocketAddress, address_bytes: u32) -> Result(void, s32);
    accept: fn(handle: u64, from: *mut SocketAddress) -> Result(u64, s32);
    close_send: fn(handle: u64);

    send: fn(handle: u64, bytes: Slice(*u8)) -> Result(u64, s32);
    receive: fn(handle: u64, into: Slice(*mut u8)) -> Result(u64, s32);
    send_to: fn(handle: u64, bytes: Slice(*u8), to: *SocketAddress, address_bytes: u32) -> Result(u64, s32);
    receive_from: fn(handle: u64, into: Slice(*mut u8), from: *mut SocketAddress) -> Result(u64, s32);

    set_option: fn(handle: u64, option: Setting, value: s32) -> Result(void, s32);
    condition: fn(handle: u64) -> net.Condition;
    watcher_condition: fn(watcher: meta.Any) -> net.WatcherCondition;
    /// Takes the error the socket holds, 0 for none.
    pending_error: fn(handle: u64) -> Result(s32, s32);
    local_address: fn(handle: u64, out: *mut SocketAddress) -> Result(void, s32);
    socket_limit_raise: fn(wanted: u64) -> Result(u64, s32);

    wait: fn(watches: Slice(*mut net.Watch), timeout_milliseconds: s32) -> Result(u64, s32);
    watcher_open: fn(capacity: u32) -> Result(meta.Any, net.Error);
    watcher_close: fn(watcher: meta.Any);
    watcher_watch: fn(watcher: meta.Any, handle: u64, key: u64, interest: net.Interest) -> Result(void, net.Error);
    watcher_unwatch: fn(watcher: meta.Any, handle: u64);
    watcher_wait: fn(watcher: meta.Any, events: Slice(*mut net.Event), timeout: ?time.Duration) -> Result(u64, s32);

    /// Runs `lookup_run` on a thread nobody joins.
    lookup_run_detached: fn(lookup: *Lookup) -> Result(void, s32);
    address_info: fn(name: *u8, hints: *AddressInfo, out: *mut ?*AddressInfo) -> s32;
    address_info_free: fn(info: *AddressInfo);
    /// What the code `address_info` just answered means.
    lookup_error: fn(code: s32) -> net.Error;

    is_would_block: fn(code: s32) -> b8;
    error_from: fn(operation: net.Operation, code: s32) -> net.Error;
};

/// `.none` on a target without sockets, where every opening call fails and no handle exists for the others.
const host: ?Native = switch build.target.os {
    case .linux, .android: { .some(linux.native) };
    case .windows: { .some(windows.native) };
    case .web, .none: { .none };
};

const native_get := fn() -> Result(Native, net.Error) {
    let .some(native) := host else {
        return .error(.unsupported);
    };
    return native;
};

/// A socket's handle and a `net.Socket`, which is one higher, so 0 is free to mean none.
pub const handle_of := fn(socket: net.Socket) -> u64 {
    return socket.handle - 1;
};

const socket_of := fn(handle: u64, family: net.Family) -> net.Socket {
    return .{ handle = handle + 1, family };
};

/// Whole milliseconds as `poll` takes them, -1 being forever. Rounds up, so a wait never ends before its timeout, and
/// one past the largest, 24 days, ends early, which every wait may do.
pub const timeout_milliseconds := fn(timeout: ?time.Duration) -> s32 {
    let .some(duration) := timeout else {
        return -1;
    };
    let nanoseconds := duration.nanoseconds();
    if nanoseconds <= 0 {
        return 0;
    }
    return convert.saturate(s32, (convert.exact(u64, nanoseconds) + 999_999) / 1_000_000);
};

// Addresses.

/// `address` for a socket of `family`, and how many of its bytes the host reads. A socket that serves both families
/// takes an IPv4 peer only in IPv6's form.
const address_encode := fn(native: *Native, address: net.Address, family: net.Family) -> (SocketAddress, u32) {
    let port := bits.swap_bytes(address.port);
    switch address.host {
        case .v4(octets): {
            if family == .v4 {
                return (.{ family = FAMILY_V4, port, v4 = octets }, V4_BYTES);
            }
            let mut mapped: SocketAddress = .{ family = native.family_v6, port };
            for index in 0 .. mapped.v6.count {
                mapped.v6[index] = if index < 12 { V4_MAPPED[index] } else { octets[index - 12] };
            }
            return (mapped, V6_BYTES);
        };
        case .v6(.{ bytes, zone }): {
            return (.{ family = native.family_v6, port, v6 = bytes, zone }, V6_BYTES);
        };
    }
};

/// `.none` for an address of neither family. An IPv4 peer of an IPv6 socket comes back as the IPv4 address it has.
const address_decode := fn(native: *Native, encoded: *SocketAddress) -> ?net.Address {
    let port := bits.swap_bytes(encoded.port);
    if encoded.family == FAMILY_V4 {
        return .some(.{ host = .v4(encoded.v4), port });
    }
    if encoded.family != native.family_v6 {
        return .none;
    }
    if slice.equal(encoded.v6[..12], V4_MAPPED[..]) {
        let octets: u8[4] = .{ encoded.v6[12], encoded.v6[13], encoded.v6[14], encoded.v6[15] };
        return .some(.{ host = .v4(octets), port });
    }
    return .some(.{ host = .v6(.{ bytes = encoded.v6, zone = encoded.zone }), port });
};

/// The peer in an address of the host's own form, for a library that resolves names by itself.
pub const address_read := fn(encoded: *SocketAddress) -> ?net.Address {
    let native := host?;
    return address_decode(&native, encoded);
};

/// The host's own handle of a stream socket of `peer`'s family, not connected, for a library that connects by itself.
/// It never blocks, no child process inherits it, and whoever takes it closes it.
pub const stream_open := fn(peer: *SocketAddress) -> Result(u64, net.Error) {
    let native := native_get()!;
    return native.open(peer.family, .stream).map_error(fn[native](code) native.error_from(.connect, code));
};

const family_number := fn(native: *Native, family: net.Family) -> u16 {
    return switch family {
        case .v4: { FAMILY_V4 };
        case .v6: { native.family_v6 };
    };
};

// Opening and closing.

/// Opens a socket bound to `address`, or to every interface in both families where the host allows it.
const bound_open := fn(
    native: *Native,
    kind: Kind,
    host_wanted: ?net.Host,
    port: u16,
    operation: net.Operation,
) -> Result(net.Socket, net.Error) {
    // An address the caller named is bound in its own family only.
    if let .some(named) := host_wanted {
        return family_open(native, kind, .{ host = named, port }, operation);
    }

    // A host with IPv6 off, or one that keeps an IPv6 socket to IPv6, is still served over IPv4.
    if let .value(handle) := native.open(native.family_v6, kind) {
        if native.set_option(handle, .v6_only, 0) is .value(_) {
            return handle_bind(native, handle, kind, .{ host = net.Host.any_v6, port }, operation);
        }
        native.close(handle);
    }
    return family_open(native, kind, .{ host = net.Host.any_v4, port }, operation);
};

const family_open := fn(
    native: *Native,
    kind: Kind,
    address: net.Address,
    operation: net.Operation,
) -> Result(net.Socket, net.Error) {
    let family := family_number(native, address.host.family());
    let opened := native.open(family, kind);
    let handle := opened.map_error(fn[native, operation](code) native.error_from(operation, code))!;
    return handle_bind(native, handle, kind, address, operation);
};

/// Binds `handle` to `address`, closing it when that fails.
const handle_bind := fn(
    native: *Native,
    handle: u64,
    kind: Kind,
    address: net.Address,
    operation: net.Operation,
) -> Result(net.Socket, net.Error) {
    native.claim(handle, kind);
    let family := address.host.family();
    let (encoded, encoded_bytes) := address_encode(native, address, family);
    if let .error(code) := native.bind(handle, &encoded, encoded_bytes) {
        native.close(handle);
        return .error(native.error_from(operation, code));
    }
    return socket_of(handle, family);
};

pub const listen := fn(_: *mut net.Network, options: net.ListenOptions) -> Result(net.Socket, net.Error) {
    let native := native_get()!;
    let socket := bound_open(&native, .stream, options.host, options.port, .listen)!;
    if let .error(code) := native.listen(handle_of(socket), options.backlog) {
        native.close(handle_of(socket));
        return .error(native.error_from(.listen, code));
    }
    return socket;
};

pub const bind := fn(_: *mut net.Network, options: net.BindOptions) -> Result(net.Socket, net.Error) {
    let native := native_get()!;
    return bound_open(&native, .datagram, options.host, options.port, .bind);
};

pub const connect := fn(
    _: *mut net.Network,
    address: net.Address,
    options: net.ConnectOptions,
) -> Result(net.Socket, net.Error) {
    let native := native_get()!;
    let family := address.host.family();
    let opened := native.open(family_number(&native, family), .stream);
    let handle := opened.map_error(fn[native](code) native.error_from(.connect, code))!;
    if let .error(code) := handle_connect(&native, handle, address, options) {
        native.close(handle);
        return .error(native.error_from(.connect, code));
    }
    return socket_of(handle, family);
};

/// Starts `handle` connecting. Under way is not failed: the caller waits for the socket and asks what came of it.
const handle_connect := fn(
    native: *Native,
    handle: u64,
    address: net.Address,
    options: net.ConnectOptions,
) -> Result(void, s32) {
    let family := address.host.family();
    if let .some(buffer_bytes) := options.receive_buffer_bytes {
        native.set_option(handle, .receive_buffer, convert.saturate(s32, buffer_bytes))!;
    }
    if let .some(segment_bytes) := options.segment_bytes {
        native.set_option(handle, .segment, convert.saturate(s32, segment_bytes))!;
    }
    if let .some(from) := options.from {
        // Only a wish: a host without the option takes a port at `bind`.
        _ = native.set_option(handle, .port_at_connect, 1);
        let (local, local_bytes) := address_encode(native, .{ host = from, port = 0 }, family);
        native.bind(handle, &local, local_bytes)!;
    }

    let (remote, remote_bytes) := address_encode(native, address, family);
    if let .error(code) := native.connect(handle, &remote, remote_bytes) and not native.is_would_block(code) {
        return .error(code);
    }
};

pub const accept := fn(_: *mut net.Network, listener: net.Socket) -> Result(?(net.Socket, net.Address), net.Error) {
    let native := native_get()!;
    let mut encoded: SocketAddress = .{};
    let handle := switch native.accept(handle_of(listener), &mut encoded) {
        case .value(accepted): { accepted };
        case .error(code) if native.is_would_block(code): { return .none; };
        case .error(code): { return .error(native.error_from(.accept, code)); };
    };
    let .some(from) := address_decode(&native, &encoded) else {
        native.close(handle);
        return .error(.failed(.{ operation = .accept, code = 0 }));
    };
    return (socket_of(handle, listener.family), from);
};

pub const close := fn(_: *mut net.Network, socket: net.Socket) {
    if let .some(native) := host {
        native.close(handle_of(socket));
    }
};

pub const close_send := fn(_: *mut net.Network, socket: net.Socket) {
    if let .some(native) := host {
        native.close_send(handle_of(socket));
    }
};

// Moving bytes.

/// A count of bytes moved, `.none` where the host would have blocked.
const moved := fn(native: *Native, operation: net.Operation, result: Result(u64, s32)) -> Result(?u64, net.Error) {
    return switch result {
        case .value(count): { .value(.some(count)) };
        case .error(code) if native.is_would_block(code): { .value(.none) };
        case .error(code): { .error(native.error_from(operation, code)) };
    };
};

pub const send := fn(_: *mut net.Network, socket: net.Socket, bytes: Slice(*u8)) -> Result(?u64, net.Error) {
    let native := native_get()!;
    return moved(&native, .send, native.send(handle_of(socket), bytes));
};

pub const receive := fn(_: *mut net.Network, socket: net.Socket, into: Slice(*mut u8)) -> Result(?u64, net.Error)
requires into.count > 0
{
    let native := native_get()!;
    let count := moved(&native, .receive, native.receive(handle_of(socket), into))!;
    // No bytes on a stream is its end and nothing else.
    if count == .some(0) {
        return .error(.closed);
    }
    return count;
};

pub const send_to := fn(
    _: *mut net.Network,
    socket: net.Socket,
    to: net.Address,
    bytes: Slice(*u8),
) -> Result(b8, net.Error) {
    if socket.family == .v4 and to.host.family() == .v6 {
        return .error(.unreachable);
    }
    let native := native_get()!;
    let (encoded, encoded_bytes) := address_encode(&native, to, socket.family);
    let sent := moved(&native, .send, native.send_to(handle_of(socket), bytes, &encoded, encoded_bytes))!;
    let .some(count) := sent else {
        return false;
    };
    // A datagram the host took part of did not go out as the one it was.
    if count != bytes.count {
        return .error(.failed(.{ operation = .send, code = 0 }));
    }
    return true;
};

pub const receive_from := fn(
    _: *mut net.Network,
    socket: net.Socket,
    into: Slice(*mut u8),
) -> Result(?(u64, net.Address), net.Error) {
    let native := native_get()!;
    let mut encoded: SocketAddress = .{};
    let received := moved(&native, .receive, native.receive_from(handle_of(socket), into, &mut encoded))!;
    let .some(count) := received else {
        return .none;
    };
    let .some(from) := address_decode(&native, &encoded) else {
        return .error(.failed(.{ operation = .receive, code = 0 }));
    };
    return (count, from);
};

// Asking and setting.

pub const condition := fn(_: *mut net.Network, socket: net.Socket) -> net.Condition {
    let .some(native) := host else {
        return .{};
    };
    return native.condition(handle_of(socket));
};

pub const watcher_condition := fn(_: *mut net.Network, watcher: meta.Any) -> net.WatcherCondition {
    let .some(native) := host else {
        unreachable("a watcher on a target without sockets");
    };
    return native.watcher_condition(watcher);
};

pub const pending_error := fn(_: *mut net.Network, socket: net.Socket) -> Result(void, net.Error) {
    let native := native_get()!;
    let code := switch native.pending_error(handle_of(socket)) {
        case .value(held): { held };
        case .error(refused): { refused };
    };
    if code != 0 {
        return .error(native.error_from(.connect, code));
    }
};

pub const local_address := fn(_: *mut net.Network, socket: net.Socket) -> Result(net.Address, net.Error) {
    let native := native_get()!;
    let mut encoded: SocketAddress = .{};
    if let .error(code) := native.local_address(handle_of(socket), &mut encoded) {
        return .error(native.error_from(.configure, code));
    }
    return address_decode(&native, &encoded).or_error(.failed(.{ operation = .configure, code = 0 }));
};

pub const set_no_delay := fn(_: *mut net.Network, socket: net.Socket, is_on: b8) -> Result(void, net.Error) {
    let native := native_get()!;
    if let .error(code) := native.set_option(handle_of(socket), .no_delay, if is_on { 1 } else { 0 }) {
        return .error(native.error_from(.configure, code));
    }
};

pub const socket_limit_raise := fn(_: *mut net.Network, wanted: u64) -> Result(u64, net.Error) {
    let native := native_get()!;
    return native.socket_limit_raise(wanted).map_error(fn[native](code) native.error_from(.configure, code));
};

// Waiting.

pub const wait := fn(
    _: *mut net.Network,
    watches: Slice(*mut net.Watch),
    timeout: ?time.Duration,
) -> Result(u64, net.Error) {
    let native := native_get()!;
    if watches.count > net.WAIT_COUNT_MAX {
        return .error(.full);
    }
    let waited := native.wait(watches, timeout_milliseconds(timeout));
    return waited.map_error(fn[native](code) native.error_from(.wait, code));
};

pub const watcher_open := fn(_: *mut net.Network, capacity: u32) -> Result(meta.Any, net.Error) {
    let native := native_get()!;
    return native.watcher_open(capacity);
};

pub const watcher_close := fn(_: *mut net.Network, watcher: meta.Any) {
    if let .some(native) := host {
        native.watcher_close(watcher);
    }
};

pub const watcher_watch := fn(
    _: *mut net.Network,
    watcher: meta.Any,
    socket: net.Socket,
    key: u64,
    interest: net.Interest,
) -> Result(void, net.Error) {
    let native := native_get()!;
    return native.watcher_watch(watcher, handle_of(socket), key, interest);
};

pub const watcher_unwatch := fn(_: *mut net.Network, watcher: meta.Any, socket: net.Socket) {
    if let .some(native) := host {
        native.watcher_unwatch(watcher, handle_of(socket));
    }
};

pub const watcher_wait := fn(
    _: *mut net.Network,
    watcher: meta.Any,
    events: Slice(*mut net.Event),
    timeout: ?time.Duration,
) -> Result(u64, net.Error) {
    let native := native_get()!;
    let wanted := math.min(events.count, net.WATCHER_EVENTS_MAX);
    let waited := native.watcher_wait(watcher, events[..wanted], timeout);
    return waited.map_error(fn[native](code) native.error_from(.wait, code));
};

// Lookups. The host's resolver blocks for as long as its servers take, so each runs on a thread of its own that nobody
// waits for, and whichever of the thread and the caller lets go last frees what they share. A name nobody waits for any
// more still holds its thread until the servers answer, so the threads are counted and not the lookups.

/// Lives as long as the process, since a thread may end after the network that started it is gone.
@synchronizes
pub const Resolver := struct {
    running_count: atomic.Atomic(u32) = .{};
};

@synchronizes
pub const Lookup := struct {
    resolver: *Resolver;
    /// The name and the zero byte C ends it with.
    name: u8[net.NAME_BYTES_MAX + 1] = .{};
    family: ?net.Family;
    /// 1 once a thread asks, or the caller let go before one did.
    is_begun: atomic.Atomic(u32) = .{};
    /// How many of the two are done with it.
    released: atomic.Atomic(u32) = .{};
    /// 1 once `answer` and `hosts` are written.
    is_answered: atomic.Atomic(u32) = .{};
    /// How many of `hosts` were found.
    answer: Result(u64, net.Error) = .error(.unresolved);
    hosts: net.Host[net.LOOKUP_HOSTS_MAX] = meta.zero(net.Host[net.LOOKUP_HOSTS_MAX]);
};

@c_import(.{ library = "c", symbol = "malloc" })
const lookup_allocate: fn(bytes: u64) -> ?*mut Lookup;

@c_import(.{ library = "c", symbol = "free" })
const lookup_free: fn(lookup: *Lookup);

@c_import(.{ library = "c", symbol = "malloc" })
const resolver_allocate: fn(bytes: u64) -> ?*mut Resolver;

@c_import(.{ library = "c", symbol = "free" })
const resolver_free: fn(resolver: *Resolver);

const resolver_of := fn(network: *mut net.Network) -> Result(*Resolver, net.Error) {
    if let .some(made) := network.resolver.load(.acquire) {
        return made;
    }
    let made := resolver_allocate(meta.size_of(Resolver)).or_error(.out_of_memory)!;
    *made = .{};
    // Another thread may have made one meanwhile, and all count on one.
    if let .error(.some(other)) := network.resolver.compare_exchange(.none, .some(made), .acquire_release) {
        resolver_free(made);
        return other;
    }
    return made;
};

pub const lookup_start := fn(
    network: *mut net.Network,
    name: String,
    family: ?net.Family,
) -> Result(meta.Any, net.Error)
requires name.count <= net.NAME_BYTES_MAX
{
    let native := native_get()!;
    let resolver := resolver_of(network)!;
    let .some(lookup) := lookup_allocate(meta.size_of(Lookup)) else {
        return .error(.out_of_memory);
    };
    *lookup = .{ resolver, family };
    let bytes := name.bytes();
    for index in 0 .. bytes.count {
        lookup.name[index] = bytes[index];
    }

    if let .error(failure) := lookup_begin(&native, lookup) {
        lookup_free(lookup);
        return .error(failure);
    }
    if lookup.is_begun.load(.relaxed) == 0 {
        log.count("net.look_ups_queued", 1);
        log.debug("network lookup waits for others to end", .{ name, running = net.LOOKUPS_MAX });
    }
    return meta.any(lookup);
};

/// Asks for the name on a thread, unless one does or as many run as may.
const lookup_begin := fn(native: *Native, lookup: *Lookup) -> Result(void, net.Error) {
    if lookup.is_begun.exchange(1, .acquire_release) == 1 {
        return .value(.{});
    }
    if lookup.resolver.running_count.add(1, .relaxed) >= net.LOOKUPS_MAX {
        lookup.resolver.running_count.subtract(1, .relaxed);
        lookup.is_begun.store(0, .release);
        return .value(.{});
    }
    if let .error(code) := native.lookup_run_detached(lookup) {
        lookup.resolver.running_count.subtract(1, .relaxed);
        lookup.is_begun.store(0, .release);
        return .error(native.error_from(.look_up, code));
    }
};

pub const lookup_poll := fn(
    _: *mut net.Network,
    request: meta.Any,
    hosts: Slice(*mut net.Host),
) -> Result(?u64, net.Error) {
    let native := native_get()!;
    let lookup := lookup_from(request);
    if lookup.is_answered.load(.acquire) == 0 {
        if let .error(failure) := lookup_begin(&native, lookup) {
            // The caller does the thread's part, so each later poll answers the same.
            lookup.is_begun.store(1, .relaxed);
            lookup.answer = .error(failure);
            lookup.is_answered.store(1, .release);
            lookup_release(lookup);
            return .error(failure);
        }
        return .none;
    }
    let count := math.min(lookup.answer!, hosts.count);
    for index in 0 .. count {
        hosts[index] = lookup.hosts[index];
    }
    return .some(count);
};

pub const lookup_close := fn(_: *mut net.Network, request: meta.Any) {
    let lookup := lookup_from(request);
    if lookup.is_begun.exchange(1, .acquire_release) == 0 {
        // No thread has a part in it.
        lookup_free(lookup);
        return;
    }
    lookup_release(lookup);
};

const lookup_from := fn(request: meta.Any) -> *Lookup {
    let .some(lookup) := meta.cast(Lookup, request) else {
        unreachable("a lookup another network started");
    };
    return lookup;
};

const lookup_release := fn(lookup: *Lookup) {
    if lookup.released.add(1, .acquire_release) == 1 {
        lookup_free(lookup);
    }
};

/// What the thread of `lookup_run_detached` runs.
pub const lookup_run := fn(lookup: *Lookup) {
    if let .some(native) := host {
        lookup.answer = resolve(&native, lookup.name[..].start, lookup.family, lookup.hosts[..]);
    }
    lookup.resolver.running_count.subtract(1, .relaxed);
    lookup.is_answered.store(1, .release);
    lookup_release(lookup);
};

/// Writes the hosts of `name` in the order the host gives them, its preference, and returns how many.
const resolve := fn(
    native: *Native,
    name: *u8,
    family: ?net.Family,
    hosts: Slice(*mut net.Host),
) -> Result(u64, net.Error) {
    // One kind of socket, or the host answers every address once per kind.
    let mut hints: AddressInfo = .{ kind = KIND_STREAM };
    if let .some(wanted) := family {
        hints.family = family_number(native, wanted);
    }
    let mut list: ?*AddressInfo = .none;
    let code := native.address_info(name, &hints, &mut list);
    if code != 0 {
        return .error(native.lookup_error(code));
    }
    let .some(first) := list else {
        return .error(.unresolved);
    };
    defer native.address_info_free(first);

    let mut count: u64 = 0;
    let mut next: ?*AddressInfo = .some(first);
    while let .some(info) := next and count < hosts.count limit none {
        next = info.next;
        let encoded := if build.target.os == .linux { info.first } else { info.second };
        if let .some(bytes) := encoded and let .some(address) := address_decode(native, bytes) {
            hosts[count] = address.host;
            count += 1;
        }
    }
    return if count == 0 { .error(.unresolved) } else { .value(count) };
};
