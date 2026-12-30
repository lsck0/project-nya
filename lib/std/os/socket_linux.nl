//! What `std/os/socket` needs of Linux and Android.
scope socket_linux;

const atomic := scope "std/atomic";
const build := scope "std/build";
const convert := scope "std/convert";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const net := scope "std/net";
const ring := scope "std/os/socket_ring";
const socket := scope "std/os/socket";
const time := scope "std/time";

@c_import(.{ library = "c", symbol = "__errno_location" })
const error_location_linux: fn() -> *s32;

@c_import(.{ library = "c", symbol = "__errno" })
const error_location_android: fn() -> *s32;

@c_import(.{ library = "c", symbol = "socket" })
const socket_open: fn(family: s32, kind: s32, protocol: s32) -> s32;

@c_import(.{ library = "c", symbol = "close" })
const descriptor_close: fn(descriptor: s32) -> s32;

@c_import(.{ library = "c", symbol = "shutdown" })
const socket_shutdown: fn(descriptor: s32, how: s32) -> s32;

@c_import(.{ library = "c", symbol = "bind" })
const socket_bind: fn(descriptor: s32, address: *socket.SocketAddress, address_bytes: u32) -> s32;

@c_import(.{ library = "c", symbol = "listen" })
const socket_listen: fn(descriptor: s32, backlog: s32) -> s32;

@c_import(.{ library = "c", symbol = "connect" })
const socket_connect: fn(descriptor: s32, address: *socket.SocketAddress, address_bytes: u32) -> s32;

@c_import(.{ library = "c", symbol = "accept4" })
const socket_accept: fn(descriptor: s32, from: *mut socket.SocketAddress, from_bytes: *mut u32, flags: s32) -> s32;

@c_import(.{ library = "c", symbol = "send" })
const socket_send: fn(descriptor: s32, bytes: *u8, count: u64, flags: s32) -> s64;

@c_import(.{ library = "c", symbol = "recv" })
const socket_receive: fn(descriptor: s32, into: *mut u8, count: u64, flags: s32) -> s64;

@c_import(.{ library = "c", symbol = "sendto" })
const socket_send_to: fn(
    descriptor: s32,
    bytes: *u8,
    count: u64,
    flags: s32,
    to: *socket.SocketAddress,
    to_bytes: u32,
) -> s64;

@c_import(.{ library = "c", symbol = "recvfrom" })
const socket_receive_from: fn(
    descriptor: s32,
    into: *mut u8,
    count: u64,
    flags: s32,
    from: *mut socket.SocketAddress,
    from_bytes: *mut u32,
) -> s64;

@c_import(.{ library = "c", symbol = "setsockopt" })
const socket_option_set: fn(descriptor: s32, level: s32, name: s32, value: *s32, value_bytes: u32) -> s32;

@c_import(.{ library = "c", symbol = "getsockopt" })
const socket_option_get: fn(descriptor: s32, level: s32, name: s32, value: *mut s32, value_bytes: *mut u32) -> s32;

@c_import(.{ library = "c", symbol = "getsockname" })
const socket_name: fn(descriptor: s32, out: *mut socket.SocketAddress, out_bytes: *mut u32) -> s32;

@c_import(.{ library = "c", symbol = "getsockopt" })
const socket_words_get: fn(descriptor: s32, level: s32, name: s32, out: *mut u32, out_bytes: *mut u32) -> s32;

@c_import(.{ library = "c", symbol = "ioctl" })
const socket_control: fn(descriptor: s32, request: u64, out: *mut s32) -> s32;

@c_layout
const PollEntry := struct {
    descriptor: s32 = -1;
    interest: s16 = 0;
    ready: s16 = 0;
};

@c_import(.{ library = "c", symbol = "poll" })
const poll_wait: fn(entries: *mut PollEntry, count: u64, timeout_milliseconds: s32) -> s32;

@c_layout
const Limit := struct {
    current: u64 = 0;
    maximum: u64 = 0;
};

@c_import(.{ library = "c", symbol = "getrlimit" })
const limit_get: fn(resource: s32, out: *mut Limit) -> s32;

@c_import(.{ library = "c", symbol = "setrlimit" })
const limit_set: fn(resource: s32, wanted: *Limit) -> s32;

