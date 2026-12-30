//! Other programs and this one's own cost and end, R-317. Every call crosses `context.processes`, R-224. A program is
//! started from a list of arguments and never from a line a shell would read, so no argument can turn into a command.
//!
//! Each running program stands in `context.live` with the place that started it and its numbers. Every operation that
//! waits is a span of its name, `process.wait`, and logs its failure with program and cause. A start and an end are
//! logged at `debug` with the program and the cost, never with an argument, and count into `process.started`,
//! `process.ended`, `process.errors`, `process.elapsed_nanoseconds` and `process.resident_bytes_max`.
//!
//! ```nya
//! let result := process.run(.{ "git", "rev-parse", "HEAD" })!;
//! if result.exit_code == 0 {
//!     io.println(text.trim(result.output));
//! }
//! ```
scope process;

const arena := scope "std/arena";
const build := scope "std/build";
const code := scope "std/os/code";
const convert := scope "std/convert";
const environment := scope "std/environment";
const file := scope "std/file";
const gpu := scope "std/os/linux/gpu";
const linux := scope "std/os/linux/process";
const linux_file := scope "std/os/linux/file";
const linux_time := scope "std/os/linux/time";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const page := scope "std/os/page";
const paths := scope "std/path";
const program_start := scope "std/start";
const raw := scope "std/os/raw";
const text := scope "std/text";
const time := scope "std/time";
const windows := scope "std/os/windows/process";
const windows_code := scope "std/os/windows/code";
const windows_file := scope "std/os/windows/file";
const windows_page := scope "std/os/windows/page";
const windows_time := scope "std/os/windows/time";

/// Where `find` looks after the directories of `PATH` but on Windows, since a program started from a desktop may have a
/// short one.
const PROGRAM_DIRECTORIES: String[_] = .{
    "/usr/local/bin",
    "/usr/bin",
    "/bin",
    "/usr/sbin",
    "/run/current-system/sw/bin",
};

const PERMISSIONS_EXECUTE: u16 = 0o111;

/// How many passes over its pipes a wait makes once its time is up, so a chatty program cannot hold it for ever.
const PASSES_LATE_MAX: u32 = 64;

/// How many programs one `wait_ready` watches.
pub const READY_MAX: u64 = math.min(linux.ENDS_MAX / (OUTPUT_COUNT + 1), windows.WAITS_MAX);

/// How long a sleep lasts at most that a program without pipes can end unnoticed in.
const READY_STEP_MILLISECONDS: s32 = 1;

/// What one read takes from a pipe, and one write gives: a pipe that is ready takes this much without a wait. The system
/// keeps 64 KiB in a pipe, so a quarter of it is a few rounds of waiting for a program that writes a lot.
const PIPE_BYTES: u64 = 16384;

const NANOSECONDS_PER_MILLISECOND: u64 = 1000000;

const HEXADECIMAL: u64 = 16;

/// What a captured program writes: its two outputs and its channel.
const OUTPUT_COUNT: u64 = 3;

/// The variable that tells a child of its channel.
const CHANNEL_VARIABLE := "NYA_CHANNEL";

/// Room for the name of the file behind a mapping.
const WINDOWS_PATH_UNITS_MAX: u64 = 32768;

// Errors.

pub const Operation := enum u8 {
    start;
    pipe;
    read;
    write;
    wait;
    signal;
    list;
    information;
};

/// No program of this name can be run.
pub const NotFound := struct {
    program: String;
};

/// What a shell ends with for the same reason.
pub const NotFound.exit_code: u8 = 127;

pub const Failure := struct {
    /// The program, or the number of the process.
    process: String;
    operation: Operation;
    /// The system's own number for the reason.
    code: s32;
};

pub const Failure.exit_code: u8 = 71;

pub const Failure.reason := fn(refusal: *Failure) -> String {
    return code.reason(refusal.code);
};

pub const TimedOut := struct {
    program: String;
};

/// What `timeout` ends with for the same reason.
pub const TimedOut.exit_code: u8 = 124;

pub const Error := union {
    not_found: NotFound;
    failed: Failure;
    /// `run` ended the program, and all it started, at the time its options gave.
    timed_out: TimedOut;
};

const answer := fn(result: Result($T, code.Refused), process: String, operation: Operation) -> Result(T, Error) {
    return switch result {
        case .value(value): { .value(value) };
        case .error(.refused(number)): { .error(.failed(.{ process, operation, code = number })) };
    };
};

/// `answer` for a process that `id` names; the name is made only for a failure.
const answer_id := fn(result: Result($T, code.Refused), id: u32, operation: Operation) -> Result(T, Error) {
    if result is .value(_) {
        return answer(result, "", operation);
    }
    return answer(result, f"{id}", operation);
};

const pushed := fn(result: Result($T, arena.OutOfMemory), process: String, operation: Operation) -> Result(T, Error) {
    return switch result {
        case .value(value): { .value(value) };
        case .error(.out_of_memory): { .error(.failed(.{ process, operation, code = code.NO_MEMORY })) };
    };
};

/// Tells of a failure and hands the result on.
const recorded := fn(result: Result($T, Error), object: live.Object = .{}) -> Result(T, Error) {
    switch &result {
        case .value(_): {};
        case .error(.not_found(missing)): {
            log.count("process.errors", 1);
            log.warn("program not found", .{ program = missing.program });
        };
        case .error(.timed_out(late)): {
            log.count("process.errors", 1);
            context.live.failed(object, "timed out");
            log.warn("program timed out", .{ program = late.program, running = context.live.read(object) });
        };
        case .error(.failed(refusal)): {
            log.count("process.errors", 1);
            context.live.failed(object, refusal.reason());
            log.warn(
                "process call failed",
                .{
                    operation = refusal.operation,
                    process = refusal.process,
                    reason = refusal.reason(),
                    code = refusal.code,
                    // The running program with the place that started it and its numbers.
                    running = context.live.read(object),
                },
            );
        };
    }
    return result;
};

// What the module shows.

const PROGRAM: live.Kind = .{
    name = "process",
    numbers = .{
        .{ name = "id" },
        .{ name = "input", unit = .bytes },
        .{ name = "output", unit = .bytes },
        .{ name = "error output", unit = .bytes },
        .{ name = "messages", unit = .bytes },
        .{ name = "resident", unit = .bytes, is_sampled = true },
        .{ name = "processor", unit = .nanoseconds, is_sampled = true },
    },
    states = .{ "running", "interrupted", "asked to end", "killed" },
    sample = program_sample,
};
const PROGRAM_ID: u64 = 0;
const PROGRAM_INPUT: u64 = 1;
const PROGRAM_OUTPUT: u64 = 2;
const PROGRAM_ERROR_OUTPUT: u64 = 3;
const PROGRAM_MESSAGES: u64 = 4;
const PROGRAM_RESIDENT: u64 = 5;
const PROGRAM_PROCESSOR: u64 = 6;
// 0 is running, the state it starts in.
const PROGRAM_INTERRUPTED: u64 = 1;
const PROGRAM_TERMINATED: u64 = 2;
const PROGRAM_KILLED: u64 = 3;

const program_sample := fn(key: u64, readings: Slice(*mut live.Reading)) {
    let .value(used) := context.processes.usage(convert.exact(u32, key)) else {
        // One that has ended and is not waited for yet has nothing to tell.
        readings[PROGRAM_RESIDENT].is_known = false;
        readings[PROGRAM_PROCESSOR].is_known = false;
        return;
    };
    readings[PROGRAM_RESIDENT].value = used.resident_bytes;
    readings[PROGRAM_RESIDENT].peak = used.resident_bytes_max;
    readings[PROGRAM_PROCESSOR].value = convert.saturate(u64, used.processor.nanoseconds());
};

/// Takes a program off the list and tells what it cost.
const Process.ended := fn(process: *mut Process, reaped: End) -> End {
    let mut end := reaped;
    end.elapsed = context.clock.elapsed() - process.started;
    process.end = .some(end);
    context.live.close(process.object);
    process.object = .{};
    log.count("process.ended", 1);
    log.histogram("process.elapsed_nanoseconds", end.elapsed.nanoseconds());
    log.histogram("process.resident_bytes_max", end.resident_bytes_max);
    log.debug(
        "process ended",
        .{
            id = process.id,
            program = process.program,
            exit_code = end.exit_code,
            elapsed = end.elapsed,
            processor = end.processor,
            resident_bytes_max = end.resident_bytes_max,
        },
    );
    return end;
};

// The effect table.

