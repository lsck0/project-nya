//! What `std/os/socket` needs of Windows, over Winsock 2.2. The oldest Windows it supports is 10 2004, build 19041.
scope socket_windows;

const build := scope "std/build";
const convert := scope "std/convert";
const log := scope "std/log";
const meta := scope "std/meta";
const net := scope "std/net";
const socket := scope "std/os/socket";
const thread := scope "std/thread";
const time := scope "std/time";

@c_import(.{ library = "ws2_32", symbol = "WSAStartup" })
const winsock_start: fn(version: u16, out: *mut u64) -> s32;

@c_import(.{ library = "ws2_32", symbol = "WSAGetLastError" })
const last_code: fn() -> s32;

@c_import(.{ library = "ws2_32", symbol = "socket" })
const socket_open: fn(family: s32, kind: s32, protocol: s32) -> u64;

@c_import(.{ library = "ws2_32", symbol = "closesocket" })
const socket_close: fn(handle: u64) -> s32;

@c_import(.{ library = "ws2_32", symbol = "shutdown" })
const socket_shutdown: fn(handle: u64, how: s32) -> s32;

@c_import(.{ library = "ws2_32", symbol = "ioctlsocket" })
const socket_control: fn(handle: u64, command: s32, value: *mut u32) -> s32;

@c_import(.{ library = "ws2_32", symbol = "WSAIoctl" })
const socket_control_extended: fn(
    handle: u64,
    command: u32,
    into: *u32,
    into_bytes: u32,
    out: ?*mut u8,
    out_bytes: u32,
    written_bytes: *mut u32,
    overlapped: ?*mut u8,
    completion: ?*u8,
) -> s32;

@c_import(.{ library = "ws2_32", symbol = "bind" })
const socket_bind: fn(handle: u64, address: *socket.SocketAddress, address_bytes: s32) -> s32;

@c_import(.{ library = "ws2_32", symbol = "listen" })
const socket_listen: fn(handle: u64, backlog: s32) -> s32;

@c_import(.{ library = "ws2_32", symbol = "connect" })
const socket_connect: fn(handle: u64, address: *socket.SocketAddress, address_bytes: s32) -> s32;

@c_import(.{ library = "ws2_32", symbol = "accept" })
const socket_accept: fn(handle: u64, from: *mut socket.SocketAddress, from_bytes: *mut s32) -> u64;

@c_import(.{ library = "ws2_32", symbol = "send" })
const socket_send: fn(handle: u64, bytes: *u8, count: s32, flags: s32) -> s32;

@c_import(.{ library = "ws2_32", symbol = "recv" })
const socket_receive: fn(handle: u64, into: *mut u8, count: s32, flags: s32) -> s32;

@c_import(.{ library = "ws2_32", symbol = "sendto" })
const socket_send_to: fn(
    handle: u64,
    bytes: *u8,
    count: s32,
    flags: s32,
    to: *socket.SocketAddress,
    to_bytes: s32,
) -> s32;

@c_import(.{ library = "ws2_32", symbol = "recvfrom" })
const socket_receive_from: fn(
    handle: u64,
    into: *mut u8,
    count: s32,
    flags: s32,
    from: *mut socket.SocketAddress,
    from_bytes: *mut s32,
) -> s32;

@c_import(.{ library = "ws2_32", symbol = "setsockopt" })
const socket_option_set: fn(handle: u64, level: s32, name: s32, value: *s32, value_bytes: s32) -> s32;

@c_import(.{ library = "ws2_32", symbol = "getsockopt" })
const socket_option_get: fn(handle: u64, level: s32, name: s32, value: *mut s32, value_bytes: *mut s32) -> s32;

@c_import(.{ library = "ws2_32", symbol = "getsockname" })
const socket_name: fn(handle: u64, out: *mut socket.SocketAddress, out_bytes: *mut s32) -> s32;

@c_import(.{ library = "ntdll", symbol = "RtlGetVersion" })
const system_version_get: fn(out: *mut u32) -> s32;