@c_import(.{ library = "c", symbol = "epoll_create1" })
const epoll_open: fn(flags: s32) -> s32;

@c_import(.{ library = "c", symbol = "epoll_ctl" })
const epoll_change: fn(epoll: s32, operation: s32, descriptor: s32, event: ?*u32) -> s32;

@c_import(.{ library = "c", symbol = "epoll_wait" })
const epoll_wait: fn(epoll: s32, events: *mut u32, count: s32, timeout_milliseconds: s32) -> s32;

@c_import(.{ library = "c", symbol = "malloc" })
const watcher_allocate: fn(bytes: u64) -> ?*mut Watcher;

@c_import(.{ library = "c", symbol = "free" })
const watcher_free: fn(watcher: *Watcher);

@c_import(.{ library = "c", symbol = "pthread_create" })
const thread_start: fn(
    out: *mut u64,
    attributes: ?*u8,
    run: c_fn(fn(lookup: *socket.Lookup) -> ?*u8),
    lookup: *socket.Lookup,
) -> s32;

@c_import(.{ library = "c", symbol = "pthread_detach" })
const thread_detach: fn(thread: u64) -> s32;

@c_import(.{ library = "c", symbol = "getaddrinfo" })
const address_info_get: fn(name: *u8, service: ?*u8, hints: *socket.AddressInfo, out: *mut ?*socket.AddressInfo) -> s32;

@c_import(.{ library = "c", symbol = "freeaddrinfo" })
const address_info_free: fn(info: *socket.AddressInfo);

const FLAGS_NONBLOCKING_AND_CLOSED_ON_EXEC: s32 = 0x80800;
/// A peer that hung up is an ordinary event, never a SIGPIPE.
const SEND_NO_SIGNAL: s32 = 0x4000;
const SHUTDOWN_SEND: s32 = 1;

const LEVEL_IP: s32 = 0;
const LEVEL_SOCKET: s32 = 1;
const LEVEL_TCP: s32 = 6;
const LEVEL_IPV6: s32 = 41;
const OPTION_REUSE_ADDRESS: s32 = 2;
const OPTION_ERROR: s32 = 4;

/// The bits `poll` and `epoll` share.
pub const READABLE: u32 = 0x1;
pub const WRITABLE: u32 = 0x4;
/// An error, a hang up and a descriptor that is not open.
pub const CLOSED: u32 = 0x8 | 0x10 | 0x20;

const ADDRESS_BYTES: u32 = 28;

const EPOLL_CLOSED_ON_EXEC: s32 = 0x80000;
const EPOLL_ADD: s32 = 1;
const EPOLL_REMOVE: s32 = 2;
const EPOLL_MODIFY: s32 = 3;

/// An `epoll_event` as words, its bits first and its key in the last two: the kernel packs it to 12 bytes on x86-64 and
/// nowhere else.
const EPOLL_EVENT_WORDS: u64 = if build.target.arch == .x86_64 { 3 } else { 4 };
const EPOLL_KEY_WORD: u64 = EPOLL_EVENT_WORDS - 2;

const LIMIT_DESCRIPTORS: s32 = 7;

const NO_ENTRY: s32 = 2;
pub const INTERRUPTED: s32 = 4;
pub const TRY_AGAIN: s32 = 11;
pub const OUT_OF_MEMORY: s32 = 12;
const ACCESS_DENIED: s32 = 13;
const EXISTS: s32 = 17;
/// The two limits on open files.
pub const FILES_OF_SYSTEM: s32 = 23;
pub const FILES_OF_PROCESS: s32 = 24;
const BROKEN_PIPE: s32 = 32;
const PROTOCOL_ERROR: s32 = 71;
const PROTOCOL_OPTION_MISSING: s32 = 92;
const OPERATION_UNSUPPORTED: s32 = 95;
const FAMILY_UNSUPPORTED: s32 = 97;
const ADDRESS_IN_USE: s32 = 98;
const NETWORK_DOWN: s32 = 100;
const NETWORK_UNREACHABLE: s32 = 101;
const CONNECTION_ABORTED: s32 = 103;
const CONNECTION_RESET: s32 = 104;
const BUFFERS_EXHAUSTED: s32 = 105;
const NOT_CONNECTED: s32 = 107;
const SHUT_DOWN: s32 = 108;
const CONNECTION_REFUSED: s32 = 111;
const HOST_DOWN: s32 = 112;
const HOST_UNREACHABLE: s32 = 113;
const IN_PROGRESS: s32 = 115;
const MACHINE_NOT_ON_NETWORK: s32 = 64;