pub const RunOptions := struct {
    /// What the program reads as its standard input.
    input: String = "";
    /// Added to this program's own variables, each in place of one of the same name.
    environment: Slice(*environment.Variable) = .{};
    /// Where the program starts, this program's own working directory when `.none`.
    directory: ?String = .none;
    /// How long it may take.
    timeout: ?time.Duration = .none;
};

pub const RunResult := struct {
    /// 128 and the signal's number for a program a signal ended, as a shell has it. On Windows, 137 for one that this
    /// module killed, 130 for one that Ctrl-C ended, and 255 for any code past a byte.
    exit_code: u8;
    /// A byte that is no UTF-8 is replaced by U+FFFD.
    output: String;
    error_output: String;
};

pub const Streams := enum u8 {
    /// This program's own standard input, output and error.
    inherited;
    /// No input, and an output nobody sees.
    discarded;
    /// The input `StartOptions.input` gives, and an output that is kept, `Process.output`.
    captured;
};

pub const StartOptions := struct {
    streams: Streams = .inherited;
    /// What a `.captured` program reads. The text has to stay until its end.
    input: String = "";
    /// Where the output of a `.captured` program is kept, `context.allocator` when `.none`.
    memory: ?*mut arena.Arena = .none;
    environment: Slice(*environment.Variable) = .{};
    directory: ?String = .none;
    /// A signal then reaches also all it starts itself.
    is_group: b8 = false;
    /// Gives a `.captured` program a pipe of its own to this one beside its output, `channel` there and
    /// `Process.messages` here. Nothing it prints gets in there, nor anything a program that it starts writes.
    has_channel: b8 = false;
};

pub const Signal := enum u8 {
    /// What Ctrl-C sends.
    interrupt;
    /// Asks for an orderly end. Windows has one question for both, Ctrl-Break, and only for a group that has this
    /// program's console: any other program is not asked and the call fails.
    terminate;
    /// Ends it at once, with nothing it can do about it.
    kill;
};

/// How a program ended and what it cost.
pub const End := struct {
    exit_code: u8;
    /// Of it and of the programs it waited for, all their threads together. On Windows of it alone, or of all it started
    /// when it is a group.
    processor: time.Duration;
    /// The most memory it, or one program it waited for, held at once. On Windows of it alone, or when it is a group the
    /// most that one of its programs asked for, in memory or not.
    resident_bytes_max: u64;
    /// From its start to when its end was seen.
    elapsed: time.Duration = .{};
};

pub const Usage := struct {
    /// Of all its threads together, so two busy processors for one second are two seconds.
    processor: time.Duration;
    resident_bytes: u64;
    /// The most `resident_bytes` has been.
    resident_bytes_max: u64;
    /// Address space, backed by memory or not.
    virtual_bytes: u64;
    /// `.none` where the system does not tell, as on Windows.
    swapped_bytes: ?u64;
    /// `.none` on Windows, which tells it only in a list of all threads of all processes.
    thread_count: ?u32;
};

/// A range of this program's address space.
pub const Map := struct {
    start: u64 = 0;
    end: u64 = 0;
    /// The file behind it, or the system's name for one without, as `[heap]`; empty for plain memory.
    name: String = "";
    is_readable: b8 = false;
    is_writable: b8 = false;
    is_executable: b8 = false;
    /// A write is seen by every other process that maps the same file.
    is_shared: b8 = false;
    resident_bytes: u64 = 0;
};

/// A descriptor this program holds, whoever opened it, a C library's included; on Windows a handle of any kind.
pub const Descriptor := struct {
    number: u32;
    /// The path behind it, or the system's name for one without, as `pipe:[4026]`.
    target: String;
};

pub const GpuUsage := gpu.Usage;

/// Keeps the graphics driver's counters open, so a sample is cheap enough for each frame.
pub const GpuMonitor := gpu.Monitor;

/// What `std/process` asks of a system, one function an operation.
@synchronizes
pub const Table := struct {
    start: fn(table: *mut Table, arguments: Slice(*String), options: StartOptions) -> Result(Process, Error);
    /// `.none` when `timeout` passed first; without one it waits for the end. It moves what a captured program reads
    /// and writes meanwhile, and one that still holds its pipes open has not ended.
    wait: fn(table: *mut Table, process: *mut Process, timeout: ?time.Duration) -> Result(?End, Error);
    wait_ready: fn(table: *mut Table, processes: Slice(**Process), timeout: ?time.Duration) -> Result(void, Error);
    /// Kills it, waits for that and closes its pipes.
    abandon: fn(table: *mut Table, process: *mut Process) -> Result(End, Error);
    signal: fn(table: *mut Table, process: *mut Process, signal: Signal) -> Result(void, Error);
    list: fn(table: *mut Table, memory: *mut arena.Arena) -> Result(Slice(*u32), Error);
    name: fn(table: *mut Table, id: u32, memory: *mut arena.Arena) -> Result(String, Error);
    /// Runs also while the lock of `context.live` is held: it only asks the system, and opens nothing there, logs
    /// nothing, waits for nothing and takes no memory.
    usage: fn(table: *mut Table, id: u32) -> Result(Usage, code.Refused);
    resident_max_reset: fn(table: *mut Table) -> Result(void, Error);
    children_resident_bytes_max: fn(table: *mut Table) -> Result(u64, Error);
    maps: fn(table: *mut Table, memory: *mut arena.Arena) -> Result(Slice(*Map), Error);
    descriptors: fn(table: *mut Table, memory: *mut arena.Arena) -> Result(Slice(*Descriptor), Error);
    gpu_usage: fn(table: *mut Table, monitor: *mut GpuMonitor) -> Result(GpuUsage, Error);
    exit: fn(table: *mut Table, exit_code: u8) -> noreturn;
    /// The channel this program was started with, `.none` without one.
    channel_take: fn(table: *mut Table) -> Result(?s64, Error);
    /// Writes all of `bytes`. A crash and a thread that watches another call it too, so it does nothing else.
    channel_write: fn(table: *mut Table, handle: s64, bytes: Slice(*u8)) -> Result(void, code.Refused);
    channel_close: fn(table: *mut Table, handle: s64);
    /// The table this one wraps.
    inner: ?*mut Table = .none;
    /// What a table that stands in for the system's keeps, as a simulated one of `std/sim`.
    state: ?meta.Any = .none;
};

/// The table of the machine the program runs on, which a program starts with in `context.processes`.
pub const system := fn() -> Table {
    return switch build.target.os {
        case .linux, .android: {
            .{
                start = system_start,
                wait = system_wait,
                wait_ready = linux_wait_ready,
                abandon = system_abandon,
                signal = linux_signal,
                list = linux_list,
                name = linux_name,
                usage = linux_usage,
                resident_max_reset = linux_resident_max_reset,
                children_resident_bytes_max = linux_children_resident_bytes_max,
                maps = linux_maps,
                descriptors = linux_descriptors,
                gpu_usage = linux_gpu_usage,
                exit = linux_exit,
                channel_take = system_channel_take,
                channel_write = system_channel_write,
                channel_close = system_channel_close,
            }
        };
        case .windows: {
            .{
                start = system_start,
                wait = system_wait,
                wait_ready = windows_wait_ready,
                abandon = system_abandon,
                signal = windows_signal,
                list = windows_list,
                name = windows_name,
                usage = windows_usage,
                resident_max_reset = windows_resident_max_reset,
                children_resident_bytes_max = windows_children_resident_bytes_max,
                maps = windows_maps,
                descriptors = windows_descriptors,
                gpu_usage = windows_gpu_usage,
                exit = windows_exit,
                channel_take = system_channel_take,
                channel_write = system_channel_write,
                channel_close = system_channel_close,
            }
        };
        case .none, .web: { unimplemented("this target has no process table") };
    };
};

// This program.

/// What a `main` can return to end with a number of its own.
pub const Exit := pub distinct u8;

/// Ends this program with its shutdown functions and what it printed, R-206. No `defer` of any frame runs, R-056.
pub const exit := fn(exit_code: u8) -> noreturn {
    program_start.leave(exit_code);
};

/// Lowers `Usage.resident_bytes_max` of this program to what it holds now, so a measurement that starts here has its
/// own. Windows keeps the first peak and refuses.
pub const resident_max_reset := fn() -> Result(void, Error) {
    return recorded(context.processes.resident_max_reset());
};

/// The most memory any program this one waited for held at once, as the biggest compile of a build. Windows does not
/// keep it and refuses; each program's `End` has its own.
pub const children_resident_bytes_max := fn() -> Result(u64, Error) {
    return recorded(context.processes.children_resident_bytes_max());
};

/// Every mapping of this program, in the order of their addresses.
pub const maps := fn(memory: *mut arena.Arena) -> Result(Slice(*Map), Error) {
    return recorded(@trace("process.maps") { context.processes.maps(memory) });
};

