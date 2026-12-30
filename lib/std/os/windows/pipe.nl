//! Named pipes between the programs of one user. The names are the machine's, so each user has a part of them of their
//! own, a pipe lets in nobody but its user and the system, and a client asks who owns the pipe before it sends
//! anything.
//! `std/platform/interprocess` is the module over it.
scope pipe;

const code := scope "std/os/windows/code";
const convert := scope "std/convert";
const hash := scope "std/hash";
const interprocess := scope "std/platform/interprocess";
const math := scope "std/math";
const platform := scope "std/platform";
const security := scope "std/os/windows/security";
const text := scope "std/text";

const SEPARATOR := "\\";
const NAMESPACE := "\\\\.\\pipe\\";

/// Every connection, the pipe that waits for the next client, and the one a full listener accepts only to close.
const INSTANCES_MAX: u32 = convert.exact(u32, interprocess.CONNECTIONS_MAX) + 2;

const BUFFER_BYTES: u32 = 16384;

const OPEN_BOTH_WAYS: u32 = 3;
/// Refuses a name that another process already has, where the pipe would else become one more of that process's.
const OPEN_FIRST: u32 = 0x80000;

/// Bytes, no waiting, and nobody from another machine.
const MODE_BYTES_NO_WAIT: u32 = 1;
const MODE_LOCAL_ONLY: u32 = 8;

const ACCESS_READ_WRITE: u32 = 0xC0000000;
const OPEN_EXISTING: u32 = 3;
/// The other side may learn who connected, never act as them.
const IDENTIFICATION_ONLY: u32 = 0x110000;

@c_layout
const FoundFile := struct {
    attributes: u32 = 0;
    times: u32[6] = .{};
    sizes: u32[2] = .{};
    reserved: u32[2] = .{};
    name: u8[260] = .{};
    short_name: u8[14] = .{};
};

@c_import(.{ library = "kernel32", symbol = "CreateNamedPipeA" })
const pipe_create: fn(
    name: *u8,
    open_mode: u32,
    pipe_mode: u32,
    instances_max: u32,
    out_bytes: u32,
    in_bytes: u32,
    timeout: u32,
    attributes: *security.SecurityAttributes,
) -> u64;

@c_import(.{ library = "kernel32", symbol = "ConnectNamedPipe" })
const pipe_accept: fn(pipe: u64, overlapped: ?*mut u8) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetNamedPipeClientProcessId" })
const pipe_client: fn(pipe: u64, process: *mut u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetNamedPipeServerProcessId" })
const pipe_server: fn(pipe: u64, process: *mut u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "SetNamedPipeHandleState" })
const pipe_mode_set: fn(pipe: u64, mode: *u32, count_max: ?*u32, timeout: ?*u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "CreateFileA" })
const file_open: fn(
    name: *u8,
    access: u32,
    share: u32,
    attributes: ?*security.SecurityAttributes,
    disposition: u32,
    flags: u32,
    template: u64,
) -> u64;

@c_import(.{ library = "kernel32", symbol = "ReadFile" })
const file_read: fn(file: u64, into: *mut u8, count: u32, read: *mut u32, overlapped: ?*mut u8) -> s32;

@c_import(.{ library = "kernel32", symbol = "WriteFile" })
const file_write: fn(file: u64, bytes: *u8, count: u32, written: *mut u32, overlapped: ?*mut u8) -> s32;

@c_import(.{ library = "kernel32", symbol = "CloseHandle" })
const handle_close: fn(handle: u64) -> s32;

@c_import(.{ library = "kernel32", symbol = "FindFirstFileA" })
const find_first: fn(pattern: *u8, found: *mut FoundFile) -> u64;

@c_import(.{ library = "kernel32", symbol = "FindNextFileA" })
const find_next: fn(search: u64, found: *mut FoundFile) -> s32;

@c_import(.{ library = "kernel32", symbol = "FindClose" })
const find_close: fn(search: u64) -> s32;

