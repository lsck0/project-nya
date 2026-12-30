//! The rest of a machine behind `context.platform`: what it is, its signals, its keyring and connections between
//! programs of one machine.
scope host;

const code := scope "std/os/linux/code";
const convert := scope "std/convert";
const faults := scope "std/sim/fault";
const interprocess := scope "std/platform/interprocess";
const keyring := scope "std/platform/keyring";
const math := scope "std/math";
const meta := scope "std/meta";
const platforms := scope "std/platform";
const processes := scope "std/sim/process";
const signals := scope "std/platform/signal";
const storage := scope "std/memory";
const text := scope "std/text";
const time := scope "std/time";
const worlds := scope "std/sim/world";

/// What a connection holds before its sender is stopped, as Linux's sockets do.
const PIPE_BYTES_MAX: u64 = 212992;

/// Clients that wait for a listener to look beside the first, as with a `listen` of 4 on Linux.
const BACKLOG: u64 = 4;

/// The most that Linux hands over in one piece of a larger send.
const PIECE_BYTES: u64 = 32768;

/// The user a stranger runs as.
const STRANGER_ID: u32 = 65534;

const EXIT_SIGNALLED: u8 = 128;

const ENDPOINT_DIRECTORY := "/run/user/1000/";

pub const HostOptions := struct {
    processor: String = "simulated processor";
    distribution: String = "simulated";
    kernel: String = "0";
    name: String = "simulated";
    processor_count: u32 = 4;
    memory_bytes: u64 = 1 << 34;
    /// No graphics card for `.none`.
    graphics_memory_bytes: ?u64 = .none;
    has_keyring: b8 = true;
};

const Watch := struct {
    signals: signals.Set;
    pending: signals.Signal[];
    is_open: b8 = true;
};

pub const Secret := struct {
    service: String;
    account: String;
    #secret
    value: String;
};

const Listener := struct {
    endpoint: String;
    /// Ends of connections nobody took yet, by index.
    waiting: u64[];
    /// Clients reach it. It holds its name from before that until after it.
    is_open: b8 = false;
    is_held: b8 = true;
};

/// One end of a connection. The two are neighbours: `index ^ 1` is the other.
const End := struct {
    /// What it received, of which those before `head` are read.
    received: u8[];
    head: u64 = 0;
    /// Its holder closed it, or the connection broke. What it received before a break is still read.
    is_open: b8 = true;
    /// Nobody holds its number any more, so the pair may be made again once both ends are.
    is_released: b8 = false;
};

/// What it received and nobody read.
const End.unread := fn(end: *End) -> Slice(*u8) {
    return end.received.items[end.head..];
};

/// Takes `count` of the unread bytes as read. The array is cut back once the read part is half of it, so a reader of small
/// pieces moves each byte once at most.
const End.read_count := fn(end: *mut End, count: u64) {
    end.head += count;
    if end.head == end.received.items.count {
        end.received.clear();
        end.head = 0;
    } else if end.head * 2 >= end.received.items.count {
        end.received.remove_range(0 .. end.head);
        end.head = 0;
    }
};

pub const Host := struct {
    world: *mut worlds.World;
    number: u32;
    options: HostOptions;
    watches: Watch[];
    secrets: Secret[];
    listeners: Listener[];
    ends: End[];
    /// The even numbers of the pairs of ends that nobody holds, to be made again by the next `connect`.
    ends_free: u64[];
};

pub const create := fn(world: *mut worlds.World, number: u32, options: HostOptions) -> *mut Host {
    let memory := &mut world.memory;
    let host := worlds.kept(memory.push_uninitialized(Host, 1)).start;
    *host = .{
        world,
        number,
        options,
        watches = .create(memory),
        secrets = .create(memory),
        listeners = .create(memory),
        ends = .create(memory),
        ends_free = .create(memory),
    };
    return host;
};