/// Every open descriptor of this program. One that is not in `context.live` was opened by C or is a leak.
pub const descriptors := fn(memory: *mut arena.Arena) -> Result(Slice(*Descriptor), Error) {
    return recorded(@trace("process.descriptors") { context.processes.descriptors(memory) });
};

/// What the graphics driver counts against this program. It fails where the driver tells nothing, as NVIDIA's own,
/// and on Windows.
pub const gpu_usage := fn(monitor: *mut GpuMonitor) -> Result(GpuUsage, Error) {
    // Asked each frame, so a machine whose driver tells nothing would fill the log.
    return context.processes.gpu_usage(monitor);
};

const CHANNEL: live.Kind = .{ name = "process channel", numbers = .{ .{ name = "written", unit = .bytes } } };

/// This program's side of `StartOptions.has_channel`. It keeps the tables it was taken with, so a test that has tables
/// of its own neither gets in its way nor sees it.
pub const Channel := struct {
    table: *mut Table;
    registry: *live.Registry;
    handle: s64;
    object: live.Object;
};

/// The channel to the program that started this one with `has_channel`. The first call takes it and every other finds
/// `.none`, as does each program this one starts.
pub const channel := fn(site: meta.Location = meta.caller()) -> Result(?Channel, Error) {
    let .some(handle) := recorded(context.processes.channel_take())! else {
        return .value(.none);
    };
    let object := context.live.open(&CHANNEL, "", site);
    return .value(.some(.{ table = context.processes, registry = context.live, handle, object }));
};

/// Writes all of `bytes`, waiting while the pipe is full. The caller sees to it that one thread writes at a time.
pub const Channel.write := fn(opened: *Channel, bytes: Slice(*u8)) -> Result(void, Error) {
    // Not logged: a test's own log would show it.
    answer(opened.table.channel_write(opened.handle, bytes), "self", .write)!;
    opened.registry.add(opened.object, 0, bytes.count);
};

pub const Channel.close := fn(opened: *Channel) {
    opened.table.channel_close(opened.handle);
    opened.registry.close(opened.object);
};

// Other programs.