const failed := fn(operation: platform.Operation) -> interprocess.Error {
    return .failed(.{ operation, code = code.last() });
};

/// This user's part of the names, `nya\<digest>\`: an id does not fit a name, its digest does.
const user_directory := fn(operation: platform.Operation) -> Result(String, interprocess.Error) {
    let .value(user) := security.user() else {
        return .error(failed(operation));
    };
    let digest := hash.wyhash(user.bytes());
    return f"nya{SEPARATOR}{digest:016x}{SEPARATOR}";
};

pub const endpoint := fn(
    _: *mut platform.Table,
    name: interprocess.Name,
) -> Result(interprocess.Endpoint, interprocess.Error) {
    let directory := user_directory(.directory)!;
    let .some(found) := interprocess.Endpoint.from(f"{NAMESPACE}{directory}{name.text()}") else {
        return .error(.endpoint_too_long);
    };
    return found;
};

/// One pipe that waits for a client. The user owns it, and not the administrators a raised token would name, so that a
/// client can check. Without a list of who gets in there is no pipe, since by default everybody may read one.
const instance_create := fn(place: *interprocess.Endpoint, is_first: b8) -> Result(u64, code.Refused) {
    let mut descriptor := security.Descriptor.pipe()!;
    defer descriptor.release();
    let attributes := descriptor.attributes();
    let handle := pipe_create(
        &place.bytes[0],
        if is_first { OPEN_BOTH_WAYS | OPEN_FIRST } else { OPEN_BOTH_WAYS },
        MODE_BYTES_NO_WAIT | MODE_LOCAL_ONLY,
        INSTANCES_MAX,
        BUFFER_BYTES,
        BUFFER_BYTES,
        0,
        &attributes,
    );
    if handle == code.HANDLE_NONE {
        return .error(.refused(code.last()));
    }
    return handle;
};

pub const listen := fn(
    _: *mut platform.Table,
    place: *interprocess.Endpoint,
) -> Result(interprocess.Handle, interprocess.Error) {
    return switch instance_create(place, true) {
        case .value(handle): { .value(interprocess.Handle.(handle)) };
        case .error(.refused(number)): {
            // What the system answers when the first pipe of a name is not the first.
            .error(
                if number == code.ACCESS_DENIED {
                    .name_taken
                } else {
                    .failed(.{ operation = .listen, code = number })
                },
            )
        };
    };
};

/// A pipe's name lasts as long as a pipe of it.
pub const unlisten := fn(_: *mut platform.Table, _: *interprocess.Endpoint, listener: interprocess.Handle) {
    if u64.(listener) != code.HANDLE_NONE {
        handle_close(u64.(listener));
    }
};

pub const accept := fn(
    _: *mut platform.Table,
    place: *interprocess.Endpoint,
    listener: *mut interprocess.Handle,
) -> interprocess.Accepted {
    // One that could not be made the last time is tried again, so running out of handles once is not forever.
    if u64.(*listener) == code.HANDLE_NONE {
        switch instance_create(place, false) {
            case .value(handle): { *listener = interprocess.Handle.(handle); };
            case .error(.refused(number)): { return .failed(number); };
        }
    }
    let waiting := u64.(*listener);
    // Without waiting it succeeds only to say that a client may come now, and names the one that came as a failure.
    if pipe_accept(waiting, .none) != 0 {
        return .nobody;
    }
    switch code.last() {
        case code.PIPE_LISTENING: { return .nobody; };
        // The second one left again, and what it wrote is there to read. Disconnecting the pipe would drop that, so a
        // pipe serves one client and is closed.
        case code.PIPE_CONNECTED, code.NO_DATA: {};
        case _: { return .failed(code.last()); };
    }
    // The pipe that waited is the connection now, so another has to wait in its place.
    *listener = interprocess.Handle.(instance_create(place, false).or(code.HANDLE_NONE));
    let mut process: u32 = 0;
    let is_known := pipe_client(waiting, &mut process) != 0;
    return .connection(connected(waiting, is_known, process));
};

