//! Unix sockets between the programs of one user. A listener's socket is in a directory only that user may enter, is
//! open to nobody else from the moment it has a name, and either side asks the kernel who the other is. Who listens
//! holds a lock on a file beside the socket for as long, so a name has one listener, and a look at who listens connects
//! to nobody.
//! `std/platform/interprocess` is the module over it.
scope local_socket;

const code := scope "std/os/linux/code";
const convert := scope "std/convert";
const file := scope "std/os/linux/file";
const interprocess := scope "std/platform/interprocess";
const platform := scope "std/platform";
const text := scope "std/text";

const UNIX: u16 = 1;
const STREAM: s32 = 1;
const NOT_BLOCKING: s32 = 0o4000;
const CLOSE_ON_EXECUTE: s32 = 0o2000000;

const LEVEL_SOCKET: s32 = 1;
const PEER_CREDENTIALS: s32 = 17;

const SEND_WITHOUT_SIGNAL: s32 = 0x4000;

const POLL_READABLE: u16 = 0x1;

const ADDRESS_IN_USE: s32 = 98;
const CONNECTION_ABORTED: s32 = 103;
const CONNECTION_REFUSED: s32 = 111;

/// Few, since a person or one script connects here, and a process in a loop finds it full.
const BACKLOG: s32 = 4;

const DIRECTORY_PERMISSIONS: u16 = 0o700;
const SOCKET_PERMISSIONS: u32 = 0o600;

const SUFFIX := ".sock";
const LOCK_SUFFIX := ".lock";

@c_layout
const SocketAddress := struct {
    family: u16 = UNIX;
    path: u8[108] = .{};
};

@c_layout
const Credentials := struct {
    process: s32 = 0;
    user: u32 = 0;
    group: u32 = 0;
};

@c_layout
const PollEntry := struct {
    descriptor: s32 = -1;
    wanted: u16 = 0;
    ready: u16 = 0;
};

@c_import(.{ library = "c", symbol = "socket" })
const socket_open: fn(family: s32, kind: s32, protocol: s32) -> s32;

@c_import(.{ library = "c", symbol = "bind" })
const socket_bind: fn(socket: s32, address: *SocketAddress, bytes: u32) -> s32;

@c_import(.{ library = "c", symbol = "listen" })
const socket_listen: fn(socket: s32, backlog: s32) -> s32;

@c_import(.{ library = "c" })
const accept4: fn(socket: s32, address: ?*mut SocketAddress, bytes: ?*mut u32, flags: s32) -> s32;

@c_import(.{ library = "c", symbol = "connect" })
const socket_connect: fn(socket: s32, address: *SocketAddress, bytes: u32) -> s32;

@c_import(.{ library = "c" })
const getsockopt: fn(socket: s32, level: s32, option: s32, value: *mut Credentials, bytes: *mut u32) -> s32;

@c_import(.{ library = "c", symbol = "recv" })
const socket_receive: fn(socket: s32, into: *mut u8, count: u64, flags: s32) -> s64;

@c_import(.{ library = "c" })
const poll: fn(entries: *mut PollEntry, count: u64, timeout_milliseconds: s32) -> s32;

@c_import(.{ library = "c", symbol = "send" })
const socket_send: fn(socket: s32, bytes: *u8, count: u64, flags: s32) -> s64;

@c_import(.{ library = "c" })
const fchmod: fn(descriptor: s32, mode: u32) -> s32;

@c_import(.{ library = "c" })
const getuid: fn() -> u32;

const SOCKET_ADDRESS_BYTES: u32 = 110;

const failed := fn(operation: platform.Operation, number: s32) -> interprocess.Error {
    return .failed(.{ operation, code = number });
};

const handle_of := fn(descriptor: s32) -> interprocess.Handle {
    return interprocess.Handle.(convert.exact(u64, descriptor));
};

/// Of a listener too, which has its socket in the lower half and the file of its lock in the upper one.
const descriptor_of := fn(handle: interprocess.Handle) -> s32 {
    return convert.exact(s32, u64.(handle) & 0xFFFFFFFF);
};

/// An endpoint and an address have the same room for a path.
const address_of := fn(of: *interprocess.Endpoint) -> SocketAddress {
    return .{ path = of.bytes };
};

/// `$XDG_RUNTIME_DIR/nya`, and without that variable, as in a container, a directory of the user's own under `/tmp`. In
/// `/tmp` itself another user could take the name first and be sent every command. It is made when missing, and refused
/// unless it is a directory, no link to one, and this user's alone.
const directory := fn() -> Result(String, interprocess.Error) {
    let runtime := context.environment.variable("XDG_RUNTIME_DIR").or("");
    let path := if runtime.count > 0 { f"{runtime}/nya" } else { f"/tmp/nya-{getuid()}" };
    if let .error(.refused(number)) := file.directory_create(path, DIRECTORY_PERMISSIONS) and number != code.EXISTS {
        return .error(failed(.directory, number));
    }
    return switch file.status(path, false) {
        case .value(status): {
            if status.kind != file.MODE_DIRECTORY or not status.is_owned or (status.permissions & 0o077) != 0 {
                return .error(.not_private);
            }
            .value(path)
        };
        case .error(.refused(number)): { .error(failed(.directory, number)) };
    };
};