pub const native: socket.Native = .{
    family_v6 = 10,
    open,
    close,
    claim,
    bind,
    listen,
    connect,
    accept,
    close_send,
    send,
    receive,
    send_to,
    receive_from,
    set_option,
    condition,
    watcher_condition,
    pending_error,
    local_address,
    socket_limit_raise,
    wait,
    watcher_open,
    watcher_close,
    watcher_watch,
    watcher_unwatch,
    watcher_wait,
    lookup_run_detached,
    address_info,
    address_info_free = info_free,
    lookup_error,
    is_would_block,
    error_from,
};

/// The code of the call that just failed.
pub const last_code := fn() -> s32 {
    return if build.target.os == .android { *error_location_android() } else { *error_location_linux() };
};

const descriptor_of := fn(handle: u64) -> s32 {
    return convert.exact(s32, handle);
};

/// What a call that answers a negative number for a failure moved or opened.
const counted := fn(answer: s64) -> Result(u64, s32) {
    if answer < 0 {
        return .error(last_code());
    }
    return convert.exact(u64, answer);
};

const done := fn(answer: s32) -> Result(void, s32) {
    if answer != 0 {
        return .error(last_code());
    }
};

/// Non-blocking and closed on exec in the call that makes it: setting either afterwards leaves a window in which a fork
/// on another thread inherits the socket, and with it the port.
const open := fn(family: u16, kind: socket.Kind) -> Result(u64, s32) {
    let number: s32 = switch kind {
        case .stream: { 1 };
        case .datagram: { 2 };
    };
    return counted(socket_open(family, number + FLAGS_NONBLOCKING_AND_CLOSED_ON_EXEC, 0));
};

const close := fn(handle: u64) {
    descriptor_close(descriptor_of(handle));
};

/// A stream only, whose port a restarted server otherwise waits out. On a datagram socket the option lets two live
/// sockets hold one port, and one takes the other's datagrams.
const claim := fn(handle: u64, kind: socket.Kind) {
    if kind == .stream {
        let on: s32 = 1;
        socket_option_set(descriptor_of(handle), LEVEL_SOCKET, OPTION_REUSE_ADDRESS, &on, 4);
    }
};

const bind := fn(handle: u64, address: *socket.SocketAddress, address_bytes: u32) -> Result(void, s32) {
    return done(socket_bind(descriptor_of(handle), address, address_bytes));
};

const listen := fn(handle: u64, backlog: u32) -> Result(void, s32) {
    return done(socket_listen(descriptor_of(handle), convert.saturate(s32, backlog)));
};

const connect := fn(handle: u64, address: *socket.SocketAddress, address_bytes: u32) -> Result(void, s32) {
    return done(socket_connect(descriptor_of(handle), address, address_bytes));
};

const accept := fn(handle: u64, from: *mut socket.SocketAddress) -> Result(u64, s32) {
    let mut from_bytes := ADDRESS_BYTES;
    let accepted :=
        socket_accept(descriptor_of(handle), from, &mut from_bytes, FLAGS_NONBLOCKING_AND_CLOSED_ON_EXEC);
    let .error(code) := counted(accepted) else {
        return convert.exact(u64, accepted);
    };
    // Linux hands `accept` the failure of a connection that broke before it was taken. The listener is fine, and nobody
    // is there.
    return .error(
        switch code {
            case CONNECTION_ABORTED, PROTOCOL_ERROR, PROTOCOL_OPTION_MISSING, OPERATION_UNSUPPORTED: { TRY_AGAIN };
            case NETWORK_DOWN, NETWORK_UNREACHABLE, HOST_DOWN, HOST_UNREACHABLE, MACHINE_NOT_ON_NETWORK: { TRY_AGAIN };
            case _: { code };
        },
    );
};