/// Runs the program `arguments` names first to its end, with the others as its arguments, and gives what it wrote, in
/// `context.allocator`. An exit code other than 0 is a result and no error.
pub const run := fn(
    arguments: Slice(*String),
    options: RunOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(RunResult, Error) {
    let (result, _) := run_measured(arguments, options, site)!;
    return result;
};

/// `run` with what the program cost.
pub const run_measured := fn(
    arguments: Slice(*String),
    options: RunOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result((RunResult, End), Error)
requires arguments.count > 0
{
    let memory := context.allocator;
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);

    let mut process := start(
        arguments,
        .{
            streams = .captured,
            input = options.input,
            memory = .some(scratch),
            environment = options.environment,
            directory = options.directory,
            // The end by a timeout has to reach a program that the program started and that holds the pipes open.
            is_group = options.timeout is .some(_),
        },
        site,
    )!;
    // It does not run on with nobody to read it.
    defer(.error) process.abandon();
    let .some(end) := process.wait_until(options.timeout)! else {
        return recorded(.error(.timed_out(.{ program = process.program })), process.object);
    };
    let result: RunResult = .{
        exit_code = end.exit_code,
        output = pushed(text.from_utf8_lossy(memory, process.output()), process.program, .read)!,
        error_output = pushed(text.from_utf8_lossy(memory, process.error_output()), process.program, .read)!,
    };
    return (result, end);
};

/// What a captured program is still to read and has written until now.
pub const Capture := struct {
    /// What is left to write.
    input: Slice(*u8);
    /// This side of the pipes, `.none` once closed.
    writer: ?s64;
    readers: (?s64)[OUTPUT_COUNT];
    contents: list.DynamicArray(u8)[OUTPUT_COUNT];
    /// The calls on the pipes that are under way, for a system that ends them later, which is Windows.
    exchange: ?*mut windows.Exchange = .none;
};

/// A program that `start` started. Its end is waited for, or it is given up with `abandon`; else it stays in
/// `context.live` and in the system's list until this program ends.
pub const Process := struct {
    /// The program's name, the text `start` was given.
    program: String;
    id: u32;
    is_group: b8;
    capture: ?*mut Capture = .none;
    /// Set once it has ended and its id may be another's.
    end: ?End = .none;
    started: time.Duration = .{};
    /// Its place in `context.live`.
    object: live.Object = .{};
    /// The system's handles for it and for its group, on Windows, where an id alone keeps nothing; -1 for none. On Linux
    /// `handle` is the descriptor from `pidfd_open`, closed by `reap`.
    handle: s64 = -1;
    group: s64 = -1;
};

/// Starts a program beside this one, found as `run` finds it. A captured one has to be waited for: it stands still once
/// its pipes are full and nobody reads them. Many at once are kept going like this:
///
/// ```nya
/// while running_count > 0 {
///     process.wait_ready(jobs, .none)!;
///     for index in 0..jobs.count {
///         if jobs[index].end is .none and jobs[index].wait_for(.{})! is .some(_) {
///             running_count -= 1;
///         }
///     }
/// }
/// ```
pub const start := fn(
    arguments: Slice(*String),
    options: StartOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Process, Error)
requires arguments.count > 0
{
    let mut process := recorded(@trace("process.start") { context.processes.start(arguments, options) })!;
    process.started = context.clock.elapsed();
    process.object = context.live.open(&PROGRAM, process.program, site, process.id);
    context.live.set(process.object, PROGRAM_ID, process.id);
    log.count("process.started", 1);
    // An argument may be a secret, and a log is read by more people than the program is started by.
    log.debug(
        "process started",
        .{ id = process.id, program = process.program, argument_count = arguments.count - 1, site },
    );
    return process;
};

/// Waits for its end; a second call gives the same one.
pub const Process.wait := fn(process: *mut Process) -> Result(End, Error) {
    loop limit none {
        if let .some(end) := process.wait_until(.none)! {
            return end;
        }
    }
};

/// Waits no longer than `timeout`, `.none` when it runs still. A `timeout` of zero only asks, and takes what a captured
/// program has written.
pub const Process.wait_for := fn(process: *mut Process, timeout: time.Duration) -> Result(?End, Error) {
    return process.wait_until(.some(timeout));
};

const Process.wait_until := fn(process: *mut Process, timeout: ?time.Duration) -> Result(?End, Error) {
    if process.end is .some(_) {
        return .value(process.end);
    }
    let found := recorded(@trace("process.wait") { context.processes.wait(process, timeout) }, process.object)!;
    let .some(reaped) := found else {
        return .value(.none);
    };
    return .value(.some(process.ended(reaped)));
};

/// Sleeps until one of `processes` may have written something, taken of its input or ended, or `timeout` passes. It is a
/// hint for when to call `wait_for` again and may come early; one that has ended is passed over, and with no other it
/// returns at once.
pub const wait_ready := fn(processes: Slice(**Process), timeout: ?time.Duration = .none) -> Result(void, Error)
requires processes.count <= READY_MAX
{
    return recorded(@trace("process.wait_ready") { context.processes.wait_ready(processes, timeout) });
};

/// What a captured program has written to its standard output until now. It moves with the next wait.
pub const Process.output := fn(process: *Process) -> Slice(*u8) {
    return if let .some(capture) := process.capture { capture.contents[0].items } else { .{} };
};

pub const Process.error_output := fn(process: *Process) -> Slice(*u8) {
    return if let .some(capture) := process.capture { capture.contents[1].items } else { .{} };
};

/// What a captured program has written to its channel until now. It moves with the next wait.
pub const Process.messages := fn(process: *Process) -> Slice(*u8) {
    return if let .some(capture) := process.capture { capture.contents[2].items } else { .{} };
};

/// One of what is kept of a captured program.
pub const Kept := enum u8 {
    output;
    error_output;
    messages;
};

/// Drops the first `count` bytes of what is kept, for a caller that reads a program while it runs.
pub const Process.forget := fn(process: *mut Process, kept: Kept, count: u64) {
    if let .some(capture) := process.capture {
        capture.contents[meta.enum_value(kept)].remove_range(0 .. count);
    }
};

/// Ends it at once, with all it started when it is a group, and waits for that. Nothing more of its output is read.
/// Nothing happens to one whose end was already waited for.
pub const Process.abandon := fn(process: *mut Process) {
    if process.end is .some(_) {
        return;
    }
    context.live.state_set(process.object, PROGRAM_KILLED);
    let reaped := recorded(@trace("process.abandon") { context.processes.abandon(process) }, process.object);
    if let .value(end) := reaped {
        process.ended(end);
    }
};

/// Nothing happens to a program whose end was already waited for.
pub const Process.signal := fn(process: *mut Process, signal: Signal) -> Result(void, Error) {
    if process.end is .some(_) {
        return;
    }
    log.debug("process signalled", .{ id = process.id, program = process.program, signal });
    context.live.state_set(
        process.object,
        switch signal {
            case .interrupt: { PROGRAM_INTERRUPTED };
            case .terminate: { PROGRAM_TERMINATED };
            case .kill: { PROGRAM_KILLED };
        },
    );
    return recorded(context.processes.signal(process, signal), process.object);
};

/// The path of the file `run` starts for `program`. A name with a separator is a path itself; any other is looked for
/// in the absolute directories of `PATH` and in the usual ones, and never in the working directory. On Windows a name
/// without an extension gets `.exe`, as does one that is not there without it, and a `.bat` or `.cmd` is no program: the
/// system's shell would read its arguments.
pub const find := fn(program: String, memory: *mut arena.Arena) -> Result(?String, arena.OutOfMemory) {
    if build.target.os == .windows {
        return windows_find(program, context.environment.variable("PATH").or(""), memory);
    }
    if text.contains(program, paths.SEPARATOR) {
        if not is_program(program) {
            return .value(.none);
        }
        return .value(.some(program.copy(memory)!));
    }
    if program.count == 0 {
        return .value(.none);
    }
    // Every directory is tried in scratch, and only the one that has the program is copied into `memory`.
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    for directory in text.split(context.environment.variable("PATH").or(""), ":") {
        if paths.is_absolute(directory) {
            if let .some(path) := program_in(directory, program, scratch, memory)! {
                return .value(.some(path));
            }
        }
    }
    if let .some(home) := context.environment.variable("HOME") {
        if paths.is_absolute(home) {
            let directory := text.join_array(scratch, .{ home, "/.local/bin" })!;
            if let .some(path) := program_in(directory, program, scratch, memory)! {
                return .value(.some(path));
            }
        }
    }
    for index in 0 .. PROGRAM_DIRECTORIES.count {
        if let .some(path) := program_in(PROGRAM_DIRECTORIES[index], program, scratch, memory)! {
            return .value(.some(path));
        }
    }
    let optional := text.join_array(scratch, .{ "/opt/", program, "/bin" })!;
    return program_in(optional, program, scratch, memory);
};

/// The path of `program` in `directory`, in `memory`, where there is such a program. The candidate is made in
/// `scratch` and goes again with the mark that this takes, so a directory without it leaves nothing in `memory`.
const program_in := fn(
    directory: String,
    program: String,
    scratch: *mut arena.Arena,
    memory: *mut arena.Arena,
) -> Result(?String, arena.OutOfMemory) {
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let candidate := paths.join(scratch, directory, program)!;
    if not is_program(candidate) {
        return .value(.none);
    }
    return .value(.some(candidate.copy(memory)!));
};

const is_program := fn(path: String) -> b8 {
    return switch file.information(path) {
        case .value(found): { found.kind == .file and (found.permissions & PERMISSIONS_EXECUTE) != 0 };
        case .error(_): { false };
    };
};

/// The ids of all processes this user may see.
pub const list_all := fn(memory: *mut arena.Arena) -> Result(Slice(*u32), Error) {
    return recorded(@trace("process.list") { context.processes.list(memory) });
};

/// The name of the file process `id` runs, without its directory.
pub const name := fn(id: u32, memory: *mut arena.Arena) -> Result(String, Error) {
    return context.processes.name(id, memory);
};

/// What process `id` has cost until now, `context.environment.process_id` for this program. Two calls and the time
/// between them give its share of the processor.
pub const usage := fn(id: u32) -> Result(Usage, Error) {
    return answer_id(context.processes.usage(id), id, .information);
};

/// The usage told by the texts of a Linux process's `stat` and `status` files, wherever they were read, as a phone's
/// through a debug bridge.
pub const Usage.from_proc := fn(stat: Slice(*u8), status: Slice(*u8)) -> Result(Usage, Error) {
    return usage_read(answer(linux.usage_parse(stat, status), "stat", .information)!);
};

const usage_read := fn(used: linux.Usage) -> Usage {
    return .{
        processor = processor_time(used.processor_nanoseconds),
        resident_bytes = used.resident_bytes,
        resident_bytes_max = used.resident_bytes_max,
        virtual_bytes = used.virtual_bytes,
        swapped_bytes = .some(used.swapped_bytes),
        thread_count = .some(used.thread_count),
    };
};

/// The longest there is for a count from outside that no `Duration` holds.
const processor_time := fn(nanoseconds: u64) -> time.Duration {
    return time.nanoseconds(convert.saturate(s64, nanoseconds));
};

// What every system shares: a start with its pipes, and a wait that moves what goes through them.

/// The clock that waits are measured on, in nanoseconds.
const monotonic := fn() -> s64 {
    return if build.target.os == .windows { windows_time.monotonic() } else { linux_time.monotonic() };
};

const Pipe := struct {
    reader: ?s64;
    writer: ?s64;
};

/// `is_read_here` says which end stays in this program.
const Pipe.open := fn(program: String, is_read_here: b8) -> Result(Pipe, Error) {
    if build.target.os == .windows {
        let (reader, writer) := answer(windows.pipe(is_read_here), program, .pipe)!;
        return .{ reader = .some(convert.exact(s64, reader)), writer = .some(convert.exact(s64, writer)) };
    }
    let (reader, writer) := answer(linux.pipe(), program, .pipe)!;
    return .{ reader = .some(reader), writer = .some(writer) };
};

/// The file that is empty and takes everything, to be closed as a pipe is.
const Pipe.nothing := fn(program: String) -> Result(Pipe, Error) {
    let opened: s64 = if build.target.os == .windows {
        convert.exact(s64, answer(windows_file.open("\\\\.\\NUL", .{ reads = true, writes = true }), program, .start)!)
    } else {
        answer(linux_file.open("/dev/null", linux_file.READ_WRITE, 0), program, .start)!
    };
    return .{ reader = .some(opened), writer = .none };
};

const Pipe.close := fn(pipe: *mut Pipe) {
    pipe_end_close(&mut pipe.reader);
    pipe_end_close(&mut pipe.writer);
};

const pipe_end_close := fn(end: *mut ?s64) {
    if let .some(handle) := *end {
        if build.target.os == .windows {
            windows.close(convert.exact(u64, handle));
        } else {
            linux_file.close(convert.exact(s32, handle));
        }
        *end = .none;
    }
};

/// A moment of the monotonic clock, `.none` for never.
const Deadline := struct {
    nanoseconds: ?s64;
};

const Deadline.after := fn(timeout: ?time.Duration) -> Deadline {
    let .some(duration) := timeout else {
        return .{ nanoseconds = .none };
    };
    // The longest timeout there is ends past the last moment the clock has.
    return .{ nanoseconds = .some(math.add_saturate(monotonic(), math.max(duration.nanoseconds(), 0))) };
};

/// `u64.maximum` for never.
const Deadline.rest := fn(deadline: Deadline) -> u64 {
    let .some(end) := deadline.nanoseconds else {
        return u64.maximum;
    };
    return convert.exact(u64, math.max(end - monotonic(), 0));
};

/// The same for a wait of the system, -1 for never, rounded up so the last wait does not turn into many of zero.
const Deadline.milliseconds := fn(deadline: Deadline) -> s32 {
    if deadline.nanoseconds is .none {
        return -1;
    }
    return deadline.milliseconds_for(deadline.rest());
};

/// `milliseconds` for a `rest` that was just asked, so that a pass over the pipes reads the clock once.
const Deadline.milliseconds_for := fn(deadline: Deadline, rest: u64) -> s32 {
    if deadline.nanoseconds is .none {
        return -1;
    }
    return if rest == 0 { 0 } else { convert.saturate(s32, rest / NANOSECONDS_PER_MILLISECOND + 1) };
};

/// Which of a captured program's pipes a call would not wait on, or whose end it would tell.
const Ready := struct {
    can_write: b8 = false;
    can_read: b8[OUTPUT_COUNT] = .{};
};

const Capture.wait := fn(capture: *mut Capture, timeout_milliseconds: s32) -> Result(Ready, code.Refused) {
    if let .some(exchange) := capture.exchange {
        let (writer, readers) := windows_ends(capture);
        let ready := exchange.wait(writer, capture.input, readers, timeout_milliseconds)!;
        return .value(.{ can_write = ready.can_write, can_read = ready.can_read });
    }
    let mut readers: (?s32)[OUTPUT_COUNT] = .{ .none, .none, .none };
    for index in 0 .. readers.count {
        if let .some(reader) := capture.readers[index] {
            readers[index] = .some(convert.exact(s32, reader));
        }
    }
    let writer: ?s32 = if let .some(end) := capture.writer { .some(convert.exact(s32, end)) } else { .none };
    let ready := linux.pipes_wait(writer, readers, timeout_milliseconds)!;
    return .value(.{ can_write = ready.can_write, can_read = ready.can_read });
};

/// How much of the input was taken.
const Capture.write := fn(capture: *mut Capture, writer: s64) -> Result(u64, code.Refused) {
    if let .some(exchange) := capture.exchange {
        return exchange.written(convert.exact(u64, writer));
    }
    let part := capture.input[..math.min(capture.input.count, PIPE_BYTES)];
    return linux_file.write(convert.exact(s32, writer), part);
};

/// What came through one of the outputs, valid until the next `wait`, `.none` at its end. `room` is for a system that
/// writes where it is told only now.
const Capture.read := fn(
    capture: *mut Capture,
    reader: s64,
    index: u64,
    room: Slice(*mut u8),
) -> Result(?Slice(*u8), code.Refused) {
    if let .some(exchange) := capture.exchange {
        return exchange.taken(convert.exact(u64, reader), index);
    }
    let count := linux_file.read(convert.exact(s32, reader), room)!;
    return .value(if count > 0 { .some(room[..count]) } else { .none });
};

const Capture.writer_close := fn(capture: *mut Capture) {
    if let .some(exchange) := capture.exchange and let .some(writer) := capture.writer {
        exchange.pipe_close(convert.exact(u64, writer), .none);
        capture.writer = .none;
        return;
    }
    pipe_end_close(&mut capture.writer);
};

const Capture.reader_close := fn(capture: *mut Capture, index: u64) {
    if let .some(exchange) := capture.exchange and let .some(reader) := capture.readers[index] {
        exchange.pipe_close(convert.exact(u64, reader), .some(index));
        capture.readers[index] = .none;
        return;
    }
    pipe_end_close(&mut capture.readers[index]);
};

const Capture.close := fn(capture: *mut Capture) {
    capture.writer_close();
    for index in 0 .. capture.readers.count {
        capture.reader_close(index);
    }
    if let .some(exchange) := capture.exchange {
        exchange.finish();
    }
};

/// Whether the program may still read of its input. It may do so with both its outputs closed, as
/// `sh -c 'exec >&- 2>&-; cat > file'` does.
const Capture.has_input := fn(capture: *Capture) -> b8 {
    return capture.writer is .some(_) and capture.input.count > 0;
};

const Capture.has_output := fn(capture: *Capture) -> b8 {
    return capture.readers[0] is .some(_) or capture.readers[1] is .some(_) or capture.readers[2] is .some(_);
};

/// Moves both sides of a program's pipes at once, since a program that waits for a full pipe to be read reads nothing
/// itself. Whether all its outputs have ended and the input is taken or nobody is left to take it; `false` when the
/// deadline came first.
const Process.capture_drain := fn(
    process: *mut Process,
    capture: *mut Capture,
    deadline: Deadline,
) -> Result(b8, Error) {
    let mut late_count: u32 = 0;
    while capture.has_output() or capture.has_input() limit none {
        if capture.input.count == 0 {
            capture.writer_close();
        }
        let rest := deadline.rest();
        if rest == 0 {
            late_count += 1;
        }
        let ready := answer(
            @trace("process.pipes_wait") { capture.wait(deadline.milliseconds_for(rest)) },
            process.program,
            .wait,
        )!;
        if ready.can_write {
            process.capture_write(capture)!;
        }
        for index in 0 .. capture.readers.count {
            if ready.can_read[index] {
                process.capture_read(capture, index)!;
            }
        }
        let is_idle := not (ready.can_write or ready.can_read[0] or ready.can_read[1] or ready.can_read[2]);
        if rest == 0 and (is_idle or late_count == PASSES_LATE_MAX) {
            return false;
        }
    }
    capture.close();
    return true;
};

const Process.capture_write := fn(process: *mut Process, capture: *mut Capture) -> Result(void, Error) {
    let .some(writer) := capture.writer else {
        return;
    };
    switch capture.write(writer) {
        case .value(count): {
            capture.input = capture.input[count..];
            context.live.add(process.object, PROGRAM_INPUT, count);
        };
        case .error(.refused(number)): {
            // A program may end or close its input without having read it all, as `head` does.
            if code.is_unread(number) {
                log.debug(
                    "process left its input unread",
                    .{ id = process.id, program = process.program, bytes = capture.input.count },
                );
                capture.input = .{};
            } else if not code.is_interrupted(number) {
                return answer(.error(.refused(number)), process.program, .write);
            }
        };
    }
};

const Process.capture_read := fn(process: *mut Process, capture: *mut Capture, index: u64) -> Result(void, Error) {
    let .some(reader) := capture.readers[index] else {
        return;
    };
    let output := &mut capture.contents[index];
    let position := output.items.count;
    let room := pushed(output.extend_uninitialized(PIPE_BYTES), process.program, .read)!;
    // What the read did not fill is taken back, in every case below.
    switch capture.read(reader, index, room) {
        case .value(.some(bytes)): {
            // The three numbers stand in the order of the pipes.
            context.live.add(process.object, PROGRAM_OUTPUT + index, bytes.count);
            if meta.address(bytes.start) == meta.address(room.start) {
                output.truncate(position + bytes.count);
                return;
            }
            // A simulated pipe hands out its own bytes, which are copied behind what was captured.
            output.truncate(position);
            pushed(output.append(bytes), process.program, .read)!;
        };
        case .value(.none): {
            output.truncate(position);
            capture.reader_close(index);
        };
        case .error(.refused(number)): {
            output.truncate(position);
            if not code.is_interrupted(number) {
                return answer(.error(.refused(number)), process.program, .read);
            }
        };
    }
};

const system_start := fn(_: *mut Table, arguments: Slice(*String), options: StartOptions) -> Result(Process, Error) {
    let memory := options.memory.or(context.allocator);
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    switch options.streams {
        case .inherited: {
            return system_spawn(arguments, options, .{ .none, .none, .none, .none }, scratch);
        };
        case .discarded: {
            let mut nothing := Pipe.nothing(arguments[0])!;
            defer nothing.close();
            let end := nothing.reader;
            return system_spawn(arguments, options, .{ end, end, end, .none }, scratch);
        };
        case .captured: {
            return system_start_captured(arguments, options, memory, scratch);
        };
    }
};

const system_start_captured := fn(
    arguments: Slice(*String),
    options: StartOptions,
    memory: *mut arena.Arena,
    scratch: *mut arena.Arena,
) -> Result(Process, Error) {
    let program := arguments[0];
    let mut input := Pipe.open(program, false)!;
    defer input.close();
    let mut output := Pipe.open(program, true)!;
    defer output.close();
    let mut error_output := Pipe.open(program, true)!;
    defer error_output.close();
    let mut messages: Pipe = if options.has_channel {
        Pipe.open(program, true)!
    } else {
        .{ reader = .none, writer = .none }
    };
    defer messages.close();
    let room := pushed(memory.push_uninitialized(Capture, 1), program, .start)!;
    let mut exchange: ?*mut windows.Exchange = .none;
    if build.target.os == .windows {
        // It is where the system writes, so it stands beside the capture and never on a stack.
        let kept := pushed(memory.push(windows.Exchange), program, .start)!;
        answer(kept.begin(), program, .pipe)!;
        exchange = .some(kept);
    }
    defer(.error) if let .some(kept) := exchange { kept.finish(); }
    let mut process := system_spawn(
        arguments,
        options,
        .{ input.reader, output.writer, error_output.writer, messages.writer },
        scratch,
    )!;
    room[0] = .{
        input = options.input.bytes(),
        writer = input.writer,
        readers = .{ output.reader, error_output.reader, messages.reader },
        contents = .{ .create(memory), .create(memory), .create(memory) },
        exchange,
    };
    process.capture = .some(&mut room[0]);
    // These ends are the capture's now. The child's are closed here, or the end of its output would never come.
    input.writer = .none;
    output.reader = .none;
    error_output.reader = .none;
    messages.reader = .none;
    return process;
};

const system_spawn := fn(
    arguments: Slice(*String),
    options: StartOptions,
    streams: (?s64)[4],
    scratch: *mut arena.Arena,
) -> Result(Process, Error) {
    return if build.target.os == .windows {
        windows_spawn(arguments, options, streams, scratch)
    } else {
        linux_spawn(arguments, options, streams, scratch)
    };
};

const system_channel_take := fn(_: *mut Table) -> Result(?s64, Error) {
    let .some(told) := context.environment.variable(CHANNEL_VARIABLE) else {
        return .value(.none);
    };
    // C's list of variables loses it on the first call, and this program's own list is as it was at the start.
    if context.crashing.has_channel.exchange(true, .relaxed) {
        return .value(.none);
    }
    let .value(number) := u64.parse(told) else {
        return .error(.failed(.{ process = "self", operation = .pipe, code = code.INVALID }));
    };
    let taken: s64 = if build.target.os == .windows {
        convert.exact(s64, answer(windows.channel_take(number, CHANNEL_VARIABLE), "self", .pipe)!)
    } else {
        answer(linux.channel_take(f"{CHANNEL_VARIABLE}\0".bytes().start), "self", .pipe)!
    };
    return .value(.some(taken));
};

const system_channel_write := fn(_: *mut Table, handle: s64, bytes: Slice(*u8)) -> Result(void, code.Refused) {
    let mut rest := bytes;
    while rest.count > 0 limit none {
        let written := if build.target.os == .windows {
            windows_file.write(convert.exact(u64, handle), rest, windows_file.AT_END)
        } else {
            linux_file.write(convert.exact(s32, handle), rest)
        };
        switch written {
            case .value(count): { rest = rest[count..]; };
            case .error(.refused(number)): {
                if not code.is_interrupted(number) {
                    return .error(.refused(number));
                }
            };
        }
    }
};

const system_channel_close := fn(_: *mut Table, handle: s64) {
    let mut end: ?s64 = .some(handle);
    pipe_end_close(&mut end);
};

/// The variables of a child as `NAME=value`, this program's own but for those `options` has. The channel this program
/// was started with is not the child's.
const settings_read := fn(
    options: *StartOptions,
    program: String,
    scratch: *mut arena.Arena,
) -> Result(Slice(*String), Error) {
    let mut settings := list.DynamicArray(String).create(scratch);
    pushed(settings.reserve(context.environment.variables.count + options.environment.count), program, .start)!;
    for variable in context.environment.variables {
        let is_own := variable.name != CHANNEL_VARIABLE;
        if is_own and environment.variable_find(options.environment, variable.name) is .none {
            let setting := pushed(text.join_array(scratch, .{ variable.name, "=", variable.value }), program, .start)!;
            _ = pushed(settings.push(setting), program, .start)!;
        }
    }
    for variable in options.environment {
        let setting := pushed(text.join_array(scratch, .{ variable.name, "=", variable.value }), program, .start)!;
        _ = pushed(settings.push(setting), program, .start)!;
    }
    return settings.items;
};

const system_wait := fn(_: *mut Table, process: *mut Process, timeout: ?time.Duration) -> Result(?End, Error) {
    let deadline := Deadline.after(timeout);
    if let .some(capture) := process.capture {
        // One that holds its pipes open still writes, and its end now would lose the rest.
        if not process.capture_drain(capture, deadline)! {
            return .value(.none);
        }
    }
    if deadline.nanoseconds is .some(_) {
        let ended := if build.target.os == .windows {
            windows.has_ended(convert.exact(u64, process.handle), deadline.rest())
        } else {
            linux.has_ended(process.id, deadline.rest())
        };
        if not answer(ended, process.program, .wait)! {
            return .value(.none);
        }
    }
    return .value(.some(process.reap()!));
};

const system_abandon := fn(_: *mut Table, process: *mut Process) -> Result(End, Error) {
    // It may have ended by itself just now, and is there to be waited for all the same.
    if build.target.os == .windows {
        _ = windows.kill(convert.exact(u64, process.handle), windows_group(process));
    } else {
        _ = linux.signal_send(process.id, process.is_group, linux.SIGNAL_KILL);
    }
    if let .some(capture) := process.capture {
        capture.close();
    }
    return process.reap();
};

/// Waits for its end and has the system forget it.
const Process.reap := fn(process: *mut Process) -> Result(End, Error) {
    if build.target.os == .windows {
        let ended := windows.reap(convert.exact(u64, process.handle), windows_group(process));
        let reaped := answer(ended, process.program, .wait)!;
        process.handle = -1;
        process.group = -1;
        if reaped.status > u8.maximum {
            // The code every target has is one byte, and a crash has a number past it.
            log.debug(
                "process ended with a status",
                .{ id = process.id, program = process.program, status = reaped.status },
            );
        }
        return end_of(reaped.exit_code, reaped.processor_nanoseconds, reaped.resident_bytes_max);
    }
    if process.handle >= 0 {
        linux_file.close(convert.exact(s32, process.handle));
        process.handle = -1;
    }
    let reaped := answer(linux.reap(process.id), process.program, .wait)!;
    return end_of(reaped.exit_code, reaped.processor_nanoseconds, reaped.resident_bytes_max);
};

const end_of := fn(exit_code: u8, processor_nanoseconds: u64, resident_bytes_max: u64) -> End {
    return .{ exit_code, processor = processor_time(processor_nanoseconds), resident_bytes_max };
};

// Linux.

const linux_spawn := fn(
    arguments: Slice(*String),
    options: StartOptions,
    streams: (?s64)[4],
    scratch: *mut arena.Arena,
) -> Result(Process, Error) {
    let program := arguments[0];
    let .some(found) := pushed(find(program, scratch), program, .start)! else {
        return .error(.not_found(.{ program }));
    };
    // The child stands in `directory` when it opens the file, and a relative path was looked at from here. Links stay as
    // they are written, since a script reads the name it was started under.
    let path := if options.directory is .none or paths.is_absolute(found) {
        found
    } else {
        let here := file.absolute(".", scratch).or(context.environment.working_directory);
        pushed(text.join_array(scratch, .{ here, paths.SEPARATOR, found }), program, .start)!
    };

    let mut texts := list.DynamicArray(?*u8).create(scratch);
    for argument in arguments {
        c_text_push(&mut texts, *argument, program, scratch)!;
    }
    _ = pushed(texts.push(.none), program, .start)!;

    let mut settings := list.DynamicArray(?*u8).create(scratch);
    let settings_count := context.environment.variables.count + options.environment.count + 2;
    pushed(settings.reserve(settings_count), program, .start)!;
    for variable in context.environment.variables {
        let is_own := variable.name != CHANNEL_VARIABLE;
        if is_own and environment.variable_find(options.environment, variable.name) is .none {
            c_setting_push(&mut settings, variable.name, variable.value, program, scratch)!;
        }
    }
    for variable in options.environment {
        c_setting_push(&mut settings, variable.name, variable.value, program, scratch)!;
    }
    if streams[3] is .some(_) {
        c_text_push(&mut settings, f"{CHANNEL_VARIABLE}={linux.CHANNEL}", program, scratch)!;
    }
    _ = pushed(settings.push(.none), program, .start)!;

    let mut given: (?s32)[4] = .{ .none, .none, .none, .none };
    for index in 0 .. given.count {
        if let .some(stream) := streams[index] {
            given[index] = .some(convert.exact(s32, stream));
        }
    }
    let id := answer(
        linux.spawn(
            .{
                path = c_text(path, program, scratch)!,
                arguments = texts.items.start,
                variables = settings.items.start,
                directory = if let .some(chosen) := options.directory { .some(
                    c_text(chosen, program, scratch)!,
                ) } else { .none },
                streams = given,
                is_group = options.is_group,
            },
        ),
        program,
        .start,
    )!;
    // A descriptor that is readable once the child has ended, so a wait for many children sleeps without a look at each.
    // A kernel or a sandbox without `pidfd_open` leaves -1, and that child is looked at every `READY_STEP_MILLISECONDS`.
    let handle: s64 = if let .value(descriptor) := linux.pidfd_open(id) { convert.exact(s64, descriptor) } else { -1 };
    return .{ program, id, is_group = options.is_group, handle };
};

const c_text_push := fn(
    texts: *mut list.DynamicArray(?*u8),
    value: String,
    program: String,
    scratch: *mut arena.Arena,
) -> Result(void, Error) {
    _ = pushed(texts.push(.some(c_text(value, program, scratch)!)), program, .start)!;
};

/// `name=value` and its zero byte, written once into `scratch`, and pushed as the C text of one variable.
const c_setting_push := fn(
    settings: *mut list.DynamicArray(?*u8),
    name: String,
    value: String,
    program: String,
    scratch: *mut arena.Arena,
) -> Result(void, Error) {
    if 0 in name.bytes() or 0 in value.bytes() {
        return .error(.failed(.{ process = program, operation = .start, code = code.INVALID }));
    }
    let setting := pushed(text.join_array(scratch, .{ name, "=", value, "\0" }), program, .start)!;
    _ = pushed(settings.push(.some(setting.start)), program, .start)!;
};

/// One that holds a zero byte is refused: the program would read a shorter one.
const c_text := fn(value: String, program: String, scratch: *mut arena.Arena) -> Result(*u8, Error) {
    if 0 in value.bytes() {
        return .error(.failed(.{ process = program, operation = .start, code = code.INVALID }));
    }
    return pushed(text.c_string(scratch, value), program, .start);
};

const linux_wait_ready := fn(
    _: *mut Table,
    processes: Slice(**Process),
    timeout: ?time.Duration,
) -> Result(void, Error) {
    let mut ends := meta.unwritten(linux.PipeEnd[linux.ENDS_MAX]);
    let mut count: u64 = 0;
    let mut has_running := false;
    let mut has_silent := false;
    for index in 0 .. processes.count {
        if processes[index].end is .some(_) {
            continue;
        }
        has_running = true;
        let before := count;
        if processes[index].handle >= 0 {
            ends[count] = .{ descriptor = convert.exact(s32, processes[index].handle) };
            count += 1;
        }
        if let .some(capture) := processes[index].capture {
            for side in 0 .. capture.readers.count {
                if let .some(reader) := capture.readers[side] {
                    ends[count] = .{ descriptor = convert.exact(s32, reader) };
                    count += 1;
                }
            }
            // A program that reads much before it writes anything waits for the rest of its input.
            if let .some(writer) := capture.writer and capture.input.count > 0 {
                ends[count] = .{ descriptor = convert.exact(s32, writer), is_writer = true };
                count += 1;
            }
        }
        // The end of one with neither a pidfd nor an open pipe wakes nobody, so the sleep is kept short.
        has_silent = has_silent or count == before;
    }
    if not has_running {
        return;
    }
    let whole := Deadline.after(timeout).milliseconds();
    let sleep := if has_silent and (whole < 0 or whole > READY_STEP_MILLISECONDS) {
        READY_STEP_MILLISECONDS
    } else {
        whole
    };
    return answer(linux.ends_wait(ends[..count], sleep), "children", .wait);
};

const linux_signal := fn(_: *mut Table, process: *mut Process, signal: Signal) -> Result(void, Error) {
    let number := switch signal {
        case .interrupt: { linux.SIGNAL_INTERRUPT };
        case .terminate: { linux.SIGNAL_TERMINATE };
        case .kill: { linux.SIGNAL_KILL };
    };
    return answer(linux.signal_send(process.id, process.is_group, number), process.program, .signal);
};

/// The entries of a directory of `/proc` that are named by a number, as processes and descriptors are.
const linux_numbers := fn(path: String, memory: *mut arena.Arena) -> Result(Slice(*u32), Error) {
    let mut listing := answer(linux_file.Listing.open(path), path, .list)!;
    defer listing.close();
    let mut numbers := list.DynamicArray(u32).create(memory);
    loop limit none {
        let .some(entry) := answer(listing.next(), path, .list)! else {
            return numbers.items;
        };
        let .value(entry_name) := text.from_utf8(entry) else {
            continue;
        };
        if let .value(number) := u32.parse(entry_name) {
            _ = pushed(numbers.push(number), path, .list)!;
        }
    }
};

const linux_list := fn(_: *mut Table, memory: *mut arena.Arena) -> Result(Slice(*u32), Error) {
    return linux_numbers("/proc", memory);
};

const linux_descriptors := fn(_: *mut Table, memory: *mut arena.Arena) -> Result(Slice(*Descriptor), Error) {
    let path := "/proc/self/fd";
    let mut found := list.DynamicArray(Descriptor).create(memory);
    let mut target: u8[linux_file.PATH_BYTES_MAX] = .{};
    for number in linux_numbers(path, memory)! {
        // The listing's own descriptor is among them, and gone by now.
        let .value(count) := linux_file.link_read(f"{path}/{*number}", &mut target) else {
            continue;
        };
        let kept := pushed(text.from_utf8_lossy(memory, target[..count]), path, .list)!;
        _ = pushed(found.push(.{ number = *number, target = kept }), path, .list)!;
    }
    return found.items;
};

const linux_maps := fn(_: *mut Table, memory: *mut arena.Arena) -> Result(Slice(*Map), Error) {
    let program := "self";
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);

    let bytes := answer(linux.maps_read(scratch), program, .information)!;
    let source := pushed(text.from_utf8_lossy(scratch, bytes), program, .information)!;
    let mut found := list.DynamicArray(Map).create(memory);
    for line in text.lines(source) {
        let .some((first, rest)) := text.cut(line, " ") else {
            continue;
        };
        if let .some((start_text, end_text)) := text.cut(first, "-") {
            let .some(start_address) := hexadecimal_read(start_text) else {
                continue;
            };
            let .some(end_address) := hexadecimal_read(end_text) else {
                continue;
            };
            let marks := rest.bytes();
            if marks.count < 4 {
                continue;
            }
            let kept := pushed(map_name(rest).copy(memory), program, .information)!;
            _ = pushed(
                found.push(
                    .{
                        start = start_address,
                        end = end_address,
                        name = kept,
                        is_readable = marks[0] == 'r',
                        is_writable = marks[1] == 'w',
                        is_executable = marks[2] == 'x',
                        is_shared = marks[3] == 's',
                    },
                ),
                program,
                .information,
            )!;
        } else if first == "Rss:" and found.items.count > 0 {
            // A mapping's numbers follow its own line.
            if let .some((kibibytes, _)) := linux.number_read(rest.bytes(), 0) {
                found.items[found.items.count - 1].resident_bytes = math.multiply_saturate(kibibytes, 1024);
            }
        }
    }
    return found.items;
};