const connected := fn(handle: u64, is_known: b8, process: u32) -> interprocess.Connected {
    return .{ handle = interprocess.Handle.(handle), process_id = if is_known { .some(process) } else { .none } };
};

pub const connect := fn(
    _: *mut platform.Table,
    place: *interprocess.Endpoint,
) -> Result(interprocess.Connected, interprocess.Error) {
    let handle := file_open(&place.bytes[0], ACCESS_READ_WRITE, 0, .none, OPEN_EXISTING, IDENTIFICATION_ONLY, 0);
    if handle == code.HANDLE_NONE {
        return .error(
            switch code.last() {
                case code.FILE_NOT_FOUND: { .not_listening };
                case code.ACCESS_DENIED: { .not_private };
                // The one pipe that waits is taken until the listener looks and puts out another.
                case code.PIPE_BUSY: { .busy };
                case _: { failed(.connect) };
            },
        );
    }
    defer(.error) handle_close(handle);
    owner_check(handle)!;
    let mode := MODE_BYTES_NO_WAIT;
    if pipe_mode_set(handle, &mode, .none, .none) == 0 {
        return .error(failed(.connect));
    }
    let mut process: u32 = 0;
    let is_known := pipe_server(handle, &mut process) != 0;
    return connected(handle, is_known, process);
};

/// A name proves nothing where any account may take it, so the pipe itself is asked who owns it.
const owner_check := fn(handle: u64) -> Result(void, interprocess.Error) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let .value(theirs) := security.owner(handle, security.KERNEL_OBJECT) else {
        return .error(.not_private);
    };
    let .value(ours) := security.user() else {
        return .error(failed(.connect));
    };
    if theirs != ours {
        return .error(.not_private);
    }
};

pub const receive := fn(_: *mut platform.Table, connection: interprocess.Handle, into: Slice(*mut u8)) -> ?u64 {
    let mut count: u32 = 0;
    let asked := convert.exact(u32, math.min(into.count, BUFFER_BYTES));
    if file_read(u64.(connection), into.start, asked, &mut count, .none) == 0 {
        return if code.last() == code.NO_DATA { .some(0) } else { .none };
    }
    // Nothing without a failure is only a pipe with nothing in it; an ended one fails.
    return .some(count);
};

pub const send := fn(_: *mut platform.Table, connection: interprocess.Handle, bytes: Slice(*u8)) -> ?u64 {
    let mut count: u32 = 0;
    let given := convert.exact(u32, math.min(bytes.count, BUFFER_BYTES));
    if file_write(u64.(connection), bytes.start, given, &mut count, .none) == 0 {
        return .none;
    }
    return .some(count);
};

pub const close := fn(_: *mut platform.Table, connection: interprocess.Handle) {
    // Without disconnecting the pipe first, which would drop what the other side has not read.
    handle_close(u64.(connection));
};

pub const names := fn(_: *mut platform.Table, into: Slice(*mut interprocess.Name)) -> Result(u64, interprocess.Error) {
    let directory := user_directory(.list)!;
    let mut found: FoundFile = .{};
    let search := find_first("\\\\.\\pipe\\*\0".start, &mut found);
    if search == code.HANDLE_NONE {
        return .error(failed(.list));
    }
    defer find_close(search);
    let mut count: u64 = 0;
    let mut is_more := true;
    // Every pipe of the machine, each with a server as long as it is listed.
    while is_more limit none {
        if
            let .value(whole) := text.from_c(&found.name[0])
            and let .some(stem) := text.strip_prefix(whole, directory)
            and let .value(name) := interprocess.Name.parse(stem)
            {
                if count < into.count {
                    into[count] = name;
                }
                count += 1;
            }
        is_more = find_next(search, &mut found) != 0;
    }
    return count;
};