const close_send := fn(handle: u64) {
    socket_shutdown(descriptor_of(handle), SHUTDOWN_SEND);
};

const send := fn(handle: u64, bytes: Slice(*u8)) -> Result(u64, s32) {
    return counted(socket_send(descriptor_of(handle), bytes.start, bytes.count, SEND_NO_SIGNAL));
};

const receive := fn(handle: u64, into: Slice(*mut u8)) -> Result(u64, s32) {
    return counted(socket_receive(descriptor_of(handle), into.start, into.count, 0));
};

const send_to := fn(handle: u64, bytes: Slice(*u8), to: *socket.SocketAddress, address_bytes: u32) -> Result(u64, s32) {
    let descriptor := descriptor_of(handle);
    return counted(socket_send_to(descriptor, bytes.start, bytes.count, SEND_NO_SIGNAL, to, address_bytes));
};

const receive_from := fn(handle: u64, into: Slice(*mut u8), from: *mut socket.SocketAddress) -> Result(u64, s32) {
    let mut from_bytes := ADDRESS_BYTES;
    return counted(socket_receive_from(descriptor_of(handle), into.start, into.count, 0, from, &mut from_bytes));
};

const set_option := fn(handle: u64, option: socket.Setting, value: s32) -> Result(void, s32) {
    let (level, name): (s32, s32) = switch option {
        case .v6_only: { (LEVEL_IPV6, 26) };
        case .receive_buffer: { (LEVEL_SOCKET, 8) };
        case .segment: { (LEVEL_TCP, 2) };
        case .no_delay: { (LEVEL_TCP, 1) };
        case .port_at_connect: { (LEVEL_IP, 24) };
    };
    return done(socket_option_set(descriptor_of(handle), level, name, &value, 4));
};

const pending_error := fn(handle: u64) -> Result(s32, s32) {
    let mut code: s32 = 0;
    let mut code_bytes: u32 = 4;
    done(socket_option_get(descriptor_of(handle), LEVEL_SOCKET, OPTION_ERROR, &mut code, &mut code_bytes))!;
    return code;
};

const local_address := fn(handle: u64, out: *mut socket.SocketAddress) -> Result(void, s32) {
    let mut out_bytes := ADDRESS_BYTES;
    return done(socket_name(descriptor_of(handle), out, &mut out_bytes));
};

const REQUEST_UNREAD: u64 = 0x541B;
const REQUEST_UNACKNOWLEDGED: u64 = 0x5411;

/// `SO_MEMINFO`'s words: what the queues take, the two buffers' sizes, and last what was dropped. A datagram socket
/// counts what it sends as handed over, a stream as queued.
const OPTION_MEMORY: s32 = 55;
const MEMORY_RECEIVE_QUEUED: u64 = 0;
const MEMORY_RECEIVE_BUFFER: u64 = 1;
const MEMORY_SEND_HANDED_OVER: u64 = 2;
const MEMORY_SEND_BUFFER: u64 = 3;
const MEMORY_SEND_QUEUED: u64 = 5;
const MEMORY_DROPPED: u64 = 8;

/// `tcp_info` as words, its first byte the state. A listener keeps its queue of connections where others count
/// segments.
const OPTION_TCP_INFO: s32 = 11;
const TCP_UNACKNOWLEDGED: u64 = 6;
const TCP_SELECTIVELY_ACKNOWLEDGED: u64 = 7;
const TCP_ROUND_TRIP_MICROSECONDS: u64 = 17;
const TCP_RETRANSMITTED: u64 = 25;
const TCP_WORDS: u64 = 26;
const TCP_STATE_LISTENING: u32 = 10;

const queue_bytes := fn(descriptor: s32, request: u64) -> ?u64 {
    let mut count: s32 = 0;
    if socket_control(descriptor, request, &mut count) != 0 {
        return .none;
    }
    return convert.saturate(u64, count);
};

