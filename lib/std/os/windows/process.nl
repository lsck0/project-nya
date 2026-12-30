//! Processes as Windows offers them: starting one, its pipes, its end, what it costs, and what this program holds.
//! `std/process` is the module over it.
//!
//! No handle of this program is ever one that children inherit. A start makes copies of the three streams, which are, for
//! the length of the call, and names them to the system as all that this child gets.
scope process;

const arena := scope "std/arena";
const code := scope "std/os/windows/code";
const convert := scope "std/convert";
const files := scope "std/os/windows/file";
const math := scope "std/math";
const meta := scope "std/meta";
const paths := scope "std/path";
const raw := scope "std/os/raw";
const security := scope "std/os/windows/security";
const text := scope "std/text";
const time := scope "std/os/windows/time";

pub const HANDLE_NONE: u64 = code.HANDLE_NONE;

const NANOSECONDS_PER_MILLISECOND: u64 = 1000000;

/// What a handle still open answers for its program's exit code.
const STILL_RUNNING: u32 = 259;
/// What the system ends a program with that lets Ctrl-C end it.
const EXIT_CONTROL_C: u32 = 0xC000013A;
/// The codes a shell has for a program that Ctrl-C ended and for one that was killed, so all targets have the same.
const EXIT_INTERRUPTED: u8 = 130;
const EXIT_KILLED: u32 = 137;
/// For a code past the one byte that every target has, as the number of a crash is, and never 0, which its last byte
/// may be.
const EXIT_PAST_BYTE: u8 = 255;

const RIGHT_ASK: u32 = 0x1000;

const START_WITH_STREAMS: u32 = 0x100;
const CREATE_GROUP: u32 = 0x200;
const CREATE_WIDE_VARIABLES: u32 = 0x400;
const CREATE_WITH_ATTRIBUTES: u32 = 0x80000;
const CREATE_WITHOUT_WINDOW: u32 = 0x8000000;
const ATTRIBUTE_HANDLES: u64 = 0x20002;
const ATTRIBUTE_JOBS: u64 = 0x2000D;
const ATTRIBUTES_MAX: u32 = 2;

const SAME_ACCESS: u32 = 2;
const CLOSES_SOURCE: u32 = 1;
/// The first of the numbers the system has for its three streams, the others one and two below it.
const STANDARD_INPUT: u32 = 0xFFFFFFF6;

const CONTROL_BREAK: u32 = 1;

const JOB_ACCOUNTING: s32 = 1;
const JOB_LIMITS: s32 = 9;
const PROCESS_MEMORY: s32 = 3;
const OBJECT_KIND: s32 = 2;

const WAIT_DONE: u32 = 0;
const WAIT_FAILED: u32 = u32.maximum;
const WAIT_FOREVER: u32 = u32.maximum;
/// The longest a wait takes that is not one without end.
const WAIT_MILLISECONDS_MAX: u64 = 0xFFFFFFFE;
/// How many handles one wait takes.
pub const WAITS_MAX: u64 = 64;

const PIPE_FROM_CLIENT: u32 = 1;
const PIPE_TO_CLIENT: u32 = 2;
/// Refuses a name that is there already, and starts each call without waiting for its end.
const PIPE_FIRST_AND_ASYNCHRONOUS: u32 = 0x40080000;
const PIPE_LOCAL_ONLY: u32 = 8;
/// What the system keeps of a pipe before a writer has to wait.
const PIPE_KEPT_BYTES: u32 = 65536;
const PIPE_NAME_ATTEMPTS_MAX: u32 = 64;
const GENERIC_READ: u32 = 0x80000000;
const GENERIC_WRITE: u32 = 0x40000000;
const OPEN_EXISTING: u32 = 3;

/// What one read takes from a pipe, and one write gives.
const PIPE_BYTES: u64 = 16384;

const FILE_DISK: u32 = 1;
const FILE_DEVICE: u32 = 2;
const FILE_PIPE: u32 = 3;

const PATH_UNITS_MAX: u64 = 32768;
/// The first room for the ids of all processes.
const IDS_FIRST: u64 = 1024;
/// Handles are multiples of this, given from the first on.
const HANDLE_STEP: u64 = 4;
/// How many numbers without a handle end the search for a program's own: the system gives the lowest free one first, and
/// a handle that another thread closed meanwhile would be looked for among all 16 million else.
const HANDLES_MISSED_MAX: u32 = 65536;
const HANDLE_KIND_WORDS: u64 = 64;

@c_layout
const StartInformation := struct {
    bytes: u32 = 112;
    padding: u32 = 0;
    texts: u64[3] = .{};
    window: u32[7] = .{};
    flags: u32 = 0;
    window_shown: u16 = 0;
    reserved_bytes: u16 = 0;
    reserved: u64 = 0;
    streams: u64[3] = .{};
    attributes: ?*mut u8 = .none;
};

@c_layout
const Started := struct {
    process: u64 = 0;
    thread: u64 = 0;
    id: u32 = 0;
    thread_id: u32 = 0;
};

@c_layout
const JobAccounting := struct {
    user_intervals: u64 = 0;
    kernel_intervals: u64 = 0;
    period_intervals: u64[2] = .{};
    counts: u32[4] = .{};
};

