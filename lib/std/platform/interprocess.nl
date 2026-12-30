//! Connections between the programs one user runs on one machine: a Unix socket on Linux, a named pipe on Windows. It
//! carries bytes, and what they mean is the program's. A listener has a name and never a path, so a name from a file
//! cannot bind anywhere, and only processes of the same user connect. Every peer is taken for hostile and costs at most
//! the fixed buffers of its connection. One thread owns a listener or a client.
//!
//! ```nya
//! let name := interprocess.Name.parse("my_app")!;
//! let mut listener := interprocess.Listener.create(name)!;
//! defer listener.destroy();
//! // A peer that never pauses always has one event more, so one round takes a bounded number.
//! for _ in 0 .. 64 {
//!     let .some(event) := listener.poll() else {
//!         break;
//!     };
//!     if event is .data(received) {
//!         answer(&mut listener, received.peer, received.bytes);
//!     }
//! }
//! ```
//!
//! The other side reads until `.closed`, since what was sent before an end is still there after it:
//!
//! ```nya
//! let mut client := interprocess.Client.connect(name)!;
//! defer client.close();
//! client.send(question)!;
//! let mut room: u8[4096] = .{};
//! while client.receive(room[..]) is .value(count) limit none {
//!     if count > 0 {
//!         answer_read(room[..count]);
//!     } else {
//!         context.clock.sleep(time.milliseconds(1));
//!     }
//! }
//! ```
scope interprocess;

const arena := scope "std/arena";
const live := scope "std/live";
const log := scope "std/log";
const convert := scope "std/convert";
const meta := scope "std/meta";
const platform := scope "std/platform";
const slice := scope "std/slice";
const storage := scope "std/memory";
const text := scope "std/text";
const time := scope "std/time";

/// The most one listener may be given: an editor, a console and several agents at once.
pub const CONNECTIONS_MAX: u64 = 16;

/// What it gets when it does not say. A person's own tools are about three, and each connection takes 32 KiB.
pub const CONNECTIONS_USUAL: u64 = 4;

/// So that a runtime directory, a separator, the name and its ending fit the 108 bytes of a socket's path.
pub const NAME_BYTES_MAX: u64 = 47;

/// A socket's path and its terminator, the longer of the two kinds of endpoint.
pub const ENDPOINT_BYTES_MAX: u64 = 107;

/// What a connection holds in each direction.
pub const BUFFER_BYTES: u64 = 16384;

/// The programs one person runs at once, with room to spare.
pub const LIST_MAX: u64 = 32;

pub const FRAME_HEADER_BYTES: u64 = 4;

const NANOSECONDS_PER_MILLISECOND: s64 = 1000000;

/// The longest message whose frame a connection queues whole.
pub const FRAME_BYTES_MAX: u64 = BUFFER_BYTES - FRAME_HEADER_BYTES;

/// How long a client sleeps between two tries at a listener that is not looking.
const RETRY_STEP: time.Duration = time.milliseconds(1);

/// How many first tries give up the time slice and no more, since a reader that is only a moment behind makes room
/// sooner than a sleep, which on Windows lasts to the next tick of the scheduler if it is not a precise one.
const RETRIES_YIELDED: u64 = 4;

/// Waits for the next try, the `attempt`th after the first.
const retry_wait := fn(attempt: u64) {
    context.clock.sleep(if attempt < RETRIES_YIELDED { time.nanoseconds(0) } else { RETRY_STEP });
};

/// The system's own number for one end of a connection, or for a listener.
pub const Handle := distinct u64;

pub const NameError := union {
    empty;
    /// More than `NAME_BYTES_MAX`. Its length.
    too_long: u64;
    /// The position of a byte other than an ASCII letter, a digit, `.`, `_` or `-`.
    character: u64;
    /// `.` and `..`, which name a directory.
    directory;
};

/// A name known to be bindable, since `parse` is the only way to one.
@opaque
pub const Name := struct {
    bytes: u8[NAME_BYTES_MAX] = .{};
    count: u64 = 0;
};