const condition := fn(handle: u64) -> net.Condition {
    let descriptor := descriptor_of(handle);
    let mut answer: net.Condition = .{
        unread_bytes = queue_bytes(descriptor, REQUEST_UNREAD),
        unacknowledged_bytes = queue_bytes(descriptor, REQUEST_UNACKNOWLEDGED),
    };

    // A kernel older than a word leaves it out and says so in the size.
    let mut memory: u32[9] = .{};
    let mut memory_bytes: u32 = 36;
    let memory_answer :=
        socket_words_get(descriptor, LEVEL_SOCKET, OPTION_MEMORY, memory[..].start, &mut memory_bytes);
    if memory_answer == 0 and memory_bytes == 36 {
        answer.receive_buffer_bytes = u64.(memory[MEMORY_RECEIVE_BUFFER]);
        answer.send_buffer_bytes = u64.(memory[MEMORY_SEND_BUFFER]);
        answer.send_queued_bytes = u64.(math.max(memory[MEMORY_SEND_HANDED_OVER], memory[MEMORY_SEND_QUEUED]));
        answer.receive_queued_bytes = u64.(memory[MEMORY_RECEIVE_QUEUED]);
        answer.dropped = u64.(memory[MEMORY_DROPPED]);
    }

    let mut transport: u32[TCP_WORDS] = .{};
    let mut transport_bytes: u32 = 104;
    let transport_answer :=
        socket_words_get(descriptor, LEVEL_TCP, OPTION_TCP_INFO, transport[..].start, &mut transport_bytes);
    if transport_answer != 0 or transport_bytes < 104 {
        return answer;
    }
    if (transport[0] & 0xFF) == TCP_STATE_LISTENING {
        answer.accept_waiting = u64.(transport[TCP_UNACKNOWLEDGED]);
        answer.accept_waiting_max = u64.(transport[TCP_SELECTIVELY_ACKNOWLEDGED]);
        return answer;
    }
    answer.round_trip = time.microseconds(transport[TCP_ROUND_TRIP_MICROSECONDS]);
    answer.retransmitted = u64.(transport[TCP_RETRANSMITTED]);
    return answer;
};

const socket_limit_raise := fn(wanted: u64) -> Result(u64, s32) {
    let mut held: Limit = .{};
    done(limit_get(LIMIT_DESCRIPTORS, &mut held))!;
    if held.current < wanted {
        held.current = math.min(held.maximum, wanted);
        done(limit_set(LIMIT_DESCRIPTORS, &held))!;
    }
    return math.min(held.current, wanted);
};

const bits_of := fn(interest: net.Interest) -> u32 {
    let readable := if interest.readable { READABLE } else { 0 };
    let writable := if interest.writable { WRITABLE } else { 0 };
    return readable | writable;
};

pub const ready_of := fn(found: u32) -> net.Ready {
    return .{ readable = (found & READABLE) != 0, writable = (found & WRITABLE) != 0, closed = (found & CLOSED) != 0 };
};

const wait := fn(watches: Slice(*mut net.Watch), timeout_milliseconds: s32) -> Result(u64, s32) {
    // Only the first `watches.count` entries are written, and the rest of the room never is.
    let mut room := meta.unwritten(meta.storage(PollEntry, net.WAIT_COUNT_MAX));
    let entries := meta.storage_start(&mut room);
    for index in 0 .. watches.count {
        let watch := &mut watches[index];
        watch.ready = .{};
        *meta.element(entries, index) = .{
            descriptor = descriptor_of(socket.handle_of(watch.socket)),
            interest = convert.exact(s16, bits_of(watch.interest)),
        };
    }

    let answer := poll_wait(entries, watches.count, timeout_milliseconds);
    let count := early_as_none(answer)!;
    if count > 0 {
        for index in 0 .. watches.count {
            watches[index].ready = ready_of(convert.exact(u32, meta.element(entries, index).ready));
        }
    }
    return count;
};

/// The count a wait answered, a signal that ended it being a timeout that came early.
const early_as_none := fn(answer: s32) -> Result(u64, s32) {
    if answer < 0 and last_code() == INTERRUPTED {
        return 0;
    }
    return counted(answer);
};

/// Over io_uring where the kernel gives one, over epoll otherwise.
@synchronizes
const Watcher := struct {
    capacity: u32;
    kept: union {
        ring: ring.Ring;
        epoll: struct {
            descriptor: s32;
            count: atomic.Atomic(u32) = .{};
        };
    };
};