@c_layout
const JobLimits := struct {
    limits: u64[16] = .{};
    /// The most one of its programs ever held of memory and page file together.
    process_bytes_max: u64 = 0;
    job_bytes_max: u64 = 0;
};

@c_layout
const Memory := struct {
    virtual_bytes_max: u64 = 0;
    virtual_bytes: u64 = 0;
    fault_count: u64 = 0;
    resident_bytes_max: u64 = 0;
    resident_bytes: u64 = 0;
    others: u64[6] = .{};
};

/// The name of a kind of handle. Its text stands behind it in the same room.
@c_layout
const HandleKind := struct {
    bytes: u16 = 0;
    room_bytes: u16 = 0;
    padding: u32 = 0;
    name: ?*u16 = .none;
    room: u64[HANDLE_KIND_WORDS] = .{};
};

@c_import(.{ library = "kernel32", symbol = "GetCurrentProcess" })
const current_process: fn() -> u64;

@c_import(.{ library = "kernel32", symbol = "GetCurrentProcessId" })
const current_process_id: fn() -> u32;

@c_import(.{ library = "kernel32", symbol = "ExitProcess" })
const process_exit: fn(exit_code: u32) -> noreturn;

@c_import(.{ library = "kernel32", symbol = "CloseHandle" })
const handle_close: fn(handle: u64) -> s32;

@c_import(.{ library = "kernel32", symbol = "DuplicateHandle" })
const handle_copy: fn(
    from: u64,
    handle: u64,
    to: u64,
    out: *mut u64,
    access: u32,
    is_inherited: s32,
    options: u32,
) -> s32;

@c_import(.{ library = "kernel32", symbol = "SetEnvironmentVariableW" })
const variable_set: fn(name: *u16, value: ?*u16) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetStdHandle" })
const standard_handle: fn(which: u32) -> u64;

@c_import(.{ library = "kernel32", symbol = "GetConsoleCP" })
const console_code_page: fn() -> u32;

@c_import(.{ library = "kernel32", symbol = "InitializeProcThreadAttributeList" })
const attributes_initialize: fn(into: ?*mut u8, count: u32, flags: u32, bytes: *mut u64) -> s32;

@c_import(.{ library = "kernel32", symbol = "UpdateProcThreadAttribute" })
const attributes_add: fn(
    into: *mut u8,
    flags: u32,
    attribute: u64,
    values: *u64,
    bytes: u64,
    previous: ?*mut u8,
    previous_bytes: ?*mut u64,
) -> s32;

@c_import(.{ library = "kernel32", symbol = "DeleteProcThreadAttributeList" })
const attributes_delete: fn(into: *mut u8);

@c_import(.{ library = "kernel32", symbol = "CreateProcessW" })
const process_create: fn(
    path: *u16,
    line: *mut u16,
    process_attributes: ?*security.SecurityAttributes,
    thread_attributes: ?*security.SecurityAttributes,
    is_inheriting: s32,
    flags: u32,
    variables: *u16,
    directory: ?*u16,
    information: *StartInformation,
    started: *mut Started,
) -> s32;

@c_import(.{ library = "kernel32", symbol = "CreateJobObjectW" })
const job_create: fn(attributes: ?*security.SecurityAttributes, title: ?*u16) -> u64;

@c_import(.{ library = "kernel32", symbol = "TerminateJobObject" })
const job_end: fn(job: u64, exit_code: u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "QueryInformationJobObject" })
const job_ask: fn(job: u64, asked: s32, into: *mut u8, bytes: u32, needed: ?*mut u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "TerminateProcess" })
const process_end: fn(process: u64, exit_code: u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "GenerateConsoleCtrlEvent" })
const console_event_send: fn(event: u32, group: u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetExitCodeProcess" })
const exit_code_read: fn(process: u64, out: *mut u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetProcessTimes" })
const times_read: fn(
    process: u64,
    created: *mut time.FileTime,
    exited: *mut time.FileTime,
    kernel: *mut time.FileTime,
    user: *mut time.FileTime,
) -> s32;

@c_import(.{ library = "kernel32", symbol = "OpenProcess" })
const process_open: fn(access: u32, is_inherited: s32, id: u32) -> u64;

@c_import(.{ library = "kernel32", symbol = "K32EnumProcesses" })
const processes_list: fn(ids: *mut u32, bytes: u32, needed: *mut u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "QueryFullProcessImageNameW" })
const image_name: fn(process: u64, flags: u32, into: *mut u16, units: *mut u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "K32GetMappedFileNameW" })
const mapped_file_name: fn(process: u64, address: u64, into: *mut u16, units: u32) -> u32;