pub const Name.parse := fn(value: String) -> Result(Name, NameError) {
    if value.count == 0 {
        return .error(.empty);
    }
    if value.count > NAME_BYTES_MAX {
        return .error(.too_long(value.count));
    }
    let bytes := value.bytes();
    for index in 0 .. bytes.count {
        if not text.is_letter_or_digit(bytes[index]) and not text.contains("._-".bytes(), bytes[index .. index + 1]) {
            return .error(.character(index));
        }
    }
    if value == "." or value == ".." {
        return .error(.directory);
    }
    let mut name: Name = .{ count = value.count };
    storage.copy(name.bytes[..value.count], bytes);
    return name;
};

pub const Name.text := fn(name: *Name) -> String {
    return text.from_utf8(name.bytes[..name.count]).or("");
};

/// A socket's path or a pipe's name, terminated.
pub const Endpoint := struct {
    bytes: u8[ENDPOINT_BYTES_MAX + 1] = .{};
    count: u64 = 0;
};

/// `.none` when it is empty, too long or holds a zero byte.
pub const Endpoint.from := fn(value: String) -> ?Endpoint {
    if value.count == 0 or value.count > ENDPOINT_BYTES_MAX or text.contains(value, "\0") {
        return .none;
    }
    let mut endpoint: Endpoint = .{ count = value.count };
    storage.copy(endpoint.bytes[..value.count], value.bytes());
    return .some(endpoint);
};

pub const Endpoint.text := fn(endpoint: *Endpoint) -> String {
    return text.from_utf8(endpoint.bytes[..endpoint.count]).or("");
};

pub const Error := union {
    /// Nothing listens there, the ordinary answer when the other program does not run.
    not_listening;
    /// Another process listens under the name.
    name_taken;
    /// Something listens, and too many wait for it to look.
    busy;
    /// The endpoint, or the directory it is in, belongs to another user or is open to one.
    not_private;
    /// The endpoint does not fit the system's room for it.
    endpoint_too_long;
    /// The endpoint is empty or holds a zero byte.
    invalid_endpoint;
    /// The connection has ended, by either side.
    closed;
    /// The other side reads too slowly: how many bytes of what was sent it has taken, or still has room for.
    not_reading: u64;
    /// More than `BUFFER_BYTES` in one send. How many.
    too_long: u64;
    out_of_memory;
    failed: platform.Failure;
};

/// One end of a connection, and the id of the program at the other, `.none` where the system does not say.
pub const Connected := struct {
    handle: Handle;
    process_id: ?u32;
};

pub const Accepted := union {
    nobody;
    connection: Connected;
    /// It ran as another user and was closed. Which one, where the system says so.
    stranger: ?u32;
    failed: s32;
};

const refused := fn(name: String, failure: Error, message: String, site: meta.Location) -> Error {
    switch failure {
        // An answer a program expects and acts on.
        case .not_listening: { log.debug(message, .{ name, failure }, site); };
        case _: { log.warn(message, .{ name, failure }, site); };
    }
    log.count("interprocess.failures", 1);
    return failure;
};

// The listener.

const LISTENER_CONNECTED: u64 = 0;
const LISTENER_ACCEPTED: u64 = 1;
const LISTENER_REFUSED_FULL: u64 = 2;
const LISTENER_REFUSED_STRANGER: u64 = 3;

const LISTENER: live.Kind = .{
    name = "local listener",
    numbers = .{
        .{ name = "connected" },
        .{ name = "accepted" },
        .{ name = "refused as full" },
        .{ name = "refused as another user" },
    },
};

const CONNECTION_QUEUED: u64 = 0;
const CONNECTION_SENT: u64 = 1;
const CONNECTION_RECEIVED: u64 = 2;
const CONNECTION_PROCESS: u64 = 3;

const CONNECTION_ACCEPTED_BY: u64 = 0;