pub const endpoint := fn(
    _: *mut platform.Table,
    name: interprocess.Name,
) -> Result(interprocess.Endpoint, interprocess.Error) {
    let place := directory()!;
    let .some(found) := interprocess.Endpoint.from(f"{place}/{name.text()}{SUFFIX}") else {
        return .error(.endpoint_too_long);
    };
    return found;
};

/// The file whose lock says who listens on `place`. It stays when the listener goes: one removed could be locked by one
/// program while another makes it anew.
const lock_path := fn(place: *interprocess.Endpoint) -> String {
    return f"{text.strip_suffix(place.text(), SUFFIX).or(place.text())}{LOCK_SUFFIX}";
};

/// Whether a process listens on `place`, and it is no file a crash left behind. The lock of a process goes with it.
const is_live := fn(place: *interprocess.Endpoint) -> b8 {
    let .value(opened) := file.open(lock_path(place), file.READ, 0) else {
        return false;
    };
    defer file.close(opened);
    return file.range_is_locked(opened, 0, 1).or(false);
};

/// Whether something accepts connections on `place`, which asks by making one. A socket whose listener is gone refuses.
const is_answered := fn(place: *interprocess.Endpoint) -> b8 {
    let socket := socket_open(UNIX, STREAM | CLOSE_ON_EXECUTE | NOT_BLOCKING, 0);
    if socket < 0 {
        return false;
    }
    defer file.close(socket);
    let address := address_of(place);
    return socket_connect(socket, &address, SOCKET_ADDRESS_BYTES) == 0 or code.last() == code.WOULD_BLOCK;
};

pub const listen := fn(
    _: *mut platform.Table,
    place: *interprocess.Endpoint,
) -> Result(interprocess.Handle, interprocess.Error) {
    let lock := switch file.open(lock_path(place), file.READ_WRITE | file.CREATE, SOCKET_PERMISSIONS) {
        case .value(opened): { opened };
        case .error(.refused(number)): { return .error(failed(.listen, number)); };
    };
    defer(.error) file.close(lock);
    switch file.range_lock(lock, 0, 1, true, false) {
        case .value(true): {};
        case .value(false): { return .error(.name_taken); };
        case .error(.refused(number)): { return .error(failed(.listen, number)); };
    }
    // Whoever made a socket that is still there is gone, or its lock file was cleaned away under it, as in `/tmp`. Only
    // a socket left there is asked, so a listener sees such a connect in no other case.
    if is_answered(place) {
        return .error(.name_taken);
    }
    if let .error(.refused(number)) := file.remove(place.text()) and number != code.NO_ENTRY {
        return .error(failed(.listen, number));
    }
    let socket := socket_open(UNIX, STREAM | CLOSE_ON_EXECUTE | NOT_BLOCKING, 0);
    if socket < 0 {
        return .error(failed(.listen, code.last()));
    }
    defer(.error) file.close(socket);
    // The file takes the permissions its socket has when it is bound, so it is at no time open to others, and no mask
    // of the whole process has to change for it.
    if fchmod(socket, SOCKET_PERMISSIONS) != 0 {
        return .error(failed(.listen, code.last()));
    }
    let address := address_of(place);
    if socket_bind(socket, &address, SOCKET_ADDRESS_BYTES) != 0 {
        let number := code.last();
        // Something that knows of no lock made it since.
        return .error(if number == ADDRESS_IN_USE { .name_taken } else { failed(.listen, number) });
    }
    if socket_listen(socket, BACKLOG) != 0 {
        let number := code.last();
        _ = file.remove(place.text());
        return .error(failed(.listen, number));
    }
    return interprocess.Handle.(convert.exact(u64, socket) | (convert.exact(u64, lock) << 32));
};

/// The lock goes last, or the socket removed could be the next listener's.
pub const unlisten := fn(_: *mut platform.Table, place: *interprocess.Endpoint, listener: interprocess.Handle) {
    // One that stays is replaced by the next listener.
    _ = file.remove(place.text());
    file.close(descriptor_of(listener));
    file.close(convert.exact(s32, u64.(listener) >> 32));
};

/// The program at the other end, which the kernel noted as it connected or began to listen.
const peer_of := fn(socket: s32) -> ?Credentials {
    let mut peer: Credentials = .{};
    let mut bytes: u32 = 12;
    let answer := getsockopt(socket, LEVEL_SOCKET, PEER_CREDENTIALS, &mut peer, &mut bytes);
    return if answer == 0 { .some(peer) } else { .none };
};