const watcher_from := fn(watcher: meta.Any) -> *Watcher {
    let .some(found) := meta.cast(Watcher, watcher) else {
        unreachable("a watcher another network opened");
    };
    return found;
};

const watcher_open := fn(capacity: u32) -> Result(meta.Any, net.Error) {
    let .some(watcher) := watcher_allocate(meta.size_of(Watcher)) else {
        return .error(.out_of_memory);
    };
    switch ring.open(capacity, descriptors_most()) {
        case .value(opened): {
            *watcher = .{ capacity, kept = .ring(opened) };
            return meta.any(watcher);
        };
        case .error(.unsupported): { log.info("the system offers no io_uring, a watcher waits through epoll"); };
        case .error(.exhausted(code)): {
            log.warn("the system refused an io_uring for resources, a watcher waits through epoll", .{ code });
        };
    }

    let descriptor := epoll_open(EPOLL_CLOSED_ON_EXEC);
    if descriptor < 0 {
        let code := last_code();
        watcher_free(watcher);
        return .error(error_from(.watch, code));
    }
    *watcher = .{ capacity, kept = .epoll(.{ descriptor }) };
    return meta.any(watcher);
};

/// One past the highest descriptor the process can ever hold, `.none` where nothing bounds it.
const descriptors_most := fn() -> ?u64 {
    let mut held: Limit = .{};
    if limit_get(LIMIT_DESCRIPTORS, &mut held) != 0 or held.maximum == u64.maximum {
        return .none;
    }
    return held.maximum;
};

const watcher_condition := fn(watcher: meta.Any) -> net.WatcherCondition {
    let state := watcher_from(watcher);
    return switch &state.kept {
        case .ring(kept): { .{ backend = .io_uring, watched = kept.watched_count(), capacity = state.capacity } };
        case .epoll(epoll): {
            .{ backend = .epoll, watched = epoll.count.load(.relaxed), capacity = state.capacity }
        };
    };
};

const watcher_close := fn(watcher: meta.Any) {
    let state := watcher_from(watcher);
    switch &state.kept {
        case .ring(kept): { kept.close(); };
        case .epoll(epoll): { descriptor_close(epoll.descriptor); };
    }
    watcher_free(state);
};

const watcher_watch := fn(watcher: meta.Any, handle: u64, key: u64, interest: net.Interest) -> Result(void, net.Error) {
    let state := watcher_from(watcher);
    let wanted := bits_of(interest);
    let epoll := switch &state.kept {
        case .ring(kept): { return kept.watch(handle, key, wanted); };
        case .epoll(kept): { kept };
    };

    let mut event: u32[4] = .{};
    event[0] = wanted;
    event[EPOLL_KEY_WORD] = convert.truncate(u32, key);
    event[EPOLL_KEY_WORD + 1] = convert.truncate(u32, key >> 32);

    // The place is taken before the socket goes in, so two threads never pass the capacity together.
    let has_room := epoll.count.add(1, .relaxed) < state.capacity;
    if has_room and epoll_change(epoll.descriptor, EPOLL_ADD, descriptor_of(handle), .some(event[..].start)) == 0 {
        return .value(.{});
    }
    let refusal := if has_room { last_code() } else { EXISTS };
    epoll.count.subtract(1, .relaxed);
    if refusal != EXISTS {
        return .error(error_from(.watch, refusal));
    }

    if epoll_change(epoll.descriptor, EPOLL_MODIFY, descriptor_of(handle), .some(event[..].start)) != 0 {
        let code := last_code();
        return .error(if code == NO_ENTRY and not has_room { .full } else { error_from(.watch, code) });
    }
};

const watcher_unwatch := fn(watcher: meta.Any, handle: u64) {
    switch &watcher_from(watcher).kept {
        case .ring(kept): { kept.unwatch(handle); };
        case .epoll(epoll): {
            // One never watched is refused, and is no matter.
            if epoll_change(epoll.descriptor, EPOLL_REMOVE, descriptor_of(handle), .none) == 0 {
                epoll.count.subtract(1, .relaxed);
            }
        };
    }
};