const CONNECTION: live.Kind = .{
    name = "local connection",
    numbers = .{
        .{ name = "queued", unit = .bytes },
        .{ name = "sent", unit = .bytes },
        .{ name = "received", unit = .bytes },
        .{ name = "process id", has_peak = false },
    },
    links = .{ "accepted by" },
};

/// One connection for as long as it lives. The id of an ended one names nobody, also once its place is taken again.
pub const Peer := struct {
    index: u32 = 0;
    /// From 1; 0 only in the default.
    generation: u32 = 0;
};

pub const Received := struct {
    peer: Peer;
    /// Part of a stream: half of what the peer sent or several things at once. It stands until the next call of the
    /// listener and is never empty.
    bytes: Slice(*u8);
};

pub const Event := union {
    connected: Peer;
    /// The last event of a peer, once for each `connected`, whoever ended the connection and by whatever call.
    disconnected: Peer;
    data: Received;
};

const Stage := enum u8 {
    free;
    /// `poll` has not told of it.
    accepted;
    connected;
    /// Closed, and `poll` has not told of that.
    ended;
};

const Connection := struct {
    peer: Peer = .{};
    handle: Handle = 0;
    process_id: ?u32 = .none;
    stage: Stage = .free;
    /// The peer takes nothing more. What it sent before is still read to its end.
    is_send_closed: b8 = false;
    /// `context.clock.elapsed()` when it was accepted, and when a byte last went either way.
    opened: time.Duration = .{};
    moved: time.Duration = .{};
    received_bytes: u64 = 0;
    sent_bytes: u64 = 0;
    object: live.Object = .{};
    received: u8[BUFFER_BYTES] = .{};
    /// Queued by `send`, taken by the peer as it reads: `queued_count` bytes from `queued_head`. What the peer takes
    /// moves the head, and what is left moves to the front only where a send finds no room behind it.
    queued: u8[BUFFER_BYTES] = .{};
    queued_head: u64 = 0;
    queued_count: u64 = 0;
};

const ListenerState := struct {
    name: Name;
    endpoint: Endpoint;
    handle: Handle;
    object: live.Object;
    connections_max: u64;
    idle_max: ?time.Duration;
    generation: u32 = 0;
    /// Where the next poll starts, so one busy peer cannot starve the others.
    cursor: u64 = 0;
    /// One for each of `connections_max`.
    connections: Slice(*mut Connection);
};

pub const ListenerOptions := struct {
    connections_max: u64 = CONNECTIONS_USUAL;
    /// A connection over which nothing went for so long is ended, so that forgotten ones do not hold the few places.
    /// `.none` keeps them all.
    idle_max: ?time.Duration = .some(time.minutes(10));
    memory: *mut arena.Arena = context.allocator;
};

@opaque
pub const Listener := struct {
    state: *mut ListenerState;
};

/// Listens under `name`, and fails rather than take it from a process that does. What a dead process left there is
/// replaced. It allocates its state once and nothing after.
pub const Listener.create := fn(
    name: Name,
    options: ListenerOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Listener, Error)
requires options.connections_max > 0 and options.connections_max <= CONNECTIONS_MAX
{
    let state := options.memory.push_uninitialized(ListenerState, 1, site)!;
    // The two buffers of a connection need no clearing, so only what a free slot is read for is written.
    let connections := options.memory.push_uninitialized(Connection, options.connections_max, site)!;
    for index in 0 .. connections.count {
        let connection := &mut connections[index];
        connection.stage = .free;
        connection.peer = .{};
        connection.handle = 0;
        connection.is_send_closed = false;
        connection.queued_head = 0;
        connection.queued_count = 0;
    }
    let shown := name.text();
    @trace("interprocess.listen") {
        let endpoint := switch context.platform.endpoint(name) {
            case .value(endpoint): { endpoint };
            case .error(failure): { return .error(refused(shown, failure, "no place for a local listener", site)); };
        };
        let handle := switch context.platform.listen(&endpoint) {
            case .value(handle): { handle };
            case .error(failure): { return .error(refused(shown, failure, "a local listener did not start", site)); };
        };
        let object := context.live.open(&LISTENER, shown, site);
        context.live.capacity_set(object, LISTENER_CONNECTED, options.connections_max);
        state[0] = .{
            name,
            endpoint,
            handle,
            object,
            connections_max = options.connections_max,
            idle_max = options.idle_max,
            connections,
        };
        log.info("listening for local programs", .{ name = shown, endpoint = endpoint.text() }, site);
    }
    return .{ state = &mut state[0] };
};