/// Sends the program a signal from outside, as Ctrl and C does. One that no watch takes ends it, as on a real machine.
pub const Host.signal_send := fn(host: *mut Host, signal: signals.Signal) {
    let is_taken := host.world.quietly(
        fn[host, signal]() {
            let mut is_taken := false;
            for watch in host.watches.items {
                if watch.is_open and watch.signals.has(signal) {
                    worlds.kept(watch.pending.push(signal));
                    is_taken = true;
                }
            }
            return is_taken;
        },
    );
    if is_taken {
        host.world.schedule.wake(host.key(), u32.maximum);
        return;
    }
    // No shell here stops the program, so it is never continued either.
    if signal == .suspend or signal == .resume {
        return;
    }
    let code_number: u8 = switch signal {
        case .hangup: { 1 };
        case .interrupt: { 2 };
        case _: { 15 };
    };
    host.world.program_exit(host.number, EXIT_SIGNALLED + code_number);
};

const Host.key := fn(host: *Host) -> u64 {
    return meta.address(host);
};

pub const table_of := fn(host: *mut Host) -> platforms.Table {
    return .{
        fact = host_fact,
        measure = host_measure,
        signal_watch = host_signal_watch,
        signal_next = host_signal_next,
        signal_unwatch = host_signal_unwatch,
        signal_raise = host_signal_raise,
        signal_suspend = host_signal_suspend,
        keyring_probe = host_keyring_probe,
        secret_add = host_secret_add,
        secret_read = host_secret_read,
        secret_remove = host_secret_remove,
        endpoint = host_endpoint,
        listen = host_listen,
        accept = host_accept,
        unlisten = host_unlisten,
        connect = host_connect,
        receive = host_receive,
        send = host_send,
        close = host_close,
        names = host_names,
        state = .some(meta.any(host)),
    };
};

const host_of := fn(table: *mut platforms.Table) -> *mut Host {
    return worlds.state_of(Host, table.state);
};

const failure := fn(operation: platforms.Operation, number: s32) -> platforms.Failure {
    return .{ operation, code = number };
};

/// The program is gone, so every watch, listener and connection of it is. The keyring stays.
pub const Host.program_end := fn(host: *mut Host) {
    for index in 0 .. host.watches.items.count {
        host.watches[index].is_open = false;
    }
    for index in 0 .. host.listeners.items.count {
        host.listeners[index].is_open = false;
        host.listeners[index].is_held = false;
    }
    // Nobody holds a number any more, so each pair of ends is there for the next `connect`.
    host.ends_free.clear();
    for index in 0 .. host.ends.items.count {
        host.ends[index].is_open = false;
        host.ends[index].is_released = true;
        if index % 2 == 0 {
            worlds.kept(host.ends_free.push(index));
        }
    }
};

// Facts.

const host_fact := fn(table: *mut platforms.Table, fact: platforms.Fact, into: Slice(*mut u8)) -> ?u64 {
    let options := &host_of(table).options;
    let told := switch fact {
        case .processor: { options.processor };
        case .distribution: { options.distribution };
        case .kernel: { options.kernel };
        case .name: { options.name };
    };
    let bytes := told.bytes();
    let mut count := math.min(bytes.count, into.count);
    // Back to the start of a character, whose further bytes all begin with the bits 10.
    while count > 0 and count < bytes.count and (bytes[count] & 0xC0) == 0x80 limit iterations 4 {
        count -= 1;
    }
    storage.copy(into[..count], bytes[..count]);
    return .some(count);
};

const host_measure := fn(table: *mut platforms.Table, measure: platforms.Measure) -> ?u64 {
    let host := host_of(table);
    return switch measure {
        case .processor_count: { .some(host.options.processor_count) };
        // One thread runs at a time.
        case .processor_idle_count: { .some(math.subtract_saturate(host.options.processor_count, 1)) };
        case .memory_bytes: { .some(host.options.memory_bytes) };
        case .graphics_memory_bytes: { host.options.graphics_memory_bytes };
    };
};

// Signals.

const host_signal_watch := fn(table: *mut platforms.Table, wanted: signals.Set) -> Result(u64, platforms.Failure) {
    let host := host_of(table);
    if host.world.cross(.signal_watch, "signals") == .some(.signal_fails) {
        return .error(failure(.signal_watch, code.FILES_PROCESS));
    }
    return host.world.quietly(
        fn[host, wanted]() {
            worlds.kept(host.watches.push(.{ signals = wanted, pending = .create(&mut host.world.memory) }));
            return host.watches.items.count - 1;
        },
    );
};