@c_import(.{ library = "ws2_32", symbol = "WSAIoctl" })
const transport_info_get: fn(
    handle: u64,
    command: u32,
    version: *u32,
    version_bytes: u32,
    out: *mut u32,
    out_bytes: u32,
    written_bytes: *mut u32,
    overlapped: ?*mut u8,
    completion: ?*u8,
) -> s32;

@c_layout
const PollEntry := struct {
    handle: u64 = HANDLE_NONE;
    interest: s16 = 0;
    ready: s16 = 0;
};

@c_import(.{ library = "ws2_32", symbol = "WSAPoll" })
const poll_wait: fn(entries: *mut PollEntry, count: u32, timeout_milliseconds: s32) -> s32;

@c_import(.{ library = "ws2_32", symbol = "getaddrinfo" })
const address_info_get: fn(name: *u8, service: ?*u8, hints: *socket.AddressInfo, out: *mut ?*socket.AddressInfo) -> s32;

@c_import(.{ library = "ws2_32", symbol = "freeaddrinfo" })
const address_info_free: fn(info: *socket.AddressInfo);

@c_import(.{ library = "kernel32", symbol = "SetHandleInformation" })
const handle_flags_set: fn(handle: u64, mask: u32, flags: u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "Sleep" })
const sleep: fn(milliseconds: u32);

@c_import(.{ library = "kernel32", symbol = "CreateThread" })
const thread_start: fn(
    security: ?*u8,
    stack_bytes: u64,
    run: c_fn(fn(lookup: *socket.Lookup) -> u32),
    lookup: *socket.Lookup,
    flags: u32,
    id: ?*mut u32,
) -> u64;

@c_import(.{ library = "kernel32", symbol = "CloseHandle" })
const handle_close: fn(handle: u64) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetLastError" })
const last_system_code: fn() -> u32;

@c_import(.{ library = "c", symbol = "malloc" })
const watcher_allocate: fn(bytes: u64) -> ?*mut Watcher;

@c_import(.{ library = "c", symbol = "free" })
const watcher_free: fn(watcher: *Watcher);

@c_import(.{ library = "c", symbol = "malloc" })
const entries_allocate: fn(bytes: u64) -> ?*mut Entry;

@c_import(.{ library = "c", symbol = "free" })
const entries_free: fn(entries: *mut Entry);

@c_import(.{ library = "c", symbol = "malloc" })
const polled_allocate: fn(bytes: u64) -> ?*mut PollEntry;

@c_import(.{ library = "c", symbol = "free" })
const polled_free: fn(polled: *mut PollEntry);

@c_import(.{ library = "c", symbol = "calloc" })
const places_allocate: fn(count: u64, bytes: u64) -> ?*mut u32;

@c_import(.{ library = "c", symbol = "free" })
const places_free: fn(places: *mut u32);

const HANDLE_NONE: u64 = u64.maximum;
const HANDLE_INHERITED: u32 = 1;
const SHUTDOWN_SEND: s32 = 1;
/// `FIONBIO`, a command whose top bit is set.
const CONTROL_NONBLOCKING: s32 = -0x7FFB_9982;
/// `SIO_UDP_CONNRESET`.
const CONTROL_DATAGRAM_RESET: u32 = 0x9800_000C;

const LEVEL_TCP: s32 = 6;
const LEVEL_IPV6: s32 = 41;
const LEVEL_SOCKET: s32 = 0xFFFF;
const OPTION_EXCLUSIVE_ADDRESS: s32 = -5;
const OPTION_ERROR: s32 = 0x1007;
const OPTION_SEND_BUFFER: s32 = 0x1001;
const OPTION_RECEIVE_BUFFER: s32 = 0x1002;

/// The poll bits of normal data. `WSAPoll` refuses the whole call for the portable ones.
const READABLE: u32 = 0x100;
const WRITABLE: u32 = 0x10;
const CLOSED: u32 = 0x1 | 0x2 | 0x4;

const ADDRESS_BYTES: s32 = 28;
const FAMILY_V4: u16 = 2;
const ADDRESS_V4_BYTES: u32 = 16;
/// Windows 10 2004, the oldest these sockets support: before it `WSAPoll` says nothing of a connection that failed.
const BUILD_MIN: u32 = 19041;
const SLEEP_FOREVER: u32 = u32.maximum;