/// Ends every connection and takes the name back.
#resource.Release
pub const Listener.destroy := fn(listener: *mut Listener) {
    let state := listener.state;
    for index in 0 .. state.connections_max {
        connection_end(state, index, "the listener ended");
    }
    context.platform.unlisten(&state.endpoint, state.handle);
    context.live.close(state.object);
    log.info("stopped listening for local programs", .{ name = state.name.text() });
};

/// For the line that tells a person where to connect.
pub const Listener.endpoint := fn(listener: *Listener) -> String {
    return listener.state.endpoint.text();
};

pub const Listener.connection_count := fn(listener: *Listener) -> u64 {
    let mut count: u64 = 0;
    for index in 0 .. listener.state.connections_max {
        count += if listener.state.connections[index].is_open() { 1 } else { 0 };
    }
    return count;
};

pub const ConnectionStatistics := struct {
    /// Of the program at the other end, where the system says it.
    process_id: ?u32;
    age: time.Duration;
    /// How long nothing went either way.
    idle: time.Duration;
    received_bytes: u64;
    sent_bytes: u64;
    /// Waiting for the peer to read, of `BUFFER_BYTES`.
    queued_bytes: u64;
};

/// `.none` for a peer that is gone.
pub const Listener.statistics := fn(listener: *Listener, peer: Peer) -> ?ConnectionStatistics {
    let index := connection_find(listener.state, peer)?;
    let connection := &listener.state.connections[index];
    let now := context.clock.elapsed();
    return .some(
        .{
            process_id = connection.process_id,
            age = now - connection.opened,
            idle = now - connection.moved,
            received_bytes = connection.received_bytes,
            sent_bytes = connection.sent_bytes,
            queued_bytes = connection.queued_count,
        },
    );
};

/// The next thing that happened, `.none` when nothing did. It never waits.
pub const Listener.poll := fn(listener: *mut Listener) -> ?Event {
    let state := listener.state;
    // Before others are accepted, who may need the places.
    for index in 0 .. state.connections_max {
        let connection := &mut state.connections[index];
        if connection.stage == .ended {
            connection.stage = .free;
            return .some(.disconnected(connection.peer));
        }
    }
    accept_pending(state);
    let now := context.clock.elapsed();
    for _ in 0 .. state.connections_max {
        let index := state.cursor;
        state.cursor = (index + 1) % state.connections_max;
        let connection := &mut state.connections[index];
        let peer := connection.peer;
        if connection.stage == .accepted {
            connection.stage = .connected;
            return .some(.connected(peer));
        }
        if connection.stage != .connected {
            continue;
        }
        // Answers leave before more work arrives, or a peer that sends faster than it reads would keep its own answers
        // queued until they overflow.
        connection.flush();
        let reason := switch context.platform.receive(connection.handle, connection.received[..]) {
            case .none: { "the peer is gone" };
            case .some(0): {
                if now - connection.moved < state.idle_max.or(time.nanoseconds(s64.maximum)) {
                    continue;
                }
                "nothing went over it for too long"
            };
            case .some(count): {
                connection.moved = now;
                connection.received_bytes += count;
                context.live.add(connection.object, CONNECTION_RECEIVED, count);
                log.count("interprocess.received_bytes", count);
                return .some(.data(.{ peer, bytes = connection.received[..count] }));
            };
        };
        connection_end(state, index, reason);
        connection.stage = .free;
        return .some(.disconnected(peer));
    }
    return .none;
};