const host_signal_next := fn(table: *mut platforms.Table, watch: u64, timeout: ?time.Duration) -> ?signals.Signal {
    let host := host_of(table);
    let world := host.world;
    _ = world.cross(.signal_next, "signals");
    let end: ?u64 = if let .some(duration) := timeout {
        .some(math.add_saturate(world.time.elapsed, convert.saturate(u64, duration.nanoseconds())))
    } else {
        .none
    };
    loop limit none {
        let watched := &mut host.watches[watch];
        if not watched.is_open {
            return .none;
        }
        if watched.pending.items.count > 0 {
            return .some(watched.pending.remove(0));
        }
        if world.time.elapsed >= end.or(u64.maximum) {
            return .none;
        }
        _ = world.schedule.block(host.key(), end);
    }
};

const host_signal_unwatch := fn(table: *mut platforms.Table, watch: u64, _: signals.Set) {
    let host := host_of(table);
    host.watches[watch].is_open = false;
    host.world.schedule.wake(host.key(), u32.maximum);
};

const host_signal_raise := fn(table: *mut platforms.Table, signal: signals.Signal) -> Result(void, platforms.Failure) {
    let host := host_of(table);
    if host.world.cross(.signal_raise, "signals") == .some(.signal_fails) {
        return .error(failure(.signal_raise, code.DENIED));
    }
    host.signal_send(signal);
};

/// As on a machine whose shell continues the program at once.
const host_signal_suspend := fn(table: *mut platforms.Table) -> Result(void, platforms.Failure) {
    let host := host_of(table);
    if host.world.cross(.signal_raise, "signals") == .some(.signal_fails) {
        return .error(failure(.signal_suspend, code.DENIED));
    }
    host.signal_send(.resume);
};

// The keyring.

const Host.secret_find := fn(host: *Host, key: keyring.Key) -> ?u64 {
    for (secret, index) in host.secrets.items {
        if secret.service == key.service and secret.account == key.account {
            return .some(index);
        }
    }
    return .none;
};

/// The fault of a keyring call, told with the service and never with the secret.
const Host.keyring_cross := fn(
    host: *mut Host,
    crossed: faults.Operation,
    key: keyring.Key,
    operation: platforms.Operation,
) -> Result(void, platforms.Failure) {
    if not host.options.has_keyring {
        return .error(failure(operation, code.NOT_SUPPORTED));
    }
    if host.world.cross(crossed, key.service) == .some(.keyring_fails) {
        return .error(failure(operation, code.DENIED));
    }
    return .value(.{});
};

const host_keyring_probe := fn(table: *mut platforms.Table) -> b8 {
    return host_of(table).options.has_keyring;
};

const host_secret_add := fn(
    table: *mut platforms.Table,
    key: keyring.Key,
    secret: String,
) -> Result(void, platforms.Failure) {
    let host := host_of(table);
    host.keyring_cross(.keyring_change, key, .secret_add)!;
    host.world.quietly(
        fn[host, key, secret]() {
            let memory := &mut host.world.memory;
            let value := worlds.kept(secret.copy(memory));
            if let .some(index) := host.secret_find(key) {
                host.secrets[index].value = value;
                return;
            }
            worlds.kept(
                host.secrets.push(
                    .{
                        service = worlds.kept(key.service.copy(memory)),
                        account = worlds.kept(key.account.copy(memory)),
                        value,
                    },
                ),
            );
        },
    );
};

const host_secret_read := fn(
    table: *mut platforms.Table,
    key: keyring.Key,
    into: Slice(*mut u8),
) -> Result(?u64, platforms.Failure) {
    let host := host_of(table);
    host.keyring_cross(.keyring_read, key, .secret_read)!;
    let .some(index) := host.secret_find(key) else {
        return .value(.none);
    };
    let bytes := host.secrets[index].value.bytes();
    if bytes.count <= into.count {
        storage.copy(into[..bytes.count], bytes);
    }
    return .value(.some(bytes.count));
};

const host_secret_remove := fn(table: *mut platforms.Table, key: keyring.Key) -> Result(void, platforms.Failure) {
    let host := host_of(table);
    host.keyring_cross(.keyring_change, key, .secret_remove)!;
    let .some(index) := host.secret_find(key) else {
        return .error(failure(.secret_remove, code.NO_ENTRY));
    };
    _ = host.secrets.remove(index);
};