const OUT_OF_MEMORY: s32 = 8;
const ACCESS_DENIED: s32 = 10013;
const SOCKETS_EXHAUSTED: s32 = 10024;
const WOULD_BLOCK: s32 = 10035;
const IN_PROGRESS: s32 = 10036;
const ALREADY: s32 = 10037;
const MESSAGE_TOO_LONG: s32 = 10040;
const FAMILY_UNSUPPORTED: s32 = 10047;
const ADDRESS_IN_USE: s32 = 10048;
const NETWORK_UNREACHABLE: s32 = 10051;
const CONNECTION_ABORTED: s32 = 10053;
const CONNECTION_RESET: s32 = 10054;
const BUFFERS_EXHAUSTED: s32 = 10055;
const NOT_CONNECTED: s32 = 10057;
const SHUT_DOWN: s32 = 10058;
const CONNECTION_REFUSED: s32 = 10061;
const HOST_UNREACHABLE: s32 = 10065;
const HOST_NOT_FOUND: s32 = 11001;
const NO_DATA: s32 = 11004;

pub const native: socket.Native = .{
    family_v6 = 23,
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

/// Winsock is loaded before `main` and never unloaded: a lookup still running at the exit would lose it. Where loading
/// fails, every call says so with its own code.
#program.Startup
const winsock_load := fn() {
    if build.target.os == .windows {
        // `WSADATA` is 408 bytes nothing here reads.
        let mut description: u64[51] = .{};
        let refusal := winsock_start(0x0202, description[..].start);
        if refusal != 0 {
            log.error("Winsock did not load, and every socket will fail", .{ code = refusal });
        }

        // `OSVERSIONINFOW`: its own size first, the build in the fourth word.
        let mut version: u32[69] = .{};
        version[0] = 276;
        if system_version_get(version[..].start) == 0 and version[3] < BUILD_MIN {
            log.error(
                "Windows is too old, a wait never reports a failed connect",
                .{ build = version[3], needed = BUILD_MIN },
            );
        }
    }
};

const done := fn(answer: s32) -> Result(void, s32) {
    if answer != 0 {
        return .error(last_code());
    }
};

const counted := fn(answer: s32) -> Result(u64, s32) {
    if answer < 0 {
        return .error(last_code());
    }
    return convert.exact(u64, answer);
};

/// Makes a fresh socket non-blocking and keeps it from child processes, where it would hold its port after the server
/// is gone. Closed when it cannot be done.
const prepare := fn(handle: u64) -> Result(u64, s32) {
    if handle == HANDLE_NONE {
        return .error(last_code());
    }
    let mut on: u32 = 1;
    if let .error(code) := done(socket_control(handle, CONTROL_NONBLOCKING, &mut on)) {
        close(handle);
        return .error(code);
    }
    handle_flags_set(handle, HANDLE_INHERITED, 0);
    return handle;
};

const open := fn(family: u16, kind: socket.Kind) -> Result(u64, s32) {
    let number: s32 = switch kind {
        case .stream: { 1 };
        case .datagram: { 2 };
    };
    let handle := prepare(socket_open(family, number, 0))!;
    if kind == .datagram {
        // Otherwise the read after a datagram somebody refused fails, and one lost peer takes a server down.
        let off: u32 = 0;
        let mut written_bytes: u32 = 0;
        socket_control_extended(handle, CONTROL_DATAGRAM_RESET, &off, 4, .none, 0, &mut written_bytes, .none, .none);
    }
    return handle;
};

const close := fn(handle: u64) {
    socket_close(handle);
};

/// What Linux calls reuse lets another process here steal the port, so it is kept exclusive. A restarted server binds
/// all the same.
const claim := fn(handle: u64, _: socket.Kind) {
    let on: s32 = 1;
    socket_option_set(handle, LEVEL_SOCKET, OPTION_EXCLUSIVE_ADDRESS, &on, 4);
};

const bind := fn(handle: u64, address: *socket.SocketAddress, address_bytes: u32) -> Result(void, s32) {
    return done(socket_bind(handle, address, convert.exact(s32, address_bytes)));
};

const listen := fn(handle: u64, backlog: u32) -> Result(void, s32) {
    return done(socket_listen(handle, convert.saturate(s32, backlog)));
};

const connect := fn(handle: u64, address: *socket.SocketAddress, address_bytes: u32) -> Result(void, s32) {
    return done(socket_connect(handle, address, convert.exact(s32, address_bytes)));
};

const accept := fn(handle: u64, from: *mut socket.SocketAddress) -> Result(u64, s32) {
    let mut from_bytes := ADDRESS_BYTES;
    let accepted := socket_accept(handle, from, &mut from_bytes);
    // A connection that broke before it was taken is nobody there.
    if accepted == HANDLE_NONE and last_code() == CONNECTION_RESET {
        return .error(WOULD_BLOCK);
    }
    return prepare(accepted);
};

const close_send := fn(handle: u64) {
    socket_shutdown(handle, SHUTDOWN_SEND);
};

const send := fn(handle: u64, bytes: Slice(*u8)) -> Result(u64, s32) {
    return counted(socket_send(handle, bytes.start, convert.saturate(s32, bytes.count), 0));
};

const receive := fn(handle: u64, into: Slice(*mut u8)) -> Result(u64, s32) {
    return counted(socket_receive(handle, into.start, convert.saturate(s32, into.count), 0));
};

const send_to := fn(handle: u64, bytes: Slice(*u8), to: *socket.SocketAddress, address_bytes: u32) -> Result(u64, s32) {
    let count := convert.saturate(s32, bytes.count);
    return counted(socket_send_to(handle, bytes.start, count, 0, to, convert.exact(s32, address_bytes)));
};

const receive_from := fn(handle: u64, into: Slice(*mut u8), from: *mut socket.SocketAddress) -> Result(u64, s32) {
    let count := convert.saturate(s32, into.count);
    let mut from_bytes := ADDRESS_BYTES;
    let received := counted(socket_receive_from(handle, into.start, count, 0, from, &mut from_bytes));
    // The host filled `into` and dropped the rest, which it alone calls an error.
    if received == .error(MESSAGE_TOO_LONG) {
        return convert.exact(u64, count);
    }
    return received;
};

const set_option := fn(handle: u64, option: socket.Setting, value: s32) -> Result(void, s32) {
    let (level, name): (s32, s32) = switch option {
        case .v6_only: { (LEVEL_IPV6, 27) };
        case .receive_buffer: { (LEVEL_SOCKET, OPTION_RECEIVE_BUFFER) };
        case .segment: { (LEVEL_TCP, 4) };
        case .no_delay: { (LEVEL_TCP, 1) };
        // Windows takes the port at `bind` and knows no other way.
        case .port_at_connect: { return .value(.{}); };
    };
    return done(socket_option_set(handle, level, name, &value, 4));
};

const pending_error := fn(handle: u64) -> Result(s32, s32) {
    let mut code: s32 = 0;
    let mut code_bytes: s32 = 4;
    done(socket_option_get(handle, LEVEL_SOCKET, OPTION_ERROR, &mut code, &mut code_bytes))!;
    return code;
};

const local_address := fn(handle: u64, out: *mut socket.SocketAddress) -> Result(void, s32) {
    let mut out_bytes := ADDRESS_BYTES;
    return done(socket_name(handle, out, &mut out_bytes));
};

/// `FIONREAD`.
const CONTROL_UNREAD: s32 = 0x4004_667F;
/// `SIO_TCP_INFO`, and version 0 of its answer as words.
const CONTROL_TRANSPORT_INFO: u32 = 0xD800_0027;
const TRANSPORT_WORDS: u64 = 22;
const TRANSPORT_ROUND_TRIP_MICROSECONDS: u64 = 5;
const TRANSPORT_IN_FLIGHT: u64 = 7;

const option_read := fn(handle: u64, name: s32) -> ?u64 {
    let mut value: s32 = 0;
    let mut value_bytes: s32 = 4;
    if socket_option_get(handle, LEVEL_SOCKET, name, &mut value, &mut value_bytes) != 0 {
        return .none;
    }
    return convert.saturate(u64, value);
};

/// Windows tells neither what waits to be accepted nor what it dropped.
const condition := fn(handle: u64) -> net.Condition {
    let mut answer: net.Condition = .{
        receive_buffer_bytes = option_read(handle, OPTION_RECEIVE_BUFFER),
        send_buffer_bytes = option_read(handle, OPTION_SEND_BUFFER),
    };
    let mut unread: u32 = 0;
    if socket_control(handle, CONTROL_UNREAD, &mut unread) == 0 {
        answer.unread_bytes = u64.(unread);
    }

    let version: u32 = 0;
    let mut transport: u32[TRANSPORT_WORDS] = .{};
    let mut written_bytes: u32 = 0;
    let refused := transport_info_get(
        handle,
        CONTROL_TRANSPORT_INFO,
        &version,
        4,
        transport[..].start,
        88,
        &mut written_bytes,
        .none,
        .none,
    );
    if refused == 0 {
        answer.round_trip = time.microseconds(transport[TRANSPORT_ROUND_TRIP_MICROSECONDS]);
        answer.unacknowledged_bytes = u64.(transport[TRANSPORT_IN_FLIGHT]);
    }
    return answer;
};

/// A socket here counts against no table of the process, only against memory.
const socket_limit_raise := fn(wanted: u64) -> Result(u64, s32) {
    return wanted;
};

const poll_entry := fn(handle: u64, interest: net.Interest) -> PollEntry {
    let readable := if interest.readable { READABLE } else { 0 };
    let writable := if interest.writable { WRITABLE } else { 0 };
    return .{ handle, interest = convert.exact(s16, readable | writable) };
};

const ready_of := fn(entry: *PollEntry) -> net.Ready {
    let found := convert.exact(u32, entry.ready);
    return .{ readable = (found & READABLE) != 0, writable = (found & WRITABLE) != 0, closed = (found & CLOSED) != 0 };
};

/// `WSAPoll`, and a sleep over no sockets, where it would return at once and an idle server would spin.
const entries_wait := fn(entries: *mut PollEntry, count: u64, timeout_milliseconds: s32) -> Result(u64, s32) {
    if count == 0 {
        sleep(if timeout_milliseconds < 0 { SLEEP_FOREVER } else { convert.exact(u32, timeout_milliseconds) });
        return 0;
    }
    return counted(poll_wait(entries, convert.exact(u32, count), timeout_milliseconds));
};

const wait := fn(watches: Slice(*mut net.Watch), timeout_milliseconds: s32) -> Result(u64, s32) {
    // Only the first `watches.count` entries are written, and the rest of the room never is.
    let mut room := meta.unwritten(meta.storage(PollEntry, net.WAIT_COUNT_MAX));
    let entries := meta.storage_start(&mut room);
    for index in 0 .. watches.count {
        let watch := &mut watches[index];
        watch.ready = .{};
        *meta.element(entries, index) = poll_entry(socket.handle_of(watch.socket), watch.interest);
    }

    let count := entries_wait(entries, watches.count, timeout_milliseconds)!;
    if count > 0 {
        for index in 0 .. watches.count {
            watches[index].ready = ready_of(meta.element(entries, index));
        }
    }
    return count;
};

const Entry := struct {
    handle: u64;
    key: u64;
    interest: net.Interest;
};

const Watched := struct {
    entries: Slice(*mut Entry);
    count: u64 = 0;
    /// A thread is in a wait, which holds `polled` for the system to write the answers in. One at most.
    is_waiting: b8 = false;
    /// `entries` changed while a thread waited, so `polled` is made anew when the wait is over.
    is_dirty: b8 = false;
    /// Where each handle stands in `entries`, plus one, in a table with linear probing at least twice as large as the
    /// entries are many; 0 is a free place. It is how a handle is found without a look at every entry.
    places: Slice(*mut u32);
};

/// Where the probe for `handle` starts. Handles are multiples of four and some bits above, so they are folded down to
/// spread over the table.
const Watched.home := fn(watched: *Watched, handle: u64) -> u64 {
    return ((handle ^ (handle >> 16)) >> 2) & (watched.places.count - 1);
};

/// Whether `place` holds an entry that is not `handle`'s.
const Watched.is_other := fn(watched: *Watched, place: u64, handle: u64) -> b8 {
    let stored := watched.places[place];
    return stored != 0 and watched.entries[u64.(stored) - 1].handle != handle;
};

/// The place of `handle` in `places`: where it stands, or the free one it would take.
const Watched.place := fn(watched: *Watched, handle: u64) -> u64 {
    let mask := watched.places.count - 1;
    let mut place := watched.home(handle);
    while watched.is_other(place, handle) limit iterations watched.places.count {
        place = (place + 1) & mask;
    }
    return place;
};

const Watched.find := fn(watched: *Watched, handle: u64) -> ?u64 {
    let stored := watched.places[watched.place(handle)];
    return if stored == 0 { .none } else { .some(u64.(stored) - 1) };
};

/// Frees the place and moves the ones behind it up where their own place is before it, so that a probe never meets a hole
/// that it would stop at.
const Watched.place_free := fn(watched: *mut Watched, place: u64) {
    let mask := watched.places.count - 1;
    let mut hole := place;
    let mut next := (place + 1) & mask;
    while watched.places[next] != 0 limit iterations watched.places.count {
        let home := watched.home(watched.entries[u64.(watched.places[next]) - 1].handle);
        // Where `next` stands, counted back from it to its home, and to the hole.
        if ((next + watched.places.count - home) & mask) >= ((next + watched.places.count - hole) & mask) {
            watched.places[hole] = watched.places[next];
            hole = next;
        }
        next = (next + 1) & mask;
    }
    watched.places[hole] = 0;
};

/// Adds `handle` or changes what it is watched for, and gives the place of its entry; `.none` where all are taken.
const Watched.put := fn(watched: *mut Watched, entry: Entry) -> ?u64 {
    let place := watched.place(entry.handle);
    if watched.places[place] != 0 {
        let index := u64.(watched.places[place]) - 1;
        watched.entries[index] = entry;
        return .some(index);
    }
    if watched.count == watched.entries.count {
        return .none;
    }
    let index := watched.count;
    watched.entries[index] = entry;
    watched.places[place] = convert.exact(u32, index + 1);
    watched.count += 1;
    return .some(index);
};

/// Takes `handle` out and gives where its entry stood and the entry that took its place, the last, if it was not itself.
const Watched.remove := fn(watched: *mut Watched, handle: u64) -> ?Removed {
    let place := watched.place(handle);
    if watched.places[place] == 0 {
        return .none;
    }
    let index := u64.(watched.places[place]) - 1;
    watched.place_free(place);
    let last := watched.count - 1;
    if index != last {
        let moved := watched.entries[last];
        watched.entries[index] = moved;
        watched.places[watched.place(moved.handle)] = convert.exact(u32, index + 1);
    }
    watched.count = last;
    return .some(.{ index, last });
};

/// Where an entry stood that `Watched.remove` took out, and the last entry, which took its place.
const Removed := struct {
    index: u64;
    last: u64;
};

/// The row of `polled` for each entry, the waker's row first, made anew.
const Watched.polled_make := fn(watched: *Watched, polled: Slice(*mut PollEntry)) {
    for index in 0 .. watched.count {
        let entry := &watched.entries[index];
        polled[index + 1] = poll_entry(entry.handle, entry.interest);
    }
};

/// The host keeps no set of its own that tells readiness, so this is a list polled whole. It is polled where it stands:
/// `polled` has a row for each entry, kept up as entries come and go, and a thread that waits passes it to the system
/// as it is. A change that comes while a thread waits is made on the entries only, ends the wait, and the rows are made
/// anew once, when the wait is over.
@synchronizes
const Watcher := struct {
    watched: thread.Mutex(Watched);
    /// A datagram socket connected to itself, always polled: a byte sent to it ends a wait the list changed under.
    waker: u64;
    /// The rows the system polls, the waker's first. Only the thread that waits reads them while `is_waiting` is set, and
    /// only a thread that holds the lock writes them while it is not.
    polled: Slice(*mut PollEntry);
};

const waker_open := fn() -> Result(u64, s32) {
    let handle := open(FAMILY_V4, .datagram)!;
    defer(.error) close(handle);
    let mut address: socket.SocketAddress = .{ family = FAMILY_V4, v4 = .{ 127, 0, 0, 1 } };
    bind(handle, &address, ADDRESS_V4_BYTES)!;
    local_address(handle, &mut address)!;
    connect(handle, &address, ADDRESS_V4_BYTES)!;
    return handle;
};

/// Takes every byte the waker holds. One sent after this ends the next wait.
const waker_clear := fn(waker: u64) {
    let mut taken: u8[16] = .{};
    while receive(waker, taken[..]) is .value(_) limit none {
    }
};

const watcher_from := fn(watcher: meta.Any) -> *Watcher {
    let .some(found) := meta.cast(Watcher, watcher) else {
        unreachable("a watcher another network opened");
    };
    return found;
};

const watcher_open := fn(capacity: u32) -> Result(meta.Any, net.Error) {
    let count := u64.(capacity);
    // At least twice as many places as entries, a power of two, so a probe always meets a free one.
    let mut places_count: u64 = 2;
    while places_count < count * 2 limit iterations 64 {
        places_count *= 2;
    }
    let watcher := watcher_allocate(meta.size_of(Watcher)).or_error(.out_of_memory)!;
    defer(.error) watcher_free(watcher);
    let entries := entries_allocate(count * meta.size_of(Entry)).or_error(.out_of_memory)!;
    defer(.error) entries_free(entries);
    let polled := polled_allocate((count + 1) * meta.size_of(PollEntry)).or_error(.out_of_memory)!;
    defer(.error) polled_free(polled);
    // Zeroed, since a 0 is a free place.
    let places := places_allocate(places_count, meta.size_of(u32)).or_error(.out_of_memory)!;
    defer(.error) places_free(places);
    let waker := waker_open().map_error(fn(code) error_from(.watch, code))!;
    defer(.error) close(waker);

    let list: Watched = .{ entries = .{ start = entries, count }, places = .{ start = places, count = places_count } };
    let .value(watched) := thread.Mutex.create(Watched, list) else {
        return .error(.out_of_memory);
    };
    *watcher = .{ watched, waker, polled = .{ start = polled, count = count + 1 } };
    return meta.any(watcher);
};

const watcher_condition := fn(watcher: meta.Any) -> net.WatcherCondition {
    let state := watcher_from(watcher);
    let mut watched_count: u64 = 0;
    state.watched.locked(fn[mut watched_count](watched) { watched_count = watched.count; });
    return .{ backend = .wsa_poll, watched = watched_count, capacity = state.polled.count - 1 };
};

const watcher_close := fn(watcher: meta.Any) {
    let state := watcher_from(watcher);
    state.watched.locked(
        fn(watched) {
            entries_free(watched.entries.start);
            places_free(watched.places.start);
        },
    );
    state.watched.destroy();
    close(state.waker);
    polled_free(state.polled.start);
    watcher_free(state);
};

const watcher_watch := fn(watcher: meta.Any, handle: u64, key: u64, interest: net.Interest) -> Result(void, net.Error) {
    let state := watcher_from(watcher);
    let polled := state.polled;
    let mut has_room: b8 = true;
    let mut is_waiting: b8 = false;
    state.watched.locked(
        fn[mut has_room, mut is_waiting, polled, handle, key, interest](watched) {
            let .some(index) := watched.put(.{ handle, key, interest }) else {
                has_room = false;
                return;
            };
            is_waiting = watched.is_waiting;
            if is_waiting {
                // The system holds `polled` for now; the wait that ends makes it anew.
                watched.is_dirty = true;
                return;
            }
            polled[index + 1] = poll_entry(handle, interest);
        },
    );
    if not has_room {
        return .error(.full);
    }
    if is_waiting {
        // No room in the waker means it holds bytes, and the wait ends without this one.
        let wake: u8[1] = .{ 1 };
        _ = send(state.waker, wake[..]);
    }
};

const watcher_unwatch := fn(watcher: meta.Any, handle: u64) {
    let state := watcher_from(watcher);
    let polled := state.polled;
    state.watched.locked(
        fn[polled, handle](watched) {
            let .some(removed) := watched.remove(handle) else {
                return;
            };
            if watched.is_waiting {
                watched.is_dirty = true;
                return;
            }
            if removed.index != removed.last {
                polled[removed.index + 1] = polled[removed.last + 1];
            }
        },
    );
};

const watcher_wait := fn(
    watcher: meta.Any,
    events: Slice(*mut net.Event),
    timeout: ?time.Duration,
) -> Result(u64, s32) {
    let state := watcher_from(watcher);
    let polled := state.polled;
    let mut polled_count: u64 = 0;
    state.watched.locked(
        fn[mut polled_count](watched) {
            // One thread at a time waits.
            assert not watched.is_waiting;
            polled_count = watched.count;
            watched.is_waiting = true;
        },
    );
    polled[0] = poll_entry(state.waker, .{ readable = true });

    let waited := entries_wait(polled.start, polled_count + 1, socket.timeout_milliseconds(timeout));
    if polled[0].ready != 0 {
        waker_clear(state.waker);
    }
    let ready_count := waited.or(0);

    // Another thread may have moved or removed an entry meanwhile, and a socket no longer watched is not reported.
    let mut count: u64 = 0;
    state.watched.locked(
        fn[mut count, polled, polled_count, ready_count, events](watched) {
            watched.is_waiting = false;
            if ready_count > 0 {
                for index in 0 .. polled_count {
                    let found := &polled[index + 1];
                    if found.ready == 0 {
                        continue;
                    }
                    if count == events.count {
                        break;
                    }
                    let is_in_place := index < watched.count and watched.entries[index].handle == found.handle;
                    let place := if is_in_place { .some(index) } else { watched.find(found.handle) };
                    if let .some(at) := place {
                        events[count] = .{ key = watched.entries[at].key, ready = ready_of(found) };
                        count += 1;
                    }
                }
            }
            if watched.is_dirty {
                watched.polled_make(polled);
                watched.is_dirty = false;
            }
        },
    );
    return waited.map(fn[count](_) count);
};

@c_export("nya_socket_lookup_run_windows")
const lookup_entry := fn(lookup: *socket.Lookup) -> u32 {
    socket.lookup_run(lookup);
    return 0;
};

const lookup_run_detached := fn(lookup: *socket.Lookup) -> Result(void, s32) {
    let handle := thread_start(.none, 0, lookup_entry, lookup, 0, .none);
    if handle == 0 {
        return .error(convert.saturate(s32, last_system_code()));
    }
    handle_close(handle);
};

const address_info := fn(name: *u8, hints: *socket.AddressInfo, out: *mut ?*socket.AddressInfo) -> s32 {
    return address_info_get(name, .none, hints, out);
};

const info_free := fn(info: *socket.AddressInfo) {
    address_info_free(info);
};

const lookup_error := fn(code: s32) -> net.Error {
    if code == HOST_NOT_FOUND or code == NO_DATA or code == FAMILY_UNSUPPORTED {
        return .unresolved;
    }
    return error_from(.look_up, code);
};

const is_would_block := fn(code: s32) -> b8 {
    return code == WOULD_BLOCK or code == IN_PROGRESS or code == ALREADY;
};

const error_from := fn(operation: net.Operation, code: s32) -> net.Error {
    return switch code {
        case NOT_CONNECTED, SHUT_DOWN: { .closed };
        case CONNECTION_RESET, CONNECTION_ABORTED: { .reset };
        case CONNECTION_REFUSED: { .refused };
        // Windows forbids a port another process holds exclusively, so its refusal means taken.
        case ADDRESS_IN_USE, ACCESS_DENIED: { .in_use };
        case NETWORK_UNREACHABLE, HOST_UNREACHABLE, FAMILY_UNSUPPORTED: { .unreachable };
        case SOCKETS_EXHAUSTED: { .exhausted };
        case OUT_OF_MEMORY, BUFFERS_EXHAUSTED: { .out_of_memory };
        case _: { .failed(.{ operation, code }) };
    };
};