/// What stands after the permissions, the offset, the device and the inode of a mapping's line.
const map_name := fn(fields: String) -> String {
    let mut rest := fields;
    for _ in 0 .. 4 {
        let .some((_, after)) := text.cut(rest, " ") else {
            return "";
        };
        rest = after;
    }
    return text.trim(rest);
};

const hexadecimal_read := fn(digits: String) -> ?u64 {
    if digits.count == 0 or digits.count > HEXADECIMAL {
        return .none;
    }
    let mut value: u64 = 0;
    let bytes := digits.bytes();
    for index in 0 .. bytes.count {
        value = value * HEXADECIMAL + text.hex_digit_value(bytes[index])?;
    }
    return .some(value);
};

const linux_name := fn(_: *mut Table, id: u32, memory: *mut arena.Arena) -> Result(String, Error) {
    let mut bytes: u8[linux_file.PATH_BYTES_MAX] = .{};
    let count := answer_id(linux.name(id, &mut bytes), id, .information)!;
    let name := text.from_utf8_lossy(memory, bytes[..count]);
    if name is .value(_) {
        return pushed(name, "", .information);
    }
    return pushed(name, f"{id}", .information);
};

const linux_usage := fn(_: *mut Table, id: u32) -> Result(Usage, code.Refused) {
    return usage_read(linux.usage(id)!);
};