/// Queues all of `bytes` for `peer` or none, without waiting. What the system takes leaves now, the rest at the next
/// polls. A peer that is not reading keeps its connection when this fails. After `.closed` the polls still give what
/// the peer sent before it left, and then its `disconnected`.
pub const Listener.send := fn(listener: *mut Listener, peer: Peer, bytes: Slice(*u8)) -> Result(void, Error) {
    if bytes.count > BUFFER_BYTES {
        return .error(.too_long(bytes.count));
    }
    let state := listener.state;
    let .some(index) := connection_find(state, peer) else {
        return .error(.closed);
    };
    let connection := &mut state.connections[index];
    connection.flush();
    if connection.is_send_closed {
        return .error(.closed);
    }
    let room := BUFFER_BYTES - connection.queued_count;
    if bytes.count > room {
        let name := state.name.text();
        log.warn("a local peer is not reading", .{ name, peer = peer.generation, queued = connection.queued_count });
        return .error(.not_reading(room));
    }
    connection.queue_make_room(bytes.count);
    let end := connection.queued_head + connection.queued_count;
    storage.copy(connection.queued[end .. end + bytes.count], bytes);
    connection.queued_count += bytes.count;
    connection.flush();
    if connection.is_send_closed {
        return .error(.closed);
    }
};

/// Ends the connection and drops what is queued for it. The next poll tells of it as of any other. A peer already gone
/// is fine.
pub const Listener.disconnect := fn(listener: *mut Listener, peer: Peer) {
    if let .some(index) := connection_find(listener.state, peer) {
        connection_end(listener.state, index, "disconnected by the listener");
    }
};

const Connection.is_open := fn(connection: *Connection) -> b8 {
    return connection.stage == .accepted or connection.stage == .connected;
};

const connection_find := fn(state: *ListenerState, peer: Peer) -> ?u64 {
    if peer.generation == 0 or peer.index >= state.connections_max {
        return .none;
    }
    let connection := &state.connections[peer.index];
    let is_found := connection.is_open() and connection.peer.generation == peer.generation;
    return if is_found { .some(peer.index) } else { .none };
};

/// Closes an open connection. One that `poll` told of keeps its place until `poll` tells of its end.
const connection_end := fn(state: *mut ListenerState, index: u64, reason: String) {
    let connection := &mut state.connections[index];
    if not connection.is_open() {
        return;
    }
    context.platform.close(connection.handle);
    log.info(
        "local peer disconnected",
        .{
            name = state.name.text(),
            peer = connection.peer.generation,
            process_id = connection.process_id,
            reason,
            received = connection.received_bytes,
            sent = connection.sent_bytes,
            dropped_bytes = connection.queued_count,
        },
    );
    context.live.close(connection.object);
    context.live.subtract(state.object, LISTENER_CONNECTED);
    connection.stage = if connection.stage == .connected { .ended } else { .free };
    connection.queued_count = 0;
    connection.queued_head = 0;
};

/// Moves what is queued to the front where the room behind it is too short for `added` more bytes, which `send` has
/// found to fit in the buffer as a whole.
const Connection.queue_make_room := fn(connection: *mut Connection, added: u64) {
    if connection.queued_head + connection.queued_count + added <= BUFFER_BYTES {
        return;
    }
    let kept := connection.queued_head .. connection.queued_head + connection.queued_count;
    let queue := &mut connection.queued;
    storage.move(queue[..], kept, 0);
    connection.queued_head = 0;
};

/// Hands the system what it takes of the queue, and drops the queue once the peer takes nothing more.
const Connection.flush := fn(connection: *mut Connection) {
    if connection.queued_count == 0 or connection.is_send_closed {
        return;
    }
    let head := connection.queued_head;
    if let .some(taken) := context.platform.send(
        connection.handle,
        connection.queued[head .. head + connection.queued_count],
    ) {
        connection.queued_head += taken;
        connection.queued_count -= taken;
        if connection.queued_count == 0 {
            connection.queued_head = 0;
        }
        if taken > 0 {
            connection.moved = context.clock.elapsed();
        }
        connection.sent_bytes += taken;
        context.live.add(connection.object, CONNECTION_SENT, taken);
        log.count("interprocess.sent_bytes", taken);
    } else {
        log.debug("a local peer takes nothing more", .{ dropped_bytes = connection.queued_count });
        connection.is_send_closed = true;
        connection.queued_count = 0;
        connection.queued_head = 0;
    }
    context.live.set(connection.object, CONNECTION_QUEUED, connection.queued_count);
};