const watcher_wait := fn(
    watcher: meta.Any,
    events: Slice(*mut net.Event),
    timeout: ?time.Duration,
) -> Result(u64, s32) {
    let epoll := switch &watcher_from(watcher).kept {
        case .ring(kept): { return kept.wait(events, timeout); };
        case .epoll(kept): { kept };
    };

    // The system writes the first `count` events, and the rest of the room is never touched.
    let mut room := meta.unwritten(meta.storage(u32, net.WATCHER_EVENTS_MAX * EPOLL_EVENT_WORDS));
    let found := meta.storage_start(&mut room);
    let wanted := convert.exact(s32, events.count);
    let milliseconds := socket.timeout_milliseconds(timeout);
    let count := early_as_none(epoll_wait(epoll.descriptor, found, wanted, milliseconds))!;
    for index in 0 .. count {
        let first := index * EPOLL_EVENT_WORDS;
        let key_word := first + EPOLL_KEY_WORD;
        let key := (u64.(*meta.element(found, key_word + 1)) << 32) | *meta.element(found, key_word);
        events[index] = .{ key, ready = ready_of(*meta.element(found, first)) };
    }
    return count;
};

@c_export("nya_socket_lookup_run")
const lookup_entry := fn(lookup: *socket.Lookup) -> ?*u8 {
    socket.lookup_run(lookup);
    return .none;
};

const lookup_run_detached := fn(lookup: *socket.Lookup) -> Result(void, s32) {
    let mut thread: u64 = 0;
    // The thread calls answer their code instead of leaving it.
    let code := thread_start(&mut thread, .none, lookup_entry, lookup);
    if code != 0 {
        return .error(code);
    }
    thread_detach(thread);
};

const address_info := fn(name: *u8, hints: *socket.AddressInfo, out: *mut ?*socket.AddressInfo) -> s32 {
    return address_info_get(name, .none, hints, out);
};

const info_free := fn(info: *socket.AddressInfo) {
    address_info_free(info);
};

/// The resolver's codes. The two libraries number them apart, Android's above zero.
const Resolver := struct {
    /// No such name, no address, none in the family, and a family the host has not.
    unresolved: s32[4];
    out_of_memory: s32;
    /// The system failed it, and the code of that is left where any call leaves one.
    system: s32;
};
const RESOLVER: Resolver = if build.target.os == .android {
    .{ unresolved = .{ 8, 7, 1, 5 }, out_of_memory = 6, system = 11 }
} else {
    .{ unresolved = .{ -2, -5, -9, -6 }, out_of_memory = -10, system = -11 }
};

const lookup_error := fn(code: s32) -> net.Error {
    if code == RESOLVER.system {
        let system_code := last_code();
        return switch error_from(.look_up, system_code) {
            case .exhausted: { .exhausted };
            case .out_of_memory: { .out_of_memory };
            // `.refused` would speak of the host looked for, and this is the way to the name servers.
            case _: { .failed(.{ operation = .look_up, code = system_code }) };
        };
    }
    if code == RESOLVER.out_of_memory {
        return .out_of_memory;
    }
    for unresolved in RESOLVER.unresolved {
        if code == unresolved {
            return .unresolved;
        }
    }
    return .failed(.{ operation = .look_up, code = if code > 0 { -code } else { code } });
};

const is_would_block := fn(code: s32) -> b8 {
    return code == TRY_AGAIN or code == IN_PROGRESS;
};

const error_from := fn(operation: net.Operation, code: s32) -> net.Error {
    return switch code {
        case BROKEN_PIPE, NOT_CONNECTED, SHUT_DOWN: { .closed };
        case CONNECTION_RESET: { .reset };
        case CONNECTION_REFUSED: { .refused };
        case ADDRESS_IN_USE: { .in_use };
        case ACCESS_DENIED: { .denied };
        case NETWORK_UNREACHABLE, HOST_UNREACHABLE, FAMILY_UNSUPPORTED: { .unreachable };
        case FILES_OF_SYSTEM, FILES_OF_PROCESS: { .exhausted };
        case OUT_OF_MEMORY, BUFFERS_EXHAUSTED: { .out_of_memory };
        case _: { .failed(.{ operation, code }) };
    };
};