const linux_resident_max_reset := fn(_: *mut Table) -> Result(void, Error) {
    return answer(linux.resident_max_reset(), "self", .information);
};

const linux_children_resident_bytes_max := fn(_: *mut Table) -> Result(u64, Error) {
    return answer(linux.children_resident_bytes_max(), "self", .information);
};

const linux_gpu_usage := fn(_: *mut Table, monitor: *mut GpuMonitor) -> Result(GpuUsage, Error) {
    return answer(monitor.sample(), "self", .information);
};

const linux_exit := fn(_: *mut Table, exit_code: u8) -> noreturn {
    linux.exit(exit_code);
};

// Windows.

/// This side of a capture's pipes as the system's handles.
const windows_ends := fn(capture: *Capture) -> (?u64, (?u64)[OUTPUT_COUNT]) {
    let mut readers: (?u64)[OUTPUT_COUNT] = .{ .none, .none, .none };
    for index in 0 .. readers.count {
        if let .some(reader) := capture.readers[index] {
            readers[index] = .some(convert.exact(u64, reader));
        }
    }
    let writer: ?u64 = if let .some(end) := capture.writer { .some(convert.exact(u64, end)) } else { .none };
    return (writer, readers);
};

const windows_group := fn(process: *Process) -> u64 {
    return if process.group < 0 { windows.HANDLE_NONE } else { convert.exact(u64, process.group) };
};