// Connections between programs of the machine.

const host_endpoint := fn(
    _: *mut platforms.Table,
    name: interprocess.Name,
) -> Result(interprocess.Endpoint, interprocess.Error) {
    return interprocess.Endpoint.from(f"{ENDPOINT_DIRECTORY}{name.text()}").or_error(.endpoint_too_long);
};

const Host.listener_find := fn(host: *mut Host, endpoint: String) -> ?*mut Listener {
    for index in 0 .. host.listeners.items.count {
        let listener := &mut host.listeners[index];
        if listener.is_held and listener.endpoint == endpoint {
            return .some(listener);
        }
    }
    return .none;
};

const host_listen := fn(
    table: *mut platforms.Table,
    endpoint: *interprocess.Endpoint,
) -> Result(interprocess.Handle, interprocess.Error) {
    let host := host_of(table);
    if host.world.cross(.local_listen, endpoint.text()) == .some(.listen_fails) {
        return .error(.failed(failure(.listen, code.DENIED)));
    }
    if host.listener_find(endpoint.text()) is .some(_) {
        return .error(.name_taken);
    }
    let index := host.world.quietly(
        fn[host, endpoint]() {
            let memory := &mut host.world.memory;
            // The slot of a listener that is gone is made again, with its name where that is the same.
            for place in 0 .. host.listeners.items.count {
                let gone := &mut host.listeners[place];
                if gone.is_held {
                    continue;
                }
                if gone.endpoint != endpoint.text() {
                    gone.endpoint = worlds.kept(endpoint.text().copy(memory));
                }
                gone.waiting.clear();
                gone.is_open = false;
                gone.is_held = true;
                return place;
            }
            let kept := worlds.kept(endpoint.text().copy(memory));
            worlds.kept(host.listeners.push(.{ endpoint = kept, waiting = .create(memory) }));
            return host.listeners.items.count - 1;
        },
    );
    // The name is taken before anybody can connect, and another may try both meanwhile.
    host.world.schedule.step();
    host.listeners[index].is_open = true;
    return .value(interprocess.Handle.(index));
};

const host_accept := fn(
    table: *mut platforms.Table,
    endpoint: *interprocess.Endpoint,
    listener: *mut interprocess.Handle,
) -> interprocess.Accepted {
    let host := host_of(table);
    let fault := host.world.cross(.local_accept, endpoint.text());
    if fault == .some(.accept_fails) {
        return .failed(code.FILES_PROCESS);
    }
    let heard := &mut host.listeners[u64.(*listener)];
    if not heard.is_open or heard.waiting.items.count == 0 {
        return .nobody;
    }
    let taken := heard.waiting.remove(0);
    if fault == .some(.stranger) {
        host.end_release(taken);
        return .stranger(.some(STRANGER_ID));
    }
    return .connection(connected(taken));
};

const host_unlisten := fn(table: *mut platforms.Table, _: *interprocess.Endpoint, listener: interprocess.Handle) {
    let host := host_of(table);
    host.world.schedule.step();
    let closing := &mut host.listeners[u64.(listener)];
    closing.is_open = false;
    for waiting in closing.waiting.items {
        host.end_release(*waiting);
    }
    closing.waiting.clear();
    // Nobody reaches it any more, and its name goes after that.
    host.world.schedule.step();
    host.listeners[u64.(listener)].is_held = false;
};

/// Both ends are the simulated program's.
const connected := fn(index: u64) -> interprocess.Connected {
    return .{ handle = interprocess.Handle.(index), process_id = .some(processes.PROCESS_ID) };
};

const host_connect := fn(
    table: *mut platforms.Table,
    endpoint: *interprocess.Endpoint,
) -> Result(interprocess.Connected, interprocess.Error) {
    let host := host_of(table);
    if host.world.cross(.local_connect, endpoint.text()) == .some(.connect_fails) {
        return .error(.failed(failure(.connect, code.FILES_PROCESS)));
    }
    let .some(listener) := host.listener_find(endpoint.text()) else {
        return .error(.not_listening);
    };
    if not listener.is_open {
        return .error(.not_listening);
    }
    if listener.waiting.items.count > BACKLOG {
        return .error(.busy);
    }
    return host.world.quietly(
        fn[host, listener]() {
            let own := host.end_pair_take();
            worlds.kept(listener.waiting.push(own + 1));
            return .value(connected(own));
        },
    );
};