@c_import(.{ library = "kernel32", symbol = "GetProcessHandleCount" })
const handle_count: fn(process: u64, out: *mut u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetHandleInformation" })
const handle_flags: fn(handle: u64, out: *mut u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetFileType" })
const file_kind: fn(file: u64) -> u32;

@c_import(.{ library = "kernel32", symbol = "WaitForSingleObject" })
const wait_one: fn(handle: u64, milliseconds: u32) -> u32;

@c_import(.{ library = "kernel32", symbol = "WaitForMultipleObjects" })
const wait_any: fn(count: u32, handles: *u64, is_all: s32, milliseconds: u32) -> u32;

@c_import(.{ library = "kernel32", symbol = "CreateEventW" })
const event_create: fn(attributes: ?*security.SecurityAttributes, is_manual: s32, is_set: s32, title: ?*u16) -> u64;

@c_import(.{ library = "kernel32", symbol = "ResetEvent" })
const event_reset: fn(event: u64) -> s32;

@c_import(.{ library = "kernel32", symbol = "CreateNamedPipeW" })
const pipe_create: fn(
    path: *u16,
    open_mode: u32,
    pipe_mode: u32,
    instances_max: u32,
    out_bytes: u32,
    in_bytes: u32,
    timeout: u32,
    attributes: ?*security.SecurityAttributes,
) -> u64;

@c_import(.{ library = "kernel32", symbol = "CreateFileW" })
const file_create: fn(
    path: *u16,
    access: u32,
    sharing: u32,
    attributes: ?*security.SecurityAttributes,
    creation: u32,
    flags: u32,
    template: u64,
) -> u64;

@c_import(.{ library = "kernel32", symbol = "ReadFile" })
const file_read: fn(file: u64, into: *mut u8, count: u32, taken: ?*mut u32, place: *mut files.Place) -> s32;

@c_import(.{ library = "kernel32", symbol = "WriteFile" })
const file_write: fn(file: u64, bytes: *u8, count: u32, taken: ?*mut u32, place: *mut files.Place) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetOverlappedResult" })
const transfer_result: fn(file: u64, place: *mut files.Place, taken: *mut u32, waits: s32) -> s32;

@c_import(.{ library = "kernel32", symbol = "CancelIoEx" })
const transfer_cancel: fn(file: u64, place: *mut files.Place) -> s32;

/// Answer a status, negative on failure, and not the thread's last error.
@c_import(.{ library = "ntdll", symbol = "NtQueryInformationProcess" })
const process_ask: fn(process: u64, asked: s32, into: *mut u8, bytes: u32, needed: ?*mut u32) -> s32;

@c_import(.{ library = "ntdll", symbol = "NtQueryObject" })
const object_ask: fn(handle: u64, asked: s32, into: *mut u8, bytes: u32, needed: ?*mut u32) -> s32;

/// Whether `path` is a file that the system would hand to its shell, which reads the arguments by rules of its own and
/// can so be made to run something else.
pub const is_batch := fn(path: String) -> b8 {
    let bytes := path.bytes();
    let mut end := bytes.count;
    // The system does not see dots and spaces at the end of a name.
    while end > 0 and (bytes[end - 1] == 32 or bytes[end - 1] == 46) limit iterations bytes.count {
        end -= 1;
    }
    let ending := paths.extension(path[..end]);
    return text.equal_ignore_ascii_case(ending, ".bat") or text.equal_ignore_ascii_case(ending, ".cmd");
};

pub const Start := struct {
    /// A path, never searched for. A relative one is read from this program's working directory.
    path: String;
    arguments: Slice(*String);
    /// `NAME=value` each.
    variables: Slice(*String);
    directory: ?String;
    /// What the child has as standard input, output and error; `.none` gives it this program's own.
    streams: (?u64)[3];
    /// A pipe the child alone is given, with the variable that tells it the number.
    channel: ?u64;
    channel_variable: String;
    /// A job of its own, so that all it starts ends with it, and a console group, so that it can be asked to end.
    is_group: b8;
};

pub const Child := struct {
    id: u32;
    process: u64;
    /// The job, `HANDLE_NONE` without one.
    job: u64;
};

pub const spawn := fn(start: Start, memory: *mut arena.Arena) -> Result(Child, code.Refused) {
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    if is_batch(start.path) {
        return .error(.refused(code.NOT_A_PROGRAM));
    }
    let mut path := files.Name.plain(start.path, memory)!;
    defer path.release();
    let line := code.wide(memory, line_make(start.arguments, memory)!)!;
    let directory: ?files.Name = if let .some(chosen) := start.directory {
        .some(files.Name.plain(chosen, memory)!)
    } else {
        .none
    };

    let mut streams := Streams.copy(start.streams, start.channel)!;
    defer streams.close();
    // The number of the channel is known only once it is copied.
    let named := if start.channel is .some(_) { f"{start.channel_variable}={streams.handles[CHANNEL]}" } else { "" };
    let variables := code.wide(memory, variables_make(start.variables, named, memory)!)!;
    let mut job := HANDLE_NONE;
    if start.is_group {
        job = job_create(.none, .none);
        // This call answers zero where those that open files answer all ones.
        if job == 0 {
            return .error(.refused(code.last()));
        }
    }
    defer(.error) if job != HANDLE_NONE { handle_close(job); }

    let mut attributes := Attributes.create(memory)!;
    defer attributes.delete();
    if streams.count > 0 {
        attributes.add(ATTRIBUTE_HANDLES, &streams.given[0], streams.count)!;
    }
    if start.is_group {
        // From its very first instruction, so nothing it starts is born outside.
        attributes.add(ATTRIBUTE_JOBS, &job, 1)!;
    }
    let information: StartInformation = .{
        flags = START_WITH_STREAMS,
        streams = .{ streams.handles[0], streams.handles[1], streams.handles[2] },
        attributes = .some(attributes.start),
    };
    let mut flags := CREATE_WIDE_VARIABLES | CREATE_WITH_ATTRIBUTES;
    if start.is_group {
        flags |= CREATE_GROUP;
    }
    let is_redirected := start.streams[0] is .some(_) and start.streams[1] is .some(_) and start.streams[2] is .some(_);
    if is_redirected and console_code_page() == 0 {
        // A program without a console would have the system open one, an empty window, for a child that needs it.
        flags |= CREATE_WITHOUT_WINDOW;
    }
    let mut started: Started = .{};
    code.done(
        process_create(
            path.start(),
            line.start,
            .none,
            .none,
            if streams.count > 0 { 1 } else { 0 },
            flags,
            variables.start,
            if let .some(chosen) := &directory { .some(chosen.start()) } else { .none },
            &information,
            &mut started,
        ),
    )!;
    handle_close(started.thread);
    return .value(.{ id = started.id, process = started.process, job });
};

/// Where `Streams` has the channel, behind the three standard streams.
const CHANNEL: u64 = 3;

/// The streams of a child as the copies it inherits.
const Streams := struct {
    /// Zero for a stream that this program has none of either, and for no channel.
    handles: u64[4] = .{};
    /// The copies alone, one after the other.
    given: u64[4] = .{};
    count: u64 = 0;
};

const Streams.copy := fn(asked: (?u64)[3], channel: ?u64) -> Result(Streams, code.Refused) {
    let mut streams: Streams = .{};
    defer(.error) streams.close();
    for index in 0 .. streams.handles.count {
        let own := if index == CHANNEL {
            channel.or(0)
        } else {
            asked[index].or(standard_handle(STANDARD_INPUT - convert.exact(u32, index)))
        };
        if own == 0 or own == HANDLE_NONE {
            continue;
        }
        let this := current_process();
        let mut copied: u64 = 0;
        code.done(handle_copy(this, own, this, &mut copied, 0, 1, SAME_ACCESS))!;
        streams.handles[index] = copied;
        streams.given[streams.count] = copied;
        streams.count += 1;
    }
    return streams;
};

const Streams.close := fn(streams: *mut Streams) {
    for index in 0 .. streams.count {
        handle_close(streams.given[index]);
    }
    streams.count = 0;
};

/// What `CreateProcessW` is told besides its arguments. The values stay the caller's and have to outlive it.
const Attributes := struct {
    start: *mut u8;
};

const Attributes.create := fn(memory: *mut arena.Arena) -> Result(Attributes, code.Refused) {
    let mut bytes: u64 = 0;
    // The first call only tells the size, and calls that a failure.
    attributes_initialize(.none, ATTRIBUTES_MAX, 0, &mut bytes);
    let room := raw.typed(u8, code.pushed(memory.push_slice(u64, bytes / 8 + 1))!.start);
    code.done(attributes_initialize(.some(room), ATTRIBUTES_MAX, 0, &mut bytes))!;
    return .{ start = room };
};

const Attributes.add := fn(
    attributes: *mut Attributes,
    attribute: u64,
    values: *u64,
    count: u64,
) -> Result(void, code.Refused) {
    return code.done(attributes_add(attributes.start, 0, attribute, values, count * 8, .none, .none));
};

const Attributes.delete := fn(attributes: *mut Attributes) {
    attributes_delete(attributes.start);
};

/// The one line that a program's C library takes apart into `arguments` again.
const line_make := fn(arguments: Slice(*String), memory: *mut arena.Arena) -> Result(String, code.Refused) {
    let mut line := text.Buffer.create(memory);
    // At most twice an argument's bytes with its quotes, and the space before it.
    let mut bytes_total: u64 = 0;
    for index in 0 .. arguments.count {
        bytes_total += arguments[index].count * 2 + 3;
    }
    code.pushed(line.reserve(bytes_total))!;
    for index in 0 .. arguments.count {
        if 0 in arguments[index].bytes() {
            return .error(.refused(code.INVALID_PARAMETER));
        }
        if index > 0 {
            code.pushed(line.write(" "))!;
        }
        code.pushed(argument_write(&mut line, arguments[index]))!;
    }
    return line.view();
};

/// Between quotes when it is empty or a space, a tab, a line's end or a quote is in it. Backslashes count as themselves
/// but in front of a quote, the closing one too, where each is doubled.
const argument_write := fn(line: *mut text.Buffer, argument: String) -> Result(void, arena.OutOfMemory) {
    let bytes := argument.bytes();
    let mut is_quoted := bytes.count == 0;
    for index in 0 .. bytes.count {
        is_quoted = is_quoted or bytes[index] in " \t\n\u{B}\"".bytes();
    }
    if not is_quoted {
        return line.write(argument);
    }
    line.write("\"")!;
    let mut backslashes: u64 = 0;
    let mut start: u64 = 0;
    for index in 0 .. bytes.count {
        if bytes[index] == 92 {
            backslashes += 1;
            continue;
        }
        if bytes[index] == 34 {
            line.write(argument[start .. index])!;
            for _ in 0 ..= backslashes {
                line.write("\\")!;
            }
            start = index;
        }
        backslashes = 0;
    }
    line.write(argument[start..])!;
    for _ in 0 .. backslashes {
        line.write("\\")!;
    }
    return line.write("\"");
};

/// The variables of a child as one text, each ended by a zero and the last by two. `added` is one more, or empty.
const variables_make := fn(
    variables: Slice(*String),
    added: String,
    memory: *mut arena.Arena,
) -> Result(String, code.Refused) {
    let mut whole := text.Buffer.create(memory);
    // Each variable and its zero, the added one, and the last zero.
    let mut bytes_total: u64 = added.count + 3;
    for variable in variables {
        bytes_total += variable.count + 1;
    }
    code.pushed(whole.reserve(bytes_total))!;
    for variable in variables {
        if 0 in variable.bytes() {
            return .error(.refused(code.INVALID_PARAMETER));
        }
        code.pushed(whole.write(*variable))!;
        code.pushed(whole.write("\0"))!;
    }
    if added.count > 0 {
        code.pushed(whole.write(added))!;
        code.pushed(whole.write("\0"))!;
    }
    // With the zero behind every text there are two also when there is no variable at all.
    code.pushed(whole.write("\0"))!;
    return whole.view();
};

/// Whether `process` has ended, waiting up to `timeout_nanoseconds`, `u64.maximum` for as long as it takes.
pub const has_ended := fn(process: u64, timeout_nanoseconds: u64) -> Result(b8, code.Refused) {
    let mut rest := timeout_nanoseconds;
    loop limit none {
        let milliseconds := math.min(math.div_ceil(rest, NANOSECONDS_PER_MILLISECOND), WAIT_MILLISECONDS_MAX);
        switch wait_one(process, convert.exact(u32, milliseconds)) {
            case WAIT_DONE: { return true; };
            case WAIT_FAILED: { return .error(.refused(code.last())); };
            case _: {};
        }
        if rest != u64.maximum {
            rest -= math.min(rest, milliseconds * NANOSECONDS_PER_MILLISECOND);
            if rest == 0 {
                return false;
            }
        }
    }
};

pub const End := struct {
    exit_code: u8;
    /// The system's own number, which may be past a byte, as `0xC0000005` for a program that touched memory it may not.
    status: u32;
    /// Of it, or of all its job's programs, in the kernel and outside it.
    processor_nanoseconds: u64;
    /// The most memory it held at once, and with a job also the most that one of its programs asked for.
    resident_bytes_max: u64;
};

/// Waits for the end of `process` and tells what it cost, then closes its handles, when the system forgets it.
pub const reap := fn(process: u64, job: u64) -> Result(End, code.Refused) {
    _ = has_ended(process, u64.maximum)!;
    let mut status: u32 = 0;
    let is_known := exit_code_read(process, &mut status) != 0;
    let mut end: End = .{
        exit_code = if is_known { exit_code_of(status) } else { EXIT_PAST_BYTE },
        status,
        processor_nanoseconds = processor_nanoseconds(process).or(0),
        resident_bytes_max = if let .value(held) := memory_read(process) { held.resident_bytes_max } else { 0 },
    };
    if job != HANDLE_NONE {
        let mut accounting: JobAccounting = .{};
        if job_ask(job, JOB_ACCOUNTING, raw.typed(u8, &mut accounting), 48, .none) != 0 {
            let intervals := accounting.user_intervals + accounting.kernel_intervals;
            end.processor_nanoseconds = intervals * time.INTERVAL_NANOSECONDS;
        }
        let mut limits: JobLimits = .{};
        if job_ask(job, JOB_LIMITS, raw.typed(u8, &mut limits), 144, .none) != 0 {
            end.resident_bytes_max = math.max(end.resident_bytes_max, limits.process_bytes_max);
        }
        handle_close(job);
    }
    handle_close(process);
    return end;
};

const exit_code_of := fn(status: u32) -> u8 {
    if status == EXIT_CONTROL_C {
        return EXIT_INTERRUPTED;
    }
    return convert.checked(u8, status).or(EXIT_PAST_BYTE);
};

/// Ends it at once, with its whole job when it has one. One that has ended by itself is no failure.
pub const kill := fn(process: u64, job: u64) -> Result(void, code.Refused) {
    let answer := if job == HANDLE_NONE { process_end(process, EXIT_KILLED) } else { job_end(job, EXIT_KILLED) };
    if answer != 0 {
        return;
    }
    let number := code.last();
    if not has_ended(process, 0)! {
        return .error(.refused(number));
    }
};

/// Asks a child that was started as a group to end, as Ctrl-Break does. It reaches only programs of this one's console,
/// and one that does not listen ends.
pub const interrupt := fn(id: u32) -> Result(void, code.Refused) {
    return code.done(console_event_send(CONTROL_BREAK, id));
};

pub const exit := fn(exit_code: u8) -> noreturn {
    process_exit(exit_code);
};

/// The end to read and the end to write, neither inherited. The end that stays here, the reader when `is_read_here` is
/// set, starts its calls without waiting for them, and nobody but this user and the system could open the other.
pub const pipe := fn(is_read_here: b8) -> Result((u64, u64), code.Refused) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let mut descriptor := security.Descriptor.private()!;
    defer descriptor.release();
    let attributes := descriptor.attributes();
    let direction := if is_read_here { PIPE_FROM_CLIENT } else { PIPE_TO_CLIENT };
    for _ in 0 .. PIPE_NAME_ATTEMPTS_MAX {
        // The name is there only for the next few lines. Another thread may have asked the clock at the same moment.
        let path := code.wide(memory, f"\\\\.\\pipe\\nya-process-{current_process_id()}-{time.monotonic()}")!;
        let here := pipe_create(
            path.start,
            direction | PIPE_FIRST_AND_ASYNCHRONOUS,
            PIPE_LOCAL_ONLY,
            1,
            PIPE_KEPT_BYTES,
            PIPE_KEPT_BYTES,
            0,
            .some(&attributes),
        );
        if here == HANDLE_NONE {
            let number := code.last();
            if number == code.ACCESS_DENIED or number == code.PIPE_BUSY {
                continue;
            }
            return .error(.refused(number));
        }
        let access := if is_read_here { GENERIC_WRITE } else { GENERIC_READ };
        let there := file_create(path.start, access, 0, .none, OPEN_EXISTING, 0, 0);
        if there == HANDLE_NONE {
            let number := code.last();
            handle_close(here);
            return .error(.refused(number));
        }
        return .value(if is_read_here { (here, there) } else { (there, here) });
    }
    return .error(.refused(code.ALREADY_EXISTS));
};

/// Turns the channel this process inherited as `handle` into one that nothing it starts inherits, and takes `variable`
/// out of what C reads and passes on.
pub const channel_take := fn(handle: u64, variable: String) -> Result(u64, code.Refused) {
    let this := current_process();
    let mut moved: u64 = 0;
    code.done(handle_copy(this, handle, this, &mut moved, 0, 0, SAME_ACCESS | CLOSES_SOURCE))!;
    code.done(variable_set(code.wide(context.temporary, variable)!.start, .none))!;
    return moved;
};

pub const close := fn(handle: u64) {
    handle_close(handle);
};

/// One call on a pipe that is under way.
const Transfer := struct {
    place: files.Place = .{};
    is_begun: b8 = false;
    /// Why it could not even begin, 0 when it did.
    refusal: s32 = 0;
};

/// The pipes of a captured child, its input, its outputs and its channel. The system writes into it until a call ends,
/// so it never moves, and `finish` comes before its memory goes.
pub const Exchange := struct {
    /// Set whenever one of the calls has ended.
    event: u64 = HANDLE_NONE;
    writing: Transfer = .{};
    reading: Transfer[3] = .{};
    bytes: u8[PIPE_BYTES][3] = .{};
};

pub const Exchange.begin := fn(exchange: *mut Exchange) -> Result(void, code.Refused) {
    let event := event_create(.none, 1, 0, .none);
    if event == 0 {
        return .error(.refused(code.last()));
    }
    exchange.event = event;
};

pub const Exchange.finish := fn(exchange: *mut Exchange) {
    if exchange.event != HANDLE_NONE {
        handle_close(exchange.event);
        exchange.event = HANDLE_NONE;
    }
};

pub const Ready := struct {
    can_write: b8 = false;
    can_read: b8[3] = .{};
};

pub const Ready.is_any := fn(ready: *Ready) -> b8 {
    return ready.can_write or ready.can_read[0] or ready.can_read[1] or ready.can_read[2];
};

/// Begins every call that is not under way, a read of each open reader and a write of `input`, and tells which have
/// ended. With none it comes back at once with nothing ready, and `event` is set when that changes.
pub const Exchange.look := fn(exchange: *mut Exchange, writer: ?u64, input: Slice(*u8), readers: (?u64)[3]) -> Ready {
    // The event is one for all of them, and a call clears it as it begins, so none is asked before the last has begun:
    // the end of an earlier one would be wiped out unseen. What ends after it was asked sets the event again.
    event_reset(exchange.event);
    if let .some(handle) := writer and input.count > 0 and not exchange.writing.is_begun {
        exchange.writing.start(exchange.event);
        let count := convert.exact(u32, math.min(input.count, PIPE_BYTES));
        exchange.writing.begun(file_write(handle, input.start, count, .none, &mut exchange.writing.place));
    }
    for index in 0 .. readers.count {
        let .some(handle) := readers[index] else {
            continue;
        };
        let reading := &mut exchange.reading[index];
        if not reading.is_begun {
            reading.start(exchange.event);
            let room := convert.exact(u32, PIPE_BYTES);
            reading.begun(file_read(handle, &mut exchange.bytes[index][0], room, .none, &mut reading.place));
        }
    }

    let mut ready: Ready = .{};
    if let .some(handle) := writer and input.count > 0 {
        ready.can_write = exchange.writing.has_ended(handle);
    }
    for index in 0 .. readers.count {
        if let .some(handle) := readers[index] {
            ready.can_read[index] = exchange.reading[index].has_ended(handle);
        }
    }
    return ready;
};

/// `look`, and when nothing is ready again after waiting up to `timeout_milliseconds`; -1 waits without end.
pub const Exchange.wait := fn(
    exchange: *mut Exchange,
    writer: ?u64,
    input: Slice(*u8),
    readers: (?u64)[3],
    timeout_milliseconds: s32,
) -> Result(Ready, code.Refused) {
    let ready := exchange.look(writer, input, readers);
    if ready.is_any() {
        return ready;
    }
    if wait_one(exchange.event, convert.bits(timeout_milliseconds)) == WAIT_FAILED {
        return .error(.refused(code.last()));
    }
    return exchange.look(writer, input, readers);
};

/// How much of the input the write took that `look` said has ended.
pub const Exchange.written := fn(exchange: *mut Exchange, writer: u64) -> Result(u64, code.Refused) {
    return exchange.writing.take(writer);
};

/// What the read brought that `look` said has ended, valid until the next `look`; `.none` once nobody writes any more.
/// It may be empty, which is what a child's write of nothing brings and not the end.
pub const Exchange.taken := fn(exchange: *mut Exchange, reader: u64, index: u64) -> Result(?Slice(*u8), code.Refused) {
    return switch exchange.reading[index].take(reader) {
        case .value(count): { .value(.some(exchange.bytes[index][..count])) };
        case .error(.refused(number)): {
            if number == code.BROKEN_PIPE or number == code.PIPE_NOT_CONNECTED {
                .value(.none)
            } else {
                .error(.refused(number))
            }
        };
    };
};

/// Closes this side of the pipe `handle`, a call on it ended first, since the system would still write to its memory.
pub const Exchange.pipe_close := fn(exchange: *mut Exchange, handle: u64, reader: ?u64) {
    let transfer := if let .some(index) := reader { &mut exchange.reading[index] } else { &mut exchange.writing };
    if transfer.is_begun and transfer.refusal == 0 {
        // It may have ended in between, and then there is nothing to cancel.
        transfer_cancel(handle, &mut transfer.place);
        loop limit none {
            // The event is every call's, so another's end alone says nothing of this one.
            event_reset(exchange.event);
            if transfer.has_ended(handle) {
                break;
            }
            wait_one(exchange.event, WAIT_FOREVER);
        }
    }
    transfer.is_begun = false;
    handle_close(handle);
};

const Transfer.start := fn(transfer: *mut Transfer, event: u64) {
    transfer.place = .{ event };
    transfer.refusal = 0;
    transfer.is_begun = true;
};

/// `answer` of the call that was to begin. One that ended at once is told of as every other is.
const Transfer.begun := fn(transfer: *mut Transfer, answer: s32) {
    if answer == 0 {
        let number := code.last();
        if number != code.PENDING {
            transfer.refusal = number;
        }
    }
};

const Transfer.has_ended := fn(transfer: *mut Transfer, handle: u64) -> b8 {
    if transfer.refusal != 0 {
        return true;
    }
    let mut count: u32 = 0;
    return transfer_result(handle, &mut transfer.place, &mut count, 0) != 0 or code.last() != code.NOT_COMPLETE;
};

const Transfer.take := fn(transfer: *mut Transfer, handle: u64) -> Result(u64, code.Refused) {
    transfer.is_begun = false;
    if transfer.refusal != 0 {
        return .error(.refused(transfer.refusal));
    }
    let mut count: u32 = 0;
    code.done(transfer_result(handle, &mut transfer.place, &mut count, 0))!;
    return count;
};

/// Sleeps until one of `handles`, processes and events, is set or `timeout_milliseconds` pass; -1 waits without end.
pub const handles_wait := fn(handles: Slice(*u64), timeout_milliseconds: s32) -> Result(void, code.Refused)
requires handles.count > 0 and handles.count <= WAITS_MAX
{
    let count := convert.exact(u32, handles.count);
    if wait_any(count, handles.start, 0, convert.bits(timeout_milliseconds)) == WAIT_FAILED {
        return .error(.refused(code.last()));
    }
};

pub const Usage := struct {
    /// Of all threads together, in the kernel and outside it, so two busy processors count twice.
    processor_nanoseconds: u64;
    resident_bytes: u64;
    resident_bytes_max: u64;
    virtual_bytes: u64;
};

/// What process `id` has used until now, `NOT_FOUND` when it has ended.
pub const usage := fn(id: u32) -> Result(Usage, code.Refused) {
    let process := process_ask_open(id)!;
    defer handle_close(process);
    let held := memory_read(process)!;
    let .some(processor) := processor_nanoseconds(process) else {
        return .error(.refused(code.last()));
    };
    return .{
        processor_nanoseconds = processor,
        resident_bytes = held.resident_bytes,
        resident_bytes_max = held.resident_bytes_max,
        virtual_bytes = held.virtual_bytes,
    };
};

/// A handle to ask process `id` with, which the system gives for another user's process too.
const process_ask_open := fn(id: u32) -> Result(u64, code.Refused) {
    let process := process_open(RIGHT_ASK, 0, id);
    if process == 0 {
        let number := code.last();
        return .error(.refused(if number == code.INVALID_PARAMETER { code.NOT_FOUND } else { number }));
    }
    // One that has ended stays as long as anyone holds a handle to it.
    let mut status: u32 = 0;
    if exit_code_read(process, &mut status) != 0 and status != STILL_RUNNING {
        handle_close(process);
        return .error(.refused(code.NOT_FOUND));
    }
    return process;
};

const processor_nanoseconds := fn(process: u64) -> ?u64 {
    let mut created: time.FileTime = .{};
    let mut exited: time.FileTime = .{};
    let mut kernel: time.FileTime = .{};
    let mut user: time.FileTime = .{};
    if times_read(process, &mut created, &mut exited, &mut kernel, &mut user) == 0 {
        return .none;
    }
    return .some((time.intervals(&kernel) + time.intervals(&user)) * time.INTERVAL_NANOSECONDS);
};

const memory_read := fn(process: u64) -> Result(Memory, code.Refused) {
    let mut held: Memory = .{};
    let status := process_ask(process, PROCESS_MEMORY, raw.typed(u8, &mut held), 88, .none);
    if status < 0 {
        return .error(.refused(status));
    }
    return held;
};

/// The ids of all processes, in `memory`.
pub const list := fn(memory: *mut arena.Arena) -> Result(Slice(*u32), code.Refused) {
    let mut room := IDS_FIRST;
    loop limit none {
        let mark := memory.scope_begin();
        let ids := code.pushed(memory.push_uninitialized(u32, room))!;
        let mut bytes: u32 = 0;
        code.done(processes_list(ids.start, convert.exact(u32, room * 4), &mut bytes))!;
        let count: u64 = bytes / 4;
        // A full room is the one sign that there may be more.
        if count < room {
            // The first is 0, the idle time of the processors and no process.
            return if count > 0 and ids[0] == 0 { ids[1 .. count] } else { ids[..count] };
        }
        memory.scope_end(mark);
        room *= 2;
    }
};

/// The name of the file process `id` runs, without its directory, in `memory`.
pub const name := fn(id: u32, memory: *mut arena.Arena) -> Result(Slice(*u8), code.Refused) {
    let process := process_ask_open(id)!;
    defer handle_close(process);
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let units := code.pushed(scratch.push_uninitialized(u16, PATH_UNITS_MAX))!;
    let mut count := convert.exact(u32, PATH_UNITS_MAX);
    code.done(image_name(process, 0, units.start, &mut count))!;
    let mut start: u64 = 0;
    for index in 0 .. count {
        if units[index] == 92 {
            start = index + 1;
        }
    }
    return code.wide_bytes(memory, units[start .. count]);
};

/// The file mapped at `address`, under the system's own name for its volume, or nothing for memory without one.
pub const mapped_file := fn(
    address: u64,
    room: Slice(*mut u16),
    memory: *mut arena.Arena,
) -> Result(Slice(*u8), code.Refused) {
    let count := mapped_file_name(current_process(), address, room.start, convert.exact(u32, room.count));
    return code.wide_bytes(memory, room[..count]);
};

pub const Handle := struct {
    number: u32;
    /// The path of a file, or what kind of thing it is.
    target: Slice(*u8);
};

/// The handles this program holds, one for each call, in the order of their numbers. The system lists them in no call it
/// describes, so each number is asked for until as many are found as it says there are. Another thread that opens or
/// closes one meanwhile makes the answer one of no single moment.
pub const Handles := struct {
    number: u64 = 0;
    rest: u32 = 0;
};

pub const Handles.open := fn() -> Result(Handles, code.Refused) {
    let mut found: Handles = .{};
    code.done(handle_count(current_process(), &mut found.rest))!;
    return found;
};

/// The name is in `memory`. A pipe's or a console's kind is asked for only when it is none of this program's three
/// streams, since the question waits while another thread waits in a read of the same handle.
pub const Handles.next := fn(handles: *mut Handles, memory: *mut arena.Arena) -> Result(?Handle, code.Refused) {
    let mut missed_count: u32 = 0;
    while handles.rest > 0 and missed_count < HANDLES_MISSED_MAX limit none {
        handles.number += HANDLE_STEP;
        let mut flags: u32 = 0;
        if handle_flags(handles.number, &mut flags) == 0 {
            missed_count += 1;
            continue;
        }
        handles.rest -= 1;
        let target := handle_target(handles.number, memory)!;
        return .value(.some(.{ number = convert.exact(u32, handles.number), target }));
    }
    return .value(.none);
};

const handle_target := fn(handle: u64, memory: *mut arena.Arena) -> Result(Slice(*u8), code.Refused) {
    let mut kind: HandleKind = .{};
    if object_ask(
        handle,
        OBJECT_KIND,
        raw.typed(u8, &mut kind),
        convert.exact(u32, meta.size_of(HandleKind)),
        .none,
    ) < 0 {
        return "unknown".bytes();
    }
    let .some(start) := kind.name else {
        return "unknown".bytes();
    };
    let kind_name: Slice(*u16) = .{ start, count = kind.bytes / 2 };
    let mut room: u8[4 * HANDLE_KIND_WORDS] = .{};
    let shown := room[..code.wide_read(kind_name, room[..])];
    let is_file := text.starts_with(shown, "File".bytes()) and shown.count == 4;
    if not is_file {
        return code.pushed(memory.copy(shown));
    }
    for index in u32.(0) .. 3 {
        if standard_handle(STANDARD_INPUT - index) == handle {
            return switch index {
                case 0: { "standard input".bytes() };
                case 1: { "standard output".bytes() };
                case _: { "standard error".bytes() };
            };
        }
    }
    return switch file_kind(handle) {
        // A volume without a letter gives its files no path.
        case FILE_DISK: { files.path_of(handle, memory).or("a file".bytes()) };
        case FILE_DEVICE: { "a device".bytes() };
        case FILE_PIPE: { "a pipe or a socket".bytes() };
        case _: { "a file".bytes() };
    };
};