/// Takes as many as may ever be connected and leaves the rest to the next poll, so a process that connects in a loop
/// cannot keep this one here.
const accept_pending := fn(state: *mut ListenerState) {
    for _ in 0 .. state.connections_max {
        let accepted := switch context.platform.accept(&state.endpoint, &mut state.handle) {
            case .connection(accepted): { accepted };
            case .nobody: { return; };
            case .stranger(user): {
                log.warn("a program of another user was refused", .{ name = state.name.text(), user });
                context.live.add(state.object, LISTENER_REFUSED_STRANGER);
                continue;
            };
            case .failed(code): {
                log.warn("a local connection was not accepted", .{ name = state.name.text(), code });
                context.live.failed(state.object, "a connection was not accepted");
                return;
            };
        };
        let mut place: ?u64 = .none;
        for index in 0 .. state.connections_max {
            if place is .none and state.connections[index].stage == .free {
                place = .some(index);
            }
        }
        let .some(index) := place else {
            // Closed at once, so the other side sees an end and not a connection that never answers.
            context.platform.close(accepted.handle);
            log.warn(
                "a local program was refused, all places are taken",
                .{ name = state.name.text(), process_id = accepted.process_id },
            );
            context.live.add(state.object, LISTENER_REFUSED_FULL);
            return;
        };
        state.generation = if state.generation == u32.maximum { 1 } else { state.generation + 1 };
        let object := context.live.open(&CONNECTION, state.name.text());
        context.live.capacity_set(object, CONNECTION_QUEUED, BUFFER_BYTES);
        context.live.link_set(object, CONNECTION_ACCEPTED_BY, state.object);
        context.live.set(object, CONNECTION_PROCESS, accepted.process_id.or(0));
        let connection := &mut state.connections[index];
        // Field by field, since the two buffers need no clearing, as when the listener made them.
        connection.peer = .{ index = convert.exact(u32, index), generation = state.generation };
        connection.handle = accepted.handle;
        connection.process_id = accepted.process_id;
        connection.object = object;
        connection.stage = .accepted;
        connection.is_send_closed = false;
        connection.opened = context.clock.elapsed();
        connection.moved = connection.opened;
        connection.received_bytes = 0;
        connection.sent_bytes = 0;
        connection.queued_head = 0;
        connection.queued_count = 0;
        context.live.add(state.object, LISTENER_CONNECTED);
        context.live.add(state.object, LISTENER_ACCEPTED);
        log.info(
            "local peer connected",
            .{ name = state.name.text(), peer = state.generation, process_id = accepted.process_id },
        );
    }
};

// The client.

/// The other end: this program, connected to one that listens. A listener ends a connection over which nothing went for
/// ten minutes, or for its own `ListenerOptions.idle_max`, so a client that only waits sends something now and then.
@opaque
pub const Client := struct {
    endpoint: Endpoint;
    /// `.none` once the connection is gone.
    handle: ?Handle;
    /// The listener takes nothing more. What it sent before is still read to its end.
    is_send_closed: b8 = false;
    object: live.Object;
};

/// Waits up to `timeout` for a listener that has too many others to look at. One that is not there is told at once.
pub const Client.connect := fn(
    name: Name,
    timeout: time.Duration = time.seconds(1),
    site: meta.Location = meta.caller(),
) -> Result(Client, Error) {
    return switch context.platform.endpoint(name) {
        case .value(endpoint): { connect_to(endpoint, timeout, site) };
        case .error(failure): { .error(refused(name.text(), failure, "no place for a local connection", site)) };
    };
};