const windows_spawn := fn(
    arguments: Slice(*String),
    options: StartOptions,
    streams: (?s64)[4],
    scratch: *mut arena.Arena,
) -> Result(Process, Error) {
    let program := arguments[0];
    if windows.is_batch(program) {
        return .error(.failed(.{ process = program, operation = .start, code = windows_code.NOT_A_PROGRAM }));
    }
    // Where the child would look, when it is given a list of its own.
    let own_path := context.environment.variable("PATH").or("");
    let path := environment.variable_find(options.environment, "PATH").or(own_path);
    let .some(found) := pushed(windows_find(program, path, scratch), program, .start)! else {
        return .error(.not_found(.{ program }));
    };
    let mut given: (?u64)[3] = .{ .none, .none, .none };
    for index in 0 .. given.count {
        if let .some(stream) := streams[index] {
            given[index] = .some(convert.exact(u64, stream));
        }
    }
    let child := answer(
        windows.spawn(
            .{
                path = found,
                arguments,
                variables = settings_read(&options, program, scratch)!,
                directory = options.directory,
                streams = given,
                channel = if let .some(end) := streams[3] { .some(convert.exact(u64, end)) } else { .none },
                channel_variable = CHANNEL_VARIABLE,
                is_group = options.is_group,
            },
            scratch,
        ),
        program,
        .start,
    )!;
    return .{
        program,
        id = child.id,
        is_group = options.is_group,
        handle = convert.exact(s64, child.process),
        group = if options.is_group { convert.exact(s64, child.job) } else { -1 },
    };
};