/// Two ends side by side, the numbers of a pair that nobody holds any more made again, else new ones.
const Host.end_pair_take := fn(host: *mut Host) -> u64 {
    let free := host.ends_free.items.count;
    if free == 0 {
        let own := host.ends.items.count;
        for _ in 0 .. 2 {
            worlds.kept(host.ends.push(.{ received = .create(&mut host.world.memory) }));
        }
        return own;
    }
    let own := host.ends_free[free - 1];
    host.ends_free.truncate(free - 1);
    for place in 0 .. 2 {
        let end := &mut host.ends[own + place];
        end.received.clear();
        end.head = 0;
        end.is_open = true;
        end.is_released = false;
    }
    return own;
};

/// Closes the end for good: its holder lets go of its number, or it was never given to one.
const Host.end_release := fn(host: *mut Host, index: u64) {
    let end := &mut host.ends[index];
    end.is_open = false;
    if end.is_released {
        return;
    }
    end.is_released = true;
    if host.ends[index ^ 1].is_released {
        let pair := index - index % 2;
        host.world.quietly(fn[host, pair]() { worlds.kept(host.ends_free.push(pair)); });
    }
};

const host_receive := fn(table: *mut platforms.Table, connection: interprocess.Handle, into: Slice(*mut u8)) -> ?u64 {
    let host := host_of(table);
    let index := u64.(connection);
    let fault := host.world.cross(.local_receive, "a local connection");
    if fault == .some(.blocked) {
        return .some(0);
    }
    if fault == .some(.closed) {
        host.connection_break(index);
    }
    // After the crossing, since another thread may connect in it, which moves the ends.
    let own := &mut host.ends[index];
    let unread := own.unread();
    if unread.count == 0 {
        return if own.is_open and host.ends[index ^ 1].is_open { .some(0) } else { .none };
    }
    let mut count := math.min(into.count, unread.count);
    if fault == .some(.short_receive) {
        count = host.world.part_draw(count);
    } else if count > PIECE_BYTES and host.world.jitter.below(2) == 0 {
        count = PIECE_BYTES;
    }
    storage.copy(into[..count], unread[..count]);
    own.read_count(count);
    return .some(count);
};

const host_send := fn(table: *mut platforms.Table, connection: interprocess.Handle, bytes: Slice(*u8)) -> ?u64 {
    let host := host_of(table);
    let index := u64.(connection);
    let fault := host.world.cross(.local_send, "a local connection");
    switch fault {
        case .some(.closed): {
            host.connection_break(index);
            return .none;
        };
        case .some(.blocked): { return .some(0); };
        case _: {};
    }
    let other := &mut host.ends[index ^ 1];
    if not host.ends[index].is_open or not other.is_open {
        return .none;
    }
    let mut count := math.min(bytes.count, PIPE_BYTES_MAX - other.unread().count);
    if fault == .some(.short_send) {
        count = host.world.part_draw(count);
    }
    host.world.quietly(fn[other, bytes, count]() { worlds.kept(other.received.append(bytes[..count])); });
    return .some(count);
};

const Host.connection_break := fn(host: *mut Host, index: u64) {
    host.ends[index].is_open = false;
    host.ends[index ^ 1].is_open = false;
};

const host_close := fn(table: *mut platforms.Table, connection: interprocess.Handle) {
    let host := host_of(table);
    host.world.schedule.step();
    host.end_release(u64.(connection));
};

const host_names := fn(
    table: *mut platforms.Table,
    into: Slice(*mut interprocess.Name),
) -> Result(u64, interprocess.Error) {
    let host := host_of(table);
    if host.world.cross(.local_list, "local names") == .some(.list_fails) {
        return .error(.failed(failure(.list, code.DENIED)));
    }
    let mut count: u64 = 0;
    for listener in host.listeners.items {
        let .some(name) := text.strip_prefix(listener.endpoint, ENDPOINT_DIRECTORY) else {
            continue;
        };
        if not listener.is_held {
            continue;
        }
        if count < into.count and let .value(parsed) := interprocess.Name.parse(name) {
            into[count] = parsed;
        }
        count += 1;
    }
    return count;
};