/// Connects to an endpoint written out whole, for another program's protocol, such as Discord's `discord-ipc-0`.
pub const Client.connect_at := fn(
    endpoint: String,
    timeout: time.Duration = time.seconds(1),
    site: meta.Location = meta.caller(),
) -> Result(Client, Error) {
    let .some(whole) := Endpoint.from(endpoint) else {
        return .error(if endpoint.count > ENDPOINT_BYTES_MAX { .endpoint_too_long } else { .invalid_endpoint });
    };
    return connect_to(whole, timeout, site);
};

const connect_to := fn(endpoint: Endpoint, timeout: time.Duration, site: meta.Location) -> Result(Client, Error) {
    let started := context.clock.elapsed();
    let mut result: Result(Connected, Error) = .error(.not_listening);
    @trace("interprocess.connect") {
        result = context.platform.connect(&endpoint);
        let mut attempt: u64 = 0;
        while result is .error(.busy) and context.clock.elapsed() - started < timeout limit none {
            retry_wait(attempt);
            attempt += 1;
            result = context.platform.connect(&endpoint);
        }
    }
    return switch result {
        case .value(connected): {
            let process_id := connected.process_id;
            log.debug("connected to a local program", .{ endpoint = endpoint.text(), process_id }, site);
            let object := context.live.open(&CONNECTION, endpoint.text(), site);
            context.live.set(object, CONNECTION_PROCESS, process_id.or(0));
            .value(.{ endpoint, handle = .some(connected.handle), object })
        };
        case .error(failure): {
            .error(refused(endpoint.text(), failure, "no connection to a local program", site))
        };
    };
};

#resource.Release
pub const Client.close := fn(client: *mut Client) {
    if let .some(handle) := client.handle {
        context.platform.close(handle);
        client.handle = .none;
    }
    context.live.close(client.object);
    client.object = .{};
};

const Client.lost := fn(client: *mut Client) -> Error {
    log.info("the local program is gone", .{ endpoint = client.endpoint.text() });
    context.live.failed(client.object, "the other side is gone");
    if let .some(handle) := client.handle {
        context.platform.close(handle);
    }
    client.handle = .none;
    return .closed;
};

/// Whether the other side was there at the last `send` or `receive`. When it is not, `receive` may still have what it
/// sent before it left, so a loop that reads ends at `.closed` and not here.
pub const Client.is_connected := fn(client: *Client) -> b8 {
    return client.handle is .some(_) and not client.is_send_closed;
};

/// Sends all of `bytes`, waiting up to `timeout` for a peer that is not reading, since half a message is worse than a
/// short wait. After `.closed`, `receive` still gives what the other side sent before it left.
pub const Client.send := fn(
    client: *mut Client,
    bytes: Slice(*u8),
    timeout: time.Duration = time.seconds(1),
) -> Result(void, Error) {
    let .some(handle) := client.handle else {
        return .error(.closed);
    };
    if client.is_send_closed {
        return .error(.closed);
    }
    let started := context.clock.elapsed();
    let mut sent: u64 = 0;
    let mut waits: u64 = 0;
    @trace("interprocess.send") {
        while sent < bytes.count limit none {
            let .some(taken) := context.platform.send(handle, bytes[sent..]) else {
                client.is_send_closed = true;
                return .error(.closed);
            };
            sent += taken;
            if taken > 0 {
                waits = 0;
                continue;
            }
            if context.clock.elapsed() - started >= timeout {
                let endpoint := client.endpoint.text();
                log.warn("a local program is not reading", .{ endpoint, sent, count = bytes.count });
                return .error(.not_reading(sent));
            }
            retry_wait(waits);
            waits += 1;
        }
    }
    context.live.add(client.object, CONNECTION_SENT, bytes.count);
    log.count("interprocess.sent_bytes", bytes.count);
};