/// `find` with `path` for `PATH`.
const windows_find := fn(
    program: String,
    path: String,
    memory: *mut arena.Arena,
) -> Result(?String, arena.OutOfMemory) {
    if program.count == 0 or windows.is_batch(program) {
        return .value(.none);
    }
    let is_spelled := text.contains(program, "/") or text.contains(program, "\\") or text.contains(program, ":");
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    if is_spelled {
        return windows_program_at(program, scratch, memory);
    }
    for directory in text.split(path, ";") {
        if paths.is_absolute(directory) {
            let candidate_mark := scratch.scope_begin();
            defer scratch.scope_end(candidate_mark);
            let candidate := paths.join(scratch, directory, program)!;
            if let .some(found) := windows_program_at(candidate, scratch, memory)! {
                return .value(.some(found));
            }
        }
    }
    return .value(.none);
};

/// `path`, or `path.exe`, in `memory`. The `.exe` is tried in `scratch`. What follows the last dot need not be an
/// extension, as in `python3.11`.
const windows_program_at := fn(
    path: String,
    scratch: *mut arena.Arena,
    memory: *mut arena.Arena,
) -> Result(?String, arena.OutOfMemory) {
    if paths.extension(path).count > 0 and windows_is_program(path) {
        return .value(.some(path.copy(memory)!));
    }
    let whole := text.join_array(scratch, .{ path, ".exe" })!;
    if not windows_is_program(whole) {
        return .value(.none);
    }
    return .value(.some(whole.copy(memory)!));
};

/// Windows has no mark for what may run, so any file may be tried.
const windows_is_program := fn(path: String) -> b8 {
    return if let .value(found) := file.information(path) { found.kind == .file } else { false };
};

const windows_wait_ready := fn(
    _: *mut Table,
    processes: Slice(**Process),
    timeout: ?time.Duration,
) -> Result(void, Error) {
    let mut handles: u64[windows.WAITS_MAX] = .{};
    let mut count: u64 = 0;
    for index in 0 .. processes.count {
        let process := processes[index];
        if process.end is .some(_) {
            continue;
        }
        handles[count] = convert.exact(u64, process.handle);
        if let .some(capture) := process.capture and let .some(exchange) := capture.exchange {
            let (writer, readers) := windows_ends(capture);
            // One whose pipes are all done with has only its own end left to wait for.
            if capture.has_output() or capture.has_input() {
                let ready := exchange.look(writer, capture.input, readers);
                if ready.is_any() {
                    return;
                }
                handles[count] = exchange.event;
            }
        }
        count += 1;
    }
    if count == 0 {
        return;
    }
    return answer(windows.handles_wait(handles[..count], Deadline.after(timeout).milliseconds()), "children", .wait);
};

const windows_signal := fn(_: *mut Table, process: *mut Process, signal: Signal) -> Result(void, Error) {
    let asked := switch signal {
        case .kill: { windows.kill(convert.exact(u64, process.handle), windows_group(process)) };
        case .interrupt, .terminate: {
            if process.is_group { windows.interrupt(process.id) } else { .error(.refused(code.NOT_SUPPORTED)) }
        };
    };
    return answer(asked, process.program, .signal);
};

const windows_list := fn(_: *mut Table, memory: *mut arena.Arena) -> Result(Slice(*u32), Error) {
    return answer(windows.list(memory), "all", .list);
};

const windows_name := fn(_: *mut Table, id: u32, memory: *mut arena.Arena) -> Result(String, Error) {
    let bytes := answer_id(windows.name(id, memory), id, .information)!;
    let name := text.from_utf8_lossy(memory, bytes);
    if name is .value(_) {
        return pushed(name, "", .information);
    }
    return pushed(name, f"{id}", .information);
};

const windows_usage := fn(_: *mut Table, id: u32) -> Result(Usage, code.Refused) {
    let used := windows.usage(id)!;
    return .value(
        .{
            processor = processor_time(used.processor_nanoseconds),
            resident_bytes = used.resident_bytes,
            resident_bytes_max = used.resident_bytes_max,
            virtual_bytes = used.virtual_bytes,
            swapped_bytes = .none,
            thread_count = .none,
        },
    );
};

const windows_resident_max_reset := fn(_: *mut Table) -> Result(void, Error) {
    return answer(.error(.refused(code.NOT_SUPPORTED)), "self", .information);
};

const windows_children_resident_bytes_max := fn(_: *mut Table) -> Result(u64, Error) {
    return answer(.error(.refused(code.NOT_SUPPORTED)), "self", .information);
};

const windows_maps := fn(_: *mut Table, memory: *mut arena.Arena) -> Result(Slice(*Map), Error) {
    let program := "self";
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let room := pushed(scratch.push_uninitialized(u16, WINDOWS_PATH_UNITS_MAX), program, .information)!;
    let mut found := list.DynamicArray(Map).create(memory);
    let mut address: u64 = 0;
    while let .some(region) := windows_page.Region.of(address) limit none {
        address = region.start + region.bytes;
        if region.state == windows_page.REGION_FREE {
            continue;
        }
        let mut map: Map = .{ start = region.start, end = address };
        // Pages that are only reserved have no access and nothing resident, and there may be terabytes of them.
        if region.state == windows_page.REGION_COMMITTED {
            let is_open := (region.access & windows_page.ACCESS_GUARD) == 0;
            map.is_readable = is_open and (region.access & windows_page.ACCESS_READ) != 0;
            map.is_writable = is_open and (region.access & windows_page.ACCESS_WRITE) != 0;
            map.is_executable = is_open and (region.access & windows_page.ACCESS_EXECUTE) != 0;
            let bytes: Slice(*u8) = .{ start = raw.at(region.start), count = region.bytes };
            map.resident_bytes = answer(page.resident_bytes(bytes), program, .information)!;
        }
        map.is_shared = region.kind == windows_page.REGION_MAPPED;
        if region.kind != windows_page.REGION_PRIVATE {
            let path := answer(windows.mapped_file(region.start, room, scratch), program, .information)!;
            map.name = pushed(text.from_utf8_lossy(memory, path), program, .information)!;
        }
        _ = pushed(found.push(map), program, .information)!;
    }
    return found.items;
};

const windows_descriptors := fn(_: *mut Table, memory: *mut arena.Arena) -> Result(Slice(*Descriptor), Error) {
    let program := "self";
    let mut found := list.DynamicArray(Descriptor).create(memory);
    let mut handles := answer(windows.Handles.open(), program, .list)!;
    while let .some(handle) := answer(handles.next(memory), program, .list)! limit none {
        let target := pushed(text.from_utf8_lossy(memory, handle.target), program, .list)!;
        _ = pushed(found.push(.{ number = handle.number, target }), program, .list)!;
    }
    return found.items;
};

/// The driver's numbers are behind tables of C functions, which the language has no call for.
const windows_gpu_usage := fn(_: *mut Table, _: *mut GpuMonitor) -> Result(GpuUsage, Error) {
    return answer(.error(.refused(code.NOT_SUPPORTED)), "self", .information);
};

const windows_exit := fn(_: *mut Table, exit_code: u8) -> noreturn {
    windows.exit(exit_code);
};