const connected := fn(socket: s32, peer: Credentials) -> interprocess.Connected {
    // 0 stands for a program this one cannot see, as from outside a container.
    let process_id: ?u32 = if peer.process > 0 { .some(convert.exact(u32, peer.process)) } else { .none };
    return .{ handle = handle_of(socket), process_id };
};

pub const accept := fn(
    _: *mut platform.Table,
    _: *interprocess.Endpoint,
    listener: *mut interprocess.Handle,
) -> interprocess.Accepted {
    let socket := accept4(descriptor_of(*listener), .none, .none, NOT_BLOCKING | CLOSE_ON_EXECUTE);
    if socket < 0 {
        let number := code.last();
        // A signal, or a peer that left while it waited, says nothing about the next one.
        let is_nobody := number == code.WOULD_BLOCK or number == code.INTERRUPTED or number == CONNECTION_ABORTED;
        return if is_nobody { .nobody } else { .failed(number) };
    }
    // The permissions keep other users out; this holds where a directory or a file system did not.
    let .some(peer) := peer_of(socket) else {
        file.close(socket);
        return .stranger(.none);
    };
    if peer.user != getuid() {
        file.close(socket);
        return .stranger(.some(peer.user));
    }
    return .connection(connected(socket, peer));
};

pub const connect := fn(
    _: *mut platform.Table,
    place: *interprocess.Endpoint,
) -> Result(interprocess.Connected, interprocess.Error) {
    let socket := socket_open(UNIX, STREAM | CLOSE_ON_EXECUTE | NOT_BLOCKING, 0);
    if socket < 0 {
        return .error(failed(.connect, code.last()));
    }
    defer(.error) file.close(socket);
    let address := address_of(place);
    // A local connect is done at once or not at all.
    if socket_connect(socket, &address, SOCKET_ADDRESS_BYTES) != 0 {
        let number := code.last();
        return .error(
            switch number {
                case code.NO_ENTRY, CONNECTION_REFUSED: { .not_listening };
                case code.DENIED, code.NOT_PERMITTED: { .not_private };
                case code.WOULD_BLOCK: { .busy };
                case _: { failed(.connect, number) };
            },
        );
    }
    // An endpoint written out whole may be where any user can take the name first, as in `/tmp`.
    let .some(peer) := peer_of(socket) else {
        return .error(.not_private);
    };
    if peer.user != getuid() {
        return .error(.not_private);
    }
    return connected(socket, peer);
};

/// Neither of them says anything about the other side.
const is_later := fn() -> b8 {
    let number := code.last();
    return number == code.WOULD_BLOCK or number == code.INTERRUPTED;
};

pub const receive := fn(_: *mut platform.Table, connection: interprocess.Handle, into: Slice(*mut u8)) -> ?u64 {
    let count := socket_receive(descriptor_of(connection), into.start, into.count, 0);
    if count < 0 {
        return if is_later() { .some(0) } else { .none };
    }
    // A stream that gives nothing without a failure has ended.
    return if count == 0 { .none } else { .some(convert.exact(u64, count)) };
};

pub const receive_wait := fn(_: *mut platform.Table, connection: interprocess.Handle, timeout_milliseconds: s32) {
    let mut entry: PollEntry = .{ descriptor = descriptor_of(connection), wanted = POLL_READABLE };
    // Bytes, a hang-up and an error all end the wait; a signal ends it early. The next `receive` tells which.
    _ = poll(&mut entry, 1, timeout_milliseconds);
};

pub const send := fn(_: *mut platform.Table, connection: interprocess.Handle, bytes: Slice(*u8)) -> ?u64 {
    // Without the flag a peer that closes meanwhile would end this program by a signal.
    let count := socket_send(descriptor_of(connection), bytes.start, bytes.count, SEND_WITHOUT_SIGNAL);
    if count < 0 {
        return if is_later() { .some(0) } else { .none };
    }
    return .some(convert.exact(u64, count));
};

pub const close := fn(_: *mut platform.Table, connection: interprocess.Handle) {
    file.close(descriptor_of(connection));
};

pub const names := fn(_: *mut platform.Table, into: Slice(*mut interprocess.Name)) -> Result(u64, interprocess.Error) {
    let place := directory()!;
    let mut listing := switch file.Listing.open(place) {
        case .value(opened): { opened };
        case .error(.refused(number)): { return .error(failed(.list, number)); };
    };
    defer listing.close();
    let mut count: u64 = 0;
    loop limit none {
        let entry := switch listing.next() {
            case .value(.some(entry)): { entry };
            case .value(.none): { return count; };
            case .error(.refused(number)): { return .error(failed(.list, number)); };
        };
        let .value(leaf) := text.from_utf8(entry) else {
            continue;
        };
        if let .some(stem) := text.strip_suffix(leaf, SUFFIX) and let .value(name) := interprocess.Name.parse(stem) {
            let .some(found) := interprocess.Endpoint.from(f"{place}/{leaf}") else {
                continue;
            };
            if is_live(&found) {
                if count < into.count {
                    into[count] = name;
                }
                count += 1;
            }
        }
    }
};