/// Moves what has arrived into `into` and returns how much, 0 when nothing waits. It never waits itself.
pub const Client.receive := fn(client: *mut Client, into: Slice(*mut u8)) -> Result(u64, Error)
requires into.count > 0
{
    let .some(handle) := client.handle else {
        return .error(.closed);
    };
    let .some(count) := context.platform.receive(handle, into) else {
        return .error(client.lost());
    };
    context.live.add(client.object, CONNECTION_RECEIVED, count);
    log.count("interprocess.received_bytes", count);
    return count;
};

/// Whether the platform can wait for bytes, so that `Client.receive_wait` sleeps. Where it cannot, it only looks.
pub const can_wait := fn() -> b8 {
    return context.platform.receive_wait is .some(_);
};

/// `receive`, after a sleep of at most `timeout` that the first byte, the other side's leaving or a signal ends. 0 when
/// the time passed with nothing. Where `can_wait` is false it is `receive`, and the caller sleeps in its own way.
pub const Client.receive_wait := fn(
    client: *mut Client,
    into: Slice(*mut u8),
    timeout: time.Duration,
) -> Result(u64, Error)
requires into.count > 0
{
    let .some(handle) := client.handle else {
        return .error(.closed);
    };
    if let .some(wait) := context.platform.receive_wait {
        // Rounded up, so that the last wait does not turn into many of zero.
        let nanoseconds := if timeout.nanoseconds() < 0 { 0 } else { timeout.nanoseconds() };
        let milliseconds := convert.saturate(
            s32,
            (nanoseconds + NANOSECONDS_PER_MILLISECOND - 1) / NANOSECONDS_PER_MILLISECOND,
        );
        wait(context.platform, handle, milliseconds);
    }
    return client.receive(into);
};

// The names in use.

pub const ListError := union {
    /// How many programs listen, more than `into` has room for.
    too_many: u64;
    failed: Error;
};

/// The names a program of this user listens under now, sorted. What a crash left behind is not among them.
pub const list := fn(into: Slice(*mut Name)) -> Result(Slice(*mut Name), ListError) {
    let count := switch context.platform.names(into) {
        case .value(count): { count };
        case .error(failure): { return .error(.failed(failure)); };
    };
    if count > into.count {
        return .error(.too_many(count));
    }
    let names := into[..count];
    slice.sort_by(names, fn(left, right) left.text().compare(right.text()));
    return names;
};

// Frames: a length before every message, so that a stream carries whole ones.

/// What goes before a message of `count` bytes, its length with the lowest byte first; `.none` for an empty message and
/// one longer than `FRAME_BYTES_MAX`.
pub const frame_header := fn(count: u64) -> ?u8[FRAME_HEADER_BYTES] {
    if count == 0 or count > FRAME_BYTES_MAX {
        return .none;
    }
    let mut header: u8[FRAME_HEADER_BYTES] = .{};
    for index in 0 .. FRAME_HEADER_BYTES {
        header[index] = convert.truncate(u8, count >> (8 * index));
    }
    return .some(header);
};

pub const Frame := union {
    /// The header or the message has not all arrived.
    partial;
    /// The peer announced more than `FRAME_BYTES_MAX`, or nothing. Drop its connection.
    invalid: u64;
    /// The first message of the stream, whose frame takes `FRAME_HEADER_BYTES` more than it.
    message: Slice(*u8);
};

/// Reads the frame at the front of `bytes`.
pub const frame_read := fn(bytes: Slice(*u8)) -> Frame {
    if bytes.count < FRAME_HEADER_BYTES {
        return .partial;
    }
    let mut count: u64 = 0;
    for index in 0 .. FRAME_HEADER_BYTES {
        count |= u64.(bytes[index]) << (8 * index);
    }
    if count == 0 or count > FRAME_BYTES_MAX {
        return .invalid(count);
    }
    if bytes.count < FRAME_HEADER_BYTES + count {
        return .partial;
    }
    return .message(bytes[FRAME_HEADER_BYTES .. FRAME_HEADER_BYTES + count]);
};
