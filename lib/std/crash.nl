//! What happens when a program traps. Before the crash handler runs, every thread's registers and stack, the open
//! spans, everything alive, the last log records and the machine are written into a report, R-208, in every build. The
//! report and the first lines on standard error are all there is to see: nothing opens a window.
//!
//! ```nya
//! crash.note("level", level.name);
//!
//! #crash.Observer
//! const autosave := fn(trap: *meta.Trap) {
//!     world_save("crash.save");
//! };
//! ```
//!
//! The report is a file of text, and after the line `MEMORY` the raw stacks. Those may hold secrets, so only its owner
//! can read it and its first lines say so. The names of frames and the values of locals come from the debug
//! information, which `nya crash <report>` reads outside the crashed process, R-162; the report has the build id and
//! the address of every module for it. `frame_write` is the one place that prints a frame here, and is where this
//! program would name them itself.
scope crash;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const build := scope "std/build";
const convert := scope "std/convert";
const error := scope "std/error";
const file := scope "std/file";
const invariants := scope "std/test/invariant";
const io := scope "std/io";
const linux := scope "std/os/linux/crash";
const linux_thread := scope "std/os/linux/thread";
const list := scope "std/list";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const platform := scope "std/platform";
const process := scope "std/process";
const random := scope "std/random";
const rate := scope "std/time/rate";
const raw := scope "std/os/raw";
const slice := scope "std/slice";
const terminal := scope "std/terminal";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";
const windows := scope "std/os/windows/crash";
const windows_thread := scope "std/os/windows/thread";

/// How many threads a report has the stacks of, and how much of each.
pub const THREADS_MAX: u64 = 256;
pub const STACK_BYTES_MAX: u64 = 1048576;

/// Of all stacks in one report together. The thread that crashed has its own whatever the others take.
const STACKS_BYTES_MAX: u64 = 67108864;

/// How many reports wait on the disk. A program that starts removes the oldest above that.
const REPORTS_MAX: u64 = 32;

/// How many reports that the user allowed to be sent wait on the disk, oldest removed first. A program that never calls
/// `reports_send` would keep them all, each up to 64 MiB of stacks, and list them at every start.
const APPROVED_MAX: u64 = 128;

/// What `report_read` reads at most of a report before it gives up looking for `MEMORY`: its sections and a header.
const REPORT_TEXT_BYTES_MAX: u64 = 13 * SECTION_BYTES_MAX;

/// How much of a report `report_read` takes from the disk at a time.
const REPORT_CHUNK_BYTES: u64 = 65536;

/// How many threads that trapped beside the first one a report tells of.
const SECONDS_MAX: u64 = 8;

/// How many records a report shows of each thread that did not crash.
const LOG_OTHER_MAX: u64 = 16;

/// The `trap:` line with the message behind it.
const LINE_BYTES_MAX: u64 = 4096;

/// How often the capture goes on after a trap of its own.
const AGAIN_MAX: u32 = 8;

/// How deep a stack is walked.
pub const FRAMES_MAX: u64 = 128;

/// The same for a thread that did not crash, so that all of them fit. Its raw stack has the rest.
const FRAMES_OTHER_MAX: u64 = 32;

pub const MODULES_MAX: u64 = 256;

/// Room for the system's list of modules while it is read.
const MAPS_BYTES: u64 = 8192;

/// The bytes of one section of the report; what is over is cut, and the report says so.
const SECTION_BYTES_MAX: u64 = 1048576;
/// What formatting takes besides.
const SCRATCH_BYTES: u64 = 4194304;

const PATH_BYTES_MAX: u64 = 1024;
const REGISTERS_MAX: u64 = 34;

/// A capture that has not ended by then never will, and neither will the observers and the crash handler after it.
const WATCHDOG_SECONDS: u32 = 10;

/// How many places of earlier errors a report shows.
const ERRORS_MAX: u64 = 64;

/// How many reports one second may have.
const SAME_SECOND_MAX: u64 = 16;

const EXTENSION := ".crash";
/// The name of a report its user allowed to be sent.
const APPROVED := ".send.crash";
/// The line the text ends with.
const MEMORY_LINE := "MEMORY\n";

/// The status of a program that trapped, and of one whose crash handler did, R-121.
const EXIT_TRAPPED: u8 = 101;
const EXIT_HANDLER_TRAPPED: u8 = 70;

/// Runs after the report is written and before the crash handler, on the thread that trapped, and only when memory is
/// sound. They run in the order of their symbols. One that traps ends the program.
pub const Observer := struct {};

const Observing := fn(trap: *meta.Trap);

pub const Observer.check := fn(observer: *Observer, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    _ = observer;
    if meta.type_of(target) == Observing {
        return .{};
    }
    return meta.refused(target.span, "a crash observer is a `fn(trap: *meta.Trap)`");
};

const OBSERVERS := meta.tagged(Observer);

/// Leaves a line for the report: what the program is at, which file it reads, the last input. The same name replaces
/// the line it left before, `""` takes it away, and both are copied. It costs a short lock and two copies.
pub const note := fn(name: String, words: String) {
    context.live.note_set(name, words);
};

/// Whether a check caught the trap, so memory is as the program left it. After a hardware fault, a full stack or a
/// refused reservation nothing can be relied on, not even the heap.
pub const is_sound := fn(trap: *meta.Trap) -> b8 {
    return switch trap.kind {
        case .stack, .fault, .out_of_memory: { false };
        case _: { true };
    };
};

// What the system layer tells.

pub const Registers := struct {
    /// In the order of `register_names()`.
    values: u64[REGISTERS_MAX] = .{};
    stack_pointer: u64 = 0;
    instruction: u64 = 0;
};

/// A hardware fault or a signal from C.
pub const Fault := struct {
    name: String;
    /// The signal, or the exception on Windows.
    number: u32;
    code: s32;
    address: u64;
    is_stack: b8;
    registers: Registers;
};

/// A shared library or the program itself, as it is mapped.
pub const Module := struct {
    path_bytes: u8[256] = .{};
    path_count: u64 = 0;
    start: u64 = 0;
    end: u64 = 0;
    build_id: u8[32] = .{};
    build_id_count: u64 = 0;
};

/// A path that is too long keeps its end.
pub const Module.create := fn(path: Slice(*u8), start: u64, end: u64) -> Module {
    let mut module: Module = .{ path_count = math.min(path.count, 256), start, end };
    let cut_count := path.count - module.path_count;
    for index in 0 .. module.path_count {
        module.path_bytes[index] = path[cut_count + index];
    }
    return module;
};

pub const Module.path := fn(module: *Module) -> String {
    return .{ start = &module.path_bytes[0], count = module.path_count };
};

pub const Module.path_is := fn(module: *Module, path: Slice(*u8)) -> b8 {
    let cut_count := math.subtract_saturate(path.count, module.path_bytes.count);
    return module.path().bytes() == path[cut_count..];
};

const Stopped := struct {
    is_told: atomic.Atomic(b8) = .{};
    id: u64 = 0;
    /// `.none` where the system stopped the thread and does not give them.
    registers: ?Registers = .none;
};

/// A trap on another thread while the first one is captured.
const Second := struct {
    /// 0 until a thread has the place.
    id: atomic.Atomic(u64) = .{};
    is_told: atomic.Atomic(b8) = .{};
    kind: meta.TrapKind = .assert;
    site: meta.Location = error.NOWHERE;
    fault: ?Fault = .none;
    words_bytes: u8[256] = .{};
    words_count: u64 = 0;
};

/// What the crash capture works with, made when the program starts, since a crash allocates nothing. It stands in the
/// process record of `std/context` as `context.crashing`, and every thread sees the same one.
@synchronizes
pub const State := struct {
    is_ready: b8 = false;
    /// The system id of the thread that trapped first, 0 while none has. That thread alone writes what follows, but for
    /// what others tell of themselves.
    crashed: atomic.Atomic(u64) = .{};
    /// Set once it is in `capture`, so its next trap is one of the capture itself.
    is_capturing: b8 = false;
    /// The `trap:` line, made before anything that may not end, so that the watchdog can print it.
    line_bytes: u8[LINE_BYTES_MAX] = .{};
    line_count: atomic.Atomic(u64) = .{};
    is_line_told: atomic.Atomic(b8) = .{};
    /// Standard error stands in the middle of a line.
    is_line_open: b8 = false;
    /// Raised when frames were abandoned, by a boundary, R-334, or the end of a simulated run, so that a change of an
    /// arena they left half done is known to be stale. `allocation.changes_forget` raises it.
    changes_epoch: atomic.Atomic(u32) = .{};
    is_handling: atomic.Atomic(b8) = .{};
    /// Whether the channel this program was started with is taken, `process.channel`.
    has_channel: atomic.Atomic(b8) = .{};
    /// Where a crash tells its kind and its report beside standard error, the channel of a test's process; 0 for
    /// nowhere. What a program prints cannot get in there, so the runner believes it.
    told_to: u64 = 0;
    /// Set once the program ends in order, so that `process.exit` in a shutdown function runs none twice.
    is_ending: atomic.Atomic(b8) = .{};
    /// Set for good once the program is replayed, `sim.replay_start`. A crash then tells the same on standard error, but
    /// writes no file, runs no crash handler of the program and starts nothing again.
    is_replayed: atomic.Atomic(b8) = .{};
    /// What a crash ends with by itself, in a replay what the live program ended with.
    status: u8 = EXIT_TRAPPED;
    /// Told the status a crash ends with, for a recording.
    status_keep: ?fn(status: u8) = .none;
    /// What the capture is at, for a trap in the middle of it.
    step: String = "";
    /// Which section is next, so that one that traps is left out and the rest still written.
    section_next: u64 = 0;
    again_count: u32 = 0;
    fault: ?Fault = .none;
    finding: String = "";
    /// The thread the finding is about.
    finding_by: atomic.Atomic(u64) = .{};
    seconds: Second[SECONDS_MAX] = .{};
    seconds_count: atomic.Atomic(u64) = .{};
    stopped: Slice(*mut Stopped) = .{};
    /// How many places of `stopped` are given out.
    stopped_taken: atomic.Atomic(u64) = .{};
    /// How many threads have told their registers whole.
    stopped_count: atomic.Atomic(u64) = .{};
    asked_count: u64 = 0;
    modules: Slice(*mut Module) = .{};
    modules_count: u64 = 0;
    section: Slice(*mut u8) = .{};
    scratch: arena.Arena;
    /// `.none` while no report is open, or where none could be. 0 is a file like any other, which a program that was
    /// started with its standard input closed gets.
    report: ?u64 = .none;
    path_bytes: u8[PATH_BYTES_MAX] = .{};
    path_count: u64 = 0;
    directory: String = "";
    program: String = "";
    /// The lines about the build and the machine, written at the start, since asking takes files and locks.
    machine: String = "";
    /// Taken out of the report: they name a person or a machine.
    home: String = "";
    user: String = "";
    host: String = "";
    supervisor: ?Supervisor = .none;
    /// Windows ends no process by a timer, so two threads of its own wait there.
    watches: windows.Watches = .{};
    /// Windows' rule that keeps a report to its owner, 0 while there is none.
    security: u64 = 0;
};

/// What `std/context` starts with, before anything else stands. Until `prepare`, a trap prints its line and ends the
/// program.
pub const State.create := fn() -> Result(State, arena.OutOfMemory) {
    return .{ scratch = arena.Arena.create_early(SCRATCH)! };
};

const SCRATCH: arena.Options = .{ name = "crash capture", capacity_bytes = SCRATCH_BYTES };

/// Sets up everything a capture needs and reads what a crash cannot ask for any more. A startup function calls it.
pub const State.prepare := fn(state: *mut State, memory: *mut arena.Arena) -> Result(void, arena.OutOfMemory) {
    state.stopped = memory.push_slice(Stopped, THREADS_MAX)!;
    state.modules = memory.push_slice(Module, MODULES_MAX)!;
    state.section = memory.push_slice(u8, SECTION_BYTES_MAX)!;
    state.scratch.list_uncounted(SCRATCH);
    // Written once, so that its pages are there when nothing can be asked for any more.
    let mark := state.scratch.scope_begin();
    _ = state.scratch.push_slice(u8, SCRATCH_BYTES / 2)!;
    state.scratch.scope_end(mark);

    let mut name := context.environment.executable;
    for part in text.split(name, '/') {
        name = part;
    }
    state.program = name.copy(memory)!;
    state.home = context.environment.variable("HOME").or(context.environment.variable("USERPROFILE").or(""));
    state.user = context.environment.variable("USER").or(context.environment.variable("USERNAME").or(""));
    let host := platform.Host.read(memory)!;
    state.host = host.name;
    state.machine = machine_describe(&host, memory)!;
    state.directory = directory_find(state.program, memory)!;
    state.supervisor = Supervisor.from_environment(memory)!;
    state.is_ready = true;
};

const machine_describe := fn(host: *platform.Host, memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    let target := build.target;
    let lines := f"build\n  mode {build.mode}, for {target.os} {target.arch}\n"
        ++ f"machine\n  system {host.distribution}, {host.kernel}\n"
        ++ f"  processor {host.processor}, {host.processor_count} threads\n"
        ++ f"  memory {megabytes(host.memory_bytes)}, of the graphics card {megabytes(host.graphics_memory_bytes)}\n";
    return lines.copy(memory);
};

const megabytes := fn(bytes: ?u64) -> String {
    return switch bytes {
        case .some(known): { f"{known / 1048576} MiB" };
        case .none: { "unknown" };
    };
};

/// Where reports go, `out/crash/program` when `nya run` says so and the user's data directory otherwise. "" where there
/// is no such place, and then a crash only prints.
const directory_find := fn(program: String, memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    let directory := switch context.environment.variable("NYA_CRASH_DIRECTORY") {
        case .some(named): { named.copy(memory)! };
        case .none: {
            let .value(data) := context.environment.user_directory(.data, program, memory) else {
                return "";
            };
            arena.print(memory, f"{data}/crash")!
        };
    };
    // The report is the user's alone, and so is what it stands in.
    if let .error(failure) := file.Directory.create(directory, .{ is_private = true }) {
        log.warn("crash reports have no directory", .{ directory, failure });
        return "";
    }
    return directory;
};

#program.Startup
const prepare_all := fn() {
    let state := context.crashing;
    if state.prepare(context.allocator) is .error {
        log.warn("there is no memory for crash reports");
        return;
    }
    let prepared := switch build.target.os {
        case .linux, .android: { linux.prepare() };
        case .windows: { windows.prepare(&mut state.security, &mut state.watches) };
        // On `none` and the web a fault reaches `faulted` through what the program or the loader declares.
        case _: { .value() };
    };
    if let .error(failure) := prepared {
        log.warn("hardware faults will leave no report", .{ failure });
    }
    if let .error(failure) := reports_prune() {
        log.warn("old crash reports cannot be removed", .{ failure });
    }
};

/// Removes the oldest reports, so that a program that crashes at every start fills no disk: those nobody allowed to be
/// sent above `REPORTS_MAX`, and those allowed above `APPROVED_MAX`, which a program that never sends would pile up.
const reports_prune := fn() -> Result(void, error.Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let paths := reports(context.temporary)!;
    let mut left: u64 = 0;
    let mut approved: u64 = 0;
    for path in paths {
        if text.ends_with(*path, APPROVED) {
            approved += 1;
        } else {
            left += 1;
        }
    }
    for path in paths {
        let is_approved := text.ends_with(*path, APPROVED);
        let is_over := if is_approved { approved > APPROVED_MAX } else { left > REPORTS_MAX };
        if not is_over {
            continue;
        }
        file.remove(*path)!;
        log.info("an old crash report is removed", .{ path = *path });
        if is_approved {
            approved -= 1;
        } else {
            left -= 1;
        }
    }
};

// From the system's side.

/// The id of the thread whose crash is captured, which is `own` where no other was first.
const State.claim := fn(state: *mut State, own: u64) -> u64 {
    return switch state.crashed.compare_exchange(0, own, .acquire_release) {
        case .value(_): { own };
        case .error(holder): { holder };
    };
};

/// A fault becomes a trap like any other, and `capture` finds here what the trap does not say.
pub const faulted := fn(fault: Fault) -> noreturn {
    let state := context.crashing;
    let own := thread_id();
    // Before the fault is kept, or two threads that fault at once mix theirs.
    if state.claim(own) != own {
        let kind: meta.TrapKind = if fault.is_stack { .stack } else { .fault };
        state.trapped_too(own, kind, error.NOWHERE, fault.name, .some(fault));
        hold();
    }
    if not state.is_capturing {
        state.fault = .some(fault);
    }
    if fault.is_stack {
        meta.trap(.stack, "the stack is full");
    }
    meta.trap(.fault, fault.name);
};

/// What AddressSanitizer found, R-188, R-349. It has the whole story, so it is the message.
pub const sanitizer_told := fn(finding: String) -> noreturn {
    // The sanitizer lets one thread tell at a time, but another may be crashing by itself.
    context.crashing.finding = finding;
    context.crashing.finding_by.store(thread_id(), .release);
    meta.trap(.memory, "AddressSanitizer found an error");
};

/// Keeps a thread's registers and, but for the thread that crashed, holds it for good.
pub const stopped := fn(id: u64, registers: Registers) {
    stopped_keep(id, .some(registers));
    if id != context.crashing.crashed.load(.acquire) {
        hold();
    }
};

pub const stopped_keep := fn(id: u64, registers: ?Registers) {
    let state := context.crashing;
    let index := state.stopped_taken.add(1, .acquire_release);
    if index < state.stopped.count {
        let slot := &mut state.stopped[index];
        slot.id = id;
        slot.registers = registers;
        slot.is_told.store(true, .release);
    }
    // Last, since `threads_stop` waits for it and the report reads the place then.
    _ = state.stopped_count.add(1, .release);
};

/// Keeps what a second thread trapped on, for the report of the first.
const State.trapped_too := fn(
    state: *mut State,
    id: u64,
    kind: meta.TrapKind,
    site: meta.Location,
    words: String,
    fault: ?Fault,
) {
    let index := state.seconds_count.add(1, .acquire_release);
    if index >= SECONDS_MAX {
        return;
    }
    let second := &mut state.seconds[index];
    second.id.store(id, .release);
    second.kind = kind;
    second.site = site;
    second.fault = fault;
    second.words_count = math.min(words.count, second.words_bytes.count);
    for at in 0 .. second.words_count {
        second.words_bytes[at] = words.bytes()[at];
    }
    second.is_told.store(true, .release);
};

const hold := fn() -> noreturn {
    switch build.target.os {
        case .windows: { windows.hold() };
        case _: { linux.hold() };
    }
};

/// The return addresses of a thread that stands still, from its registers. Windows keeps what it needs for that behind
/// a lock a stopped thread may hold, so there it finds none, and `nya crash` reads the raw stack.
const frames_read := fn(registers: *Registers, into: Slice(*mut u64)) -> u64 {
    return switch build.target.os {
        case .linux, .android: { linux.frames_read(registers, into) };
        case _: { 0 };
    };
};

const thread_id := fn() -> u64 {
    return switch build.target.os {
        case .linux, .android: { linux_thread.id() };
        case .windows: { windows_thread.id() };
        case _: { 1 };
    };
};

/// Whether the calling thread is the one that trapped, which no longer waits for anybody: all others stand still.
@trace(false)
pub const is_crashing := fn() -> b8 {
    let crashed := context.crashing.crashed.load(.acquire);
    return crashed != 0 and crashed == thread_id();
};

/// `thread 3 worker, system id 4711`, the id alone for a thread `std/thread` does not know.
const thread_write := fn(id: u64, out: *mut io.Writer) -> Result(void, error.Error) {
    if let .some(records) := thread.records_find() and let .some(record) := records.running(id) {
        out.write(f"thread {record.index} {record.name.view()}, system id {id}")!;
        return;
    }
    // 0 is one that was stopped before it could say who it is.
    out.write(if id == 0 { "a thread that is not known" } else { f"thread with the system id {id}" })!;
};

/// Says on standard error what the end of the program leaves out, as the thread that holds its lock stands still.
pub const left_out := fn(what: String) {
    file_write(ERROR_OUTPUT, "not written, since another thread holds its lock: ");
    file_write(ERROR_OUTPUT, what);
    file_write(ERROR_OUTPUT, "\n");
};

const register_names := fn() -> Slice(*String) {
    return if build.target.os == .windows { windows.REGISTER_NAMES } else { linux.REGISTER_NAMES };
};

/// Makes the thread with this system id, `std/os`'s, crash where it stands, with its own stack in the report. A
/// watchdog does this to a thread that hangs. It returns once the thread was asked; Linux alone can ask.
pub const thread_trap := fn(id: u64) -> Result(void, error.Error) {
    let asked := switch build.target.os {
        case .linux, .android: { linux.thread_trap(id) };
        case _: { windows.thread_trap(id) };
    };
    if let .error(.refused(number)) := asked {
        return .error(error.create(.not_supported, f"thread {id} cannot be made to crash, code {number}"));
    }
};

// The capture.

/// Prints the `trap:` line and writes the report, and fills in `trap.report_path`. The compiler calls it at every trap
/// that no `testing.boundary` takes, R-334, before the program's crash handler, R-121. No wait in it is for a thread,
/// since all others stand still, and whatever does not end all the same is ended by the watchdog.
@trace(false)
pub const capture := fn(trap: *mut meta.Trap) {
    let state := context.crashing;
    let own := thread_id();
    // Nothing from here on may open a span, or have a turn in a simulation.
    let was_inside := context.profiling.is_inside;
    context.profiling.is_inside = true;
    let was_looking := context.thread.is_looking;
    context.thread.is_looking = true;
    if state.claim(own) != own {
        // Another thread is writing the report, and this one's stack is in it.
        state.trapped_too(own, trap.kind, trap.site, trap.message, .none);
        hold();
    }
    if state.is_capturing {
        state.trapped_again(trap);
    }
    state.is_capturing = true;
    let is_replayed := state.is_replayed.load(.acquire);
    if is_replayed {
        // The channel is another program's number here. Without a directory there is no report.
        state.told_to = 0;
        state.directory = "";
        state.supervisor = .none;
    }
    watchdog_set(WATCHDOG_SECONDS);
    if state.told_to != 0 {
        // One write without memory of its own, before anything that may not end. It may cut another thread's line, so
        // it starts one.
        state.kind_tell(trap.kind);
    }
    state.line_prepare(trap);
    state.step = "giving the terminal back";
    // Or everything below is written into a screen that is about to go, and is lost with it.
    terminal.restore();
    // Everything is formatted in memory that was there before the crash.
    with context.temporary = &mut state.scratch {
        if state.is_ready {
            state.threads_read();
        }
        state.is_line_open = not io.is_error_line_ended();
        if is_sound(trap) {
            // What the program printed before the trap stands ahead of it, R-121.
            state.step = "flushing what the program printed";
            io.flush_crashed();
            state.is_line_open = not io.is_error_line_ended();
        }
        state.line_print();
        if state.is_ready {
            state.report_create();
            state.report_fill(trap);
        }
    }
    if let .some(opened) := state.report {
        switch build.target.os {
            case .windows: { windows.file_close(opened); };
            case _: { linux.file_close(opened); };
        }
        // The number may be another file's from now on.
        state.report = .none;
        trap.report_path = path_view(state);
        with context.temporary = &mut state.scratch {
            state.report_tell();
        }
    }
    state.step = "the crash observers and the crash handler";
    state.is_handling.store(true, .release);
    // It stays armed until the program has ended.
    watchdog_set(WATCHDOG_SECONDS);
    // In a replay all that follows is a look still, which prints and reaches nothing else.
    context.thread.is_looking = was_looking or is_replayed;
    if is_sound(trap) {
        context.profiling.is_inside = was_inside;
        unroll for entry in OBSERVERS {
            entry.target(trap);
        }
    }
    if is_replayed {
        default_handler(trap);
    }
};

/// Makes the `trap:` line without memory of its own, so that whoever is left can print it.
const State.line_prepare := fn(state: *mut State, trap: *meta.Trap) {
    let site := trap.site;
    // The last byte stays for the line's end.
    let mut out := io.Writer.over(state.line_bytes[..LINE_BYTES_MAX - 1]);
    _ = text.message_write(&mut out, f"trap: {trap.kind} at {site.file}:{site.line}:{site.column}\n");
    if trap.message.count > 0 {
        _ = text.plain_write(&mut out, trap.message, false, true);
        if let .some(fault) := &state.fault {
            _ = text.message_write(&mut out, f", address 0x{fault.address:x}");
        }
        _ = out.write("\n");
    }
    let count := out.written().count;
    if count == LINE_BYTES_MAX - 1 {
        state.line_bytes[count] = '\n';
    }
    state.line_count.store(math.min(count + 1, LINE_BYTES_MAX), .release);
};

/// Prints the `trap:` line, once whoever calls it: the capture, a trap in the capture, or the watchdog.
const State.line_print := fn(state: *mut State) {
    if state.is_line_told.exchange(true, .acquire_release) {
        return;
    }
    let count := state.line_count.load(.acquire);
    if count == 0 {
        file_write(ERROR_OUTPUT, "trap: one that cannot be told\n");
        return;
    }
    if state.is_line_open {
        file_write(ERROR_OUTPUT, "\n");
    }
    file_write(ERROR_OUTPUT, .{ start = &state.line_bytes[0], count = count - 1 });
};

/// What the watchdog does with a program that hangs in its crash, on whatever thread the system has for it.
@trace(false)
pub const watchdog_ended := fn() -> noreturn {
    let state := context.crashing;
    state.line_print();
    file_write(ERROR_OUTPUT, "the crash did not end by itself, at: ");
    file_write(ERROR_OUTPUT, state.step);
    file_write(ERROR_OUTPUT, "\n");
    if state.path_count > 0 {
        file_write(ERROR_OUTPUT, REPORT_LINE);
        file_write(ERROR_OUTPUT, path_view(state));
        file_write(ERROR_OUTPUT, "\n");
    }
    exit_now(EXIT_TRAPPED);
};

/// Ends the program after so many seconds from now, 0 for never, in place of the few the crash handler has. For one
/// that waits for a person.
pub const watchdog_set := fn(seconds: u32) {
    switch build.target.os {
        case .linux, .android: { linux.watchdog_set(seconds); };
        case .windows: { windows.watchdog_set(&mut context.crashing.watches, seconds); };
        case _: {};
    }
};

/// `reported <path>` to `told_to`, once there is a report.
const State.report_tell := fn(state: *State) {
    if state.told_to != 0 and state.path_count > 0 {
        file_write(state.told_to, f"reported {path_view(state)}\n");
    }
};

/// `trapped <kind>` to `told_to`.
const State.kind_tell := fn(state: *State, kind: meta.TrapKind) {
    let mut room: u8[64] = .{};
    let mut line := io.Writer.over(room[..]);
    for part in .{ "\ntrapped ", meta.type_info(meta.TrapKind).variants[meta.enum_value(kind)].name, "\n" } {
        _ = line.write(part);
    }
    file_write(state.told_to, line.written());
};

/// A trap while the first one is reported: in the capture, in an observer or in the crash handler. What was written
/// stands, the sections that are left follow, and the program ends.
const State.trapped_again := fn(state: *mut State, trap: *meta.Trap) -> noreturn {
    state.again_count += 1;
    if state.again_count > AGAIN_MAX {
        state.line_print();
        exit_now(EXIT_TRAPPED);
    }
    state.line_print();
    let is_handling := state.is_handling.load(.acquire);
    let site := trap.site;
    // Not in the scratch arena, which may be what is full.
    let mut room: u8[1024] = .{};
    let mut out := io.Writer.over(room[..]);
    _ = text.message_write(
        &mut out,
        f"trapped again: {trap.kind} at {site.file}:{site.line}:{site.column}, in {state.step}\n",
    );
    _ = text.plain_write(&mut out, trap.message, false, true);
    state.report_write(out.written());
    state.report_write("\n");
    file_write(ERROR_OUTPUT, out.written());
    file_write(ERROR_OUTPUT, "\n");
    state.scratch.reset();
    with context.temporary = &mut state.scratch {
        if not is_handling {
            state.report_fill(trap);
            // The capture did not come to it.
            state.report_tell();
        }
        if state.path_count > 0 {
            file_write(ERROR_OUTPUT, f"{REPORT_LINE}{path_view(state)}\n");
        }
    }
    finish(if is_handling { EXIT_HANDLER_TRAPPED } else { EXIT_TRAPPED });
};

const path_view := fn(state: *State) -> String {
    return .{ start = &state.path_bytes[0], count = state.path_count };
};

const State.threads_read := fn(state: *mut State) {
    state.step = "stopping the threads";
    if build.target.os == .windows {
        windows.own_registers_read();
        state.asked_count = windows.threads_stop(&state.watches);
    } else if build.target.os == .linux or build.target.os == .android {
        linux.own_registers_read();
        // The own thread is the first that arrived.
        let asked := linux.threads_stop(&state.stopped_count);
        state.asked_count = asked;
    }
};

const State.report_create := fn(state: *mut State) {
    state.step = "creating the report";
    if state.directory.count == 0 {
        return;
    }
    let stamp := context.clock.now().file_name();
    for attempt in 0 .. SAME_SECOND_MAX {
        let suffix := if attempt == 0 { "" } else { f"-{attempt}" };
        let path := f"{state.directory}/{state.program}-{stamp}{suffix}{EXTENSION}";
        if path.count > PATH_BYTES_MAX {
            return;
        }
        let created := switch build.target.os {
            case .windows: { windows.file_create(path, state.security) };
            case _: { linux.file_create(path) };
        };
        if let .some(opened) := created {
            state.report = .some(opened);
            state.path_count = path.count;
            for index in 0 .. path.count {
                state.path_bytes[index] = path.bytes()[index];
            }
            return;
        }
    }
};

/// One part of the report. Each is written out before the next begins, so one that traps loses only itself.
const Section := struct {
    title: String;
    write: fn(state: *mut State, trap: *meta.Trap, out: *mut io.Writer) -> Result(void, error.Error);
};

/// The most wanted first, in case the capture ends early.
const SECTIONS: Slice(*Section) = .{
    .{ title = "", write = head_write },
    .{ title = "stack", write = stack_write },
    .{ title = "other threads that trapped at the same time", write = seconds_write },
    .{ title = "error trace, the newest first", write = errors_write },
    .{ title = "notes", write = notes_write },
    .{ title = "open spans, the innermost first", write = spans_write },
    .{ title = "alive, and metrics", write = alive_write },
    .{ title = "log, the last records of the thread", write = log_write },
    .{ title = "spans that opened or closed last", write = recent_write },
    .{ title = "threads", write = threads_write },
    .{ title = "log, the last records of the other threads", write = log_others_write },
    .{ title = "modules", write = modules_write },
};

const State.report_fill := fn(state: *mut State, trap: *meta.Trap) {
    if state.report is .none {
        return;
    }
    while state.section_next < SECTIONS.count limit iterations SECTIONS.count {
        let section := SECTIONS[state.section_next];
        state.section_next += 1;
        state.step = if section.title.count > 0 { section.title } else { "the trap" };
        let mark := context.temporary.scope_begin();
        let mut out := io.Writer.over(state.section);
        if section.title.count > 0 {
            _ = out.write(f"\n{section.title}\n");
        }
        let is_cut := section.write(state, trap, &mut out) is .error;
        state.scrubbed_write(out.written());
        if is_cut {
            state.report_write("  [cut: this part has no more room]\n");
        }
        context.temporary.scope_end(mark);
    }
    if state.section_next == SECTIONS.count {
        state.section_next += 1;
        state.step = "the stacks";
        state.memory_write();
    }
};

/// Writes text with the user's home, user name and machine name replaced. The home directory goes first, since it holds
/// the user name.
const State.scrubbed_write := fn(state: *State, words: String) {
    let wanted: (String, String)[3] = .{ (state.home, "~"), (state.host, "[host]"), (state.user, "[user]") };
    let bytes := words.bytes();
    let mut start: u64 = 0;
    let mut at: u64 = 0;
    while at < bytes.count limit none {
        let mut name_bytes: u64 = 0;
        for index in 0 .. wanted.count {
            let (name, shown) := wanted[index];
            // One letter would take the report apart and names nobody.
            if name_bytes == 0 and name.count >= 2 and text.starts_with(bytes[at..], name.bytes()) {
                state.report_write(words[start .. at]);
                state.report_write(shown);
                name_bytes = name.count;
            }
        }
        at += math.max(name_bytes, 1);
        if name_bytes > 0 {
            start = at;
        }
    }
    state.report_write(words[start .. bytes.count]);
};

const head_write := fn(state: *mut State, trap: *meta.Trap, out: *mut io.Writer) -> Result(void, error.Error) {
    out.write(f"{state.program} crashed\n")!;
    out.write(
        "Private: behind the line MEMORY are the raw stacks of the program, which may hold passwords, keys and\n",
    )!;
    out.write("other secrets. Only the owner of this file can read it. Do not pass it on as it is.\n")!;
    out.write(f"{context.clock.now()}, {context.clock.elapsed()} after its start\n\n")!;
    out.write(f"trap: {trap.kind} at {trap.site.file}:{trap.site.line}:{trap.site.column}\n")!;
    if trap.message.count > 0 {
        out.write("  ")!;
        text.plain_write(out, trap.message, false, true)!;
        out.write("\n")!;
    }
    if let .some(fault) := &state.fault {
        out.write(f"  {fault.name}, number {fault.number}, code {fault.code}, address 0x{fault.address:x}\n")!;
    }
    if state.finding.count > 0 and state.finding_by.load(.acquire) == state.crashed.load(.relaxed) {
        out.write(f"{state.finding}\n")!;
    }
    out.write(f"  on thread {context.thread.index} {context.thread.name}, system id {thread_id()}\n")!;
    out.write(f"  seed {random.Seed.{ words = context.random.seed }}\n")!;
    if state.supervisor is .some {
        out.write("  supervised, so it may start again\n")!;
    }
    out.write(state.machine)!;
    if let .value(usage) := context.processes.usage(context.environment.process_id) {
        let (resident, most) := (megabytes(.some(usage.resident_bytes)), megabytes(.some(usage.resident_bytes_max)));
        out.write(f"  in use {resident}, at most {most}")!;
        if let .some(count) := usage.thread_count {
            out.write(f", by {count} threads")!;
        }
        out.write("\n")!;
    }
};

const stack_write := fn(state: *mut State, _: *meta.Trap, out: *mut io.Writer) -> Result(void, error.Error) {
    state.stack_frames_write(out, false)!;
};

const State.stack_frames_write := fn(
    state: *mut State,
    out: *mut io.Writer,
    is_named: b8,
) -> Result(void, error.Error) {
    state.modules_find();
    let mut frames: u64[FRAMES_MAX] = .{};
    // A fault's own registers know where it was, which the handler's stack does not say.
    let mut count := if let .some(fault) := &state.fault { frames_read(&fault.registers, frames[..]) } else { 0 };
    if count == 0 {
        count = thread.stack_read(frames[..]);
    }
    if count == 0 {
        out.write("  this system lets no program walk its own stack\n")!;
    }
    for frame in frames[..count] {
        state.frame_write(*frame, out, is_named)!;
    }
};

/// Prints one frame: its place in its module, which `nya crash` turns into `path:line:column function`, R-242, with the
/// values of its locals. A sanitized build can name the function itself, which `is_named` asks for.
const State.frame_write := fn(
    state: *State,
    address: u64,
    out: *mut io.Writer,
    is_named: b8 = false,
) -> Result(void, error.Error) {
    out.write(f"  0x{address:0>16x}")!;
    for module in state.modules[..state.modules_count] {
        if address >= module.start and address < module.end {
            out.write(f" {module.path()}+0x{address - module.start:x}")!;
        }
    }
    if raw.IS_SANITIZED and is_named {
        let mut line: u8[1024] = .{};
        // A return address stands behind its call, which may be the last code of its line.
        raw.frame_describe(math.subtract_saturate(address, 1), line[..]);
        let mut start: u64 = 0;
        // One text for each function inlined there, each ended by a zero byte, and an empty one at the end.
        while start < line.count and line[start] != 0 limit iterations 1024 {
            let mut end := start;
            while end < line.count and line[end] != 0 limit iterations 1024 {
                end += 1;
            }
            out.write(f" {String.{ start = &line[start], count = end - start }}")!;
            start = end + 1;
        }
    }
    out.write("\n")!;
};

const State.modules_find := fn(state: *mut State) {
    if state.modules_count > 0 {
        return;
    }
    let .value(room) := context.temporary.push_slice(u8, MAPS_BYTES) else {
        return;
    };
    state.modules_count = modules_read(state.modules, room);
};

/// The build id of the running program in hexadecimal, empty for a program linked without one.
pub const build_id := fn(memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let modules := context.temporary.push_slice(Module, MODULES_MAX)!;
    let room := context.temporary.push_slice(u8, MAPS_BYTES)!;
    let count := modules_read(modules, room);
    let mut written := text.Buffer.create(memory);
    if count > 0 {
        // The program's own module comes first.
        for byte in modules[0].build_id[..modules[0].build_id_count] {
            written.write(f"{byte:0>2x}")!;
        }
    }
    return written.view();
};

const modules_read := fn(into: Slice(*mut Module), room: Slice(*mut u8)) -> u64 {
    return switch build.target.os {
        case .linux, .android: { linux.modules_read(into, room) };
        case .windows: { windows.modules_read(into, room) };
        case _: { 0 };
    };
};

const errors_write := fn(_: *mut State, _: *meta.Trap, out: *mut io.Writer) -> Result(void, error.Error) {
    let ring := &context.errors;
    if ring.count == 0 {
        return;
    }
    // The newest error whole, with its notes, then what came before by its places alone.
    let newest := ring.entries[(ring.count - 1) % error.SITES_MAX].trace;
    for step in newest {
        out.write(f"  {step.kind} at {step.site.file}:{step.site.line}:{step.site.column} {step.note}\n")!;
    }
    let shown := math.min(math.min(ring.count, error.SITES_MAX), ERRORS_MAX);
    for back in 1 ..= shown {
        let entry := &ring.entries[(ring.count - back) % error.SITES_MAX];
        if entry.trace != newest {
            out.write(f"  before that, {entry.kind} at {entry.site.file}:{entry.site.line}:{entry.site.column}\n")!;
        }
    }
};

const notes_write := fn(_: *mut State, _: *meta.Trap, out: *mut io.Writer) -> Result(void, error.Error) {
    // The invariant a trap left broken, R-135: its line comes from here, no check writes a note for it.
    if let .some(broken) := invariants.broken_find() {
        out.write(f"  invariant: {invariants.failure_text(broken)}\n")!;
    }
    for entry in context.live.notes {
        if entry.text().count > 0 {
            out.write(f"  {entry.name()}: {entry.text()}\n")!;
        }
    }
    if context.live.notes_dropped_count > 0 {
        out.write(f"  NOT KEPT: {context.live.notes_dropped_count} more\n")!;
    }
};

const spans_write := fn(_: *mut State, _: *meta.Trap, out: *mut io.Writer) -> Result(void, error.Error) {
    context.profiler.open_write(out, true)!;
};

const alive_write := fn(_: *mut State, _: *meta.Trap, out: *mut io.Writer) -> Result(void, error.Error) {
    context.live.write(out, .{ is_captured = true })!;
};

const log_write := fn(_: *mut State, _: *meta.Trap, out: *mut io.Writer) -> Result(void, error.Error) {
    let made := context.log.lines_count.load(.acquire);
    out.write(f"  {math.subtract_saturate(made, log.RING_RECORDS)} came before\n")!;
    let mut recent := context.log.recent();
    while let .some(line) := recent.next() limit iterations log.RING_RECORDS {
        out.write(f"  {*line}\n")!;
    }
};

/// Every other thread stands still, so its ring is whole but for a line it was writing, which `recent` leaves out.
const log_others_write := fn(state: *mut State, _: *meta.Trap, out: *mut io.Writer) -> Result(void, error.Error) {
    let .some(records) := thread.records_find() else {
        return;
    };
    for record in records.slots[..records.used_count] {
        let .some(kept) := record.log else {
            continue;
        };
        if not record.is_used or record.system_id == state.crashed.load(.relaxed) or not is_there(record) {
            continue;
        }
        // One of an ended thread of C has its log in a context that is gone, though a new thread may have its id.
        let .some(running) := records.running(record.system_id) else {
            continue;
        };
        if not meta.same(running, record) {
            continue;
        }
        let made := kept.lines_count.load(.acquire);
        let mut recent := kept.recent();
        recent.next_index = math.max(recent.next_index, math.subtract_saturate(made, LOG_OTHER_MAX));
        out.write("  ")!;
        thread_write(record.system_id, out)!;
        out.write(f", {recent.next_index} came before\n")!;
        while let .some(line) := recent.next() limit iterations log.RING_RECORDS {
            out.write(f"    {*line}\n")!;
        }
    }
};

/// Whether the thread's context still stands. One that C started may have ended without a word.
const is_there := fn(record: *thread.Record) -> b8 {
    let is_known := record.is_started;
    return if is_known { not record.is_finished.load(.acquire) } else { thread.system_has(record.system_id) };
};

const seconds_write := fn(state: *mut State, _: *meta.Trap, out: *mut io.Writer) -> Result(void, error.Error) {
    let made := state.seconds_count.load(.acquire);
    for second in state.seconds[..math.min(made, SECONDS_MAX)] {
        out.write("  ")!;
        thread_write(second.id.load(.acquire), out)!;
        if not second.is_told.load(.acquire) {
            out.write(" was stopped before it had told its trap\n")!;
            continue;
        }
        let site := second.site;
        out.write(f": {second.kind} at {site.file}:{site.line}:{site.column}\n    ")!;
        let words: String = .{ start = &second.words_bytes[0], count = second.words_count };
        text.plain_write(out, words, false, true)!;
        out.write("\n")!;
        if let .some(fault) := &second.fault {
            out.write(f"    number {fault.number}, code {fault.code}, address 0x{fault.address:x}\n")!;
            registers_write(&fault.registers, out)!;
            let mut frames: u64[FRAMES_OTHER_MAX] = .{};
            let count := frames_read(&fault.registers, frames[..]);
            for frame in frames[..count] {
                state.frame_write(*frame, out)!;
            }
        }
    }
    if made > SECONDS_MAX {
        out.write(f"  and {made - SECONDS_MAX} more\n")!;
    }
};

const recent_write := fn(_: *mut State, _: *meta.Trap, out: *mut io.Writer) -> Result(void, error.Error) {
    context.profiler.recent_write(out, 64, true)!;
};

const threads_write := fn(state: *mut State, _: *meta.Trap, out: *mut io.Writer) -> Result(void, error.Error) {
    let arrived := math.min(state.stopped_taken.load(.acquire), state.stopped.count);
    let crashed := state.crashed.load(.relaxed);
    // One of them is the thread that crashed.
    let others := math.subtract_saturate(arrived, 1);
    out.write(f"  {state.asked_count} others were asked to stop, {others} of them did and stand here\n")!;
    if let .some(fault) := &state.fault {
        out.write("  registers at the fault\n")!;
        registers_write(&fault.registers, out)!;
    }
    for index in 0 .. arrived {
        let slot := &state.stopped[index];
        if not slot.is_told.load(.acquire) {
            continue;
        }
        out.write("  ")!;
        thread_write(slot.id, out)!;
        out.write("\n")!;
        if slot.id != crashed {
            state.waits_write(slot.id, out)!;
        }
        let .some(registers) := &slot.registers else {
            out.write("    the system does not give its registers\n")!;
            continue;
        };
        registers_write(registers, out)!;
        // The stack of the one that crashed stands above.
        if slot.id != crashed {
            let mut frames: u64[FRAMES_OTHER_MAX] = .{};
            let count := frames_read(registers, frames[..]);
            for frame in frames[..count] {
                state.frame_write(*frame, out)!;
            }
        }
    }
};

/// What a thread waits for, which it told `std/thread` before it slept.
const State.waits_write := fn(_: *State, id: u64, out: *mut io.Writer) -> Result(void, error.Error) {
    let .some(records) := thread.records_find() else {
        return;
    };
    if let .some(record) := records.running(id) and is_there(record) {
        out.write(f"    {record.waits_text(context.temporary)!}\n")!;
    }
};

const registers_write := fn(registers: *Registers, out: *mut io.Writer) -> Result(void, error.Error) {
    let names := register_names();
    for index in 0 .. names.count {
        out.write(if index % 4 == 0 { "   " } else { "" })!;
        out.write(f" {names[index]:>6} {registers.values[index]:0>16x}")!;
        out.write(if index % 4 == 3 or index + 1 == names.count { "\n" } else { "" })!;
    }
};

const modules_write := fn(state: *mut State, _: *meta.Trap, out: *mut io.Writer) -> Result(void, error.Error) {
    for module in state.modules[..state.modules_count] {
        out.write(f"  0x{module.start:x} 0x{module.end:x} ")!;
        for byte in module.build_id[..module.build_id_count] {
            out.write(f"{*byte:0>2x}")!;
        }
        out.write(if module.build_id_count == 0 { "no build id" } else { "" })!;
        out.write(f" {module.path()}\n")!;
    }
};

/// Every stack from its stack pointer on, each behind a line that says whose and where. They are copied as they are:
/// a value marked `#secret` may be in them, which `nya crash` never shows and `reports_send` never sends.
const State.memory_write := fn(state: *mut State) {
    let .some(opened) := state.report else {
        return;
    };
    file_write(opened, f"\n{MEMORY_LINE}");
    let arrived := math.min(state.stopped_taken.load(.acquire), state.stopped.count);
    let crashed := state.crashed.load(.relaxed);
    let mut left := STACKS_BYTES_MAX;
    for index in 0 .. arrived {
        let slot := &state.stopped[index];
        if not slot.is_told.load(.acquire) {
            continue;
        }
        let .some(registers) := &slot.registers else {
            continue;
        };
        let mut from := registers.stack_pointer;
        // What one stack leaves of its share goes to those after it.
        let mut bytes := math.min(STACK_BYTES_MAX, left / (arrived - index));
        if slot.id == crashed {
            bytes = STACK_BYTES_MAX;
            if let .some(fault) := &state.fault {
                from = fault.registers.stack_pointer;
            }
        }
        file_write(opened, f"stack {slot.id} 0x{from:x}\n");
        // It ends where the mapping does, and the line after it says how much there was.
        let written := address_write(opened, from, bytes);
        left = if slot.id == crashed { left } else { left - written };
        file_write(opened, f"\nend {written}\n");
    }
};

const address_write := fn(opened: u64, address: u64, count: u64) -> u64 {
    return switch build.target.os {
        case .windows: { windows.file_write(opened, address, count) };
        case _: { linux.file_write(opened, address, count) };
    };
};

/// A report that cannot be written has nobody to tell but the next line, which is tried all the same.
const file_write := fn(opened: u64, words: String) {
    if words.count > 0 {
        address_write(opened, meta.address(words.bytes().start), words.count);
    }
};

const State.report_write := fn(state: *State, words: String) {
    if let .some(opened) := state.report {
        file_write(opened, words);
    }
};

const ERROR_OUTPUT: u64 = if build.target.os == .windows { windows.ERROR_OUTPUT } else { linux.ERROR_OUTPUT };

/// At once: C's `exit` and Windows' `ExitProcess` run what was registered and take locks for it.
const exit_now := fn(status: u8) -> noreturn {
    switch build.target.os {
        case .linux, .android: { linux.exit_now(status) };
        case .windows: { windows.exit_now(status) };
        case _: { context.processes.exit(status) };
    }
};

/// The end of a program that is crashing, for `process.exit` in its crash handler. On any other thread it waits for
/// that end.
pub const leave := fn(status: u8) -> noreturn {
    if not is_crashing() {
        hold();
    }
    io.flush_crashed();
    finish(status);
};

const finish := fn(status: u8) -> noreturn {
    if let .some(keep) := context.crashing.status_keep {
        keep(status);
    }
    exit_now(status);
};

// The end of the program.

/// The line of standard error that names the report.
const REPORT_LINE := "report: ";

/// The crash handler of a program that marks none, R-121. The capture has printed what the program had and the `trap:`
/// line, so this prints the stack and where the report is; on a sound trap it then writes out what was logged. A
/// supervised program starts again, and any other ends with status 101.
@crash_handler
pub const default_handler := fn(trap: *meta.Trap) -> noreturn {
    let state := context.crashing;
    with context.temporary = &mut state.scratch {
        if state.is_ready {
            let mut out := io.Writer.over(state.section);
            // A stack that does not fit is cut, and stands whole in the report.
            _ = state.stack_frames_write(&mut out, true);
            file_write(ERROR_OUTPUT, out.written());
        }
        if state.path_count > 0 {
            file_write(ERROR_OUTPUT, f"{REPORT_LINE}{path_view(state)}\n");
        }
        if is_sound(trap) {
            log.flush();
        }
        if let .some(supervisor) := &mut state.supervisor {
            supervisor.restart();
        }
    }
    finish(state.status);
};

/// The report's path in what a program that crashed left on standard error, for whoever ran it.
pub const report_path_find := fn(error_text: String) -> ?String {
    let mut found: ?String = .none;
    for line in text.lines(error_text) {
        if let .some(path) := text.strip_prefix(line, REPORT_LINE) {
            found = .some(path);
        }
    }
    return found;
};

// Reports, on a later run.

/// The reports that wait, the oldest first. Each is a path.
pub const reports := fn(memory: *mut arena.Arena) -> Result(Slice(*String), error.Error) {
    let directory := context.crashing.directory;
    let mut paths: String[] = .create(memory);
    if directory.count == 0 {
        return paths.items;
    }
    let listed := file.Directory.open(directory, context.temporary)!;
    for entry in listed.entries() {
        let name := entry!;
        if text.ends_with(name, EXTENSION) {
            // Their names begin alike and go on with the date, so the order of the letters is that of time.
            _ = paths.push(arena.print(memory, f"{directory}/{name}")!)!;
        }
    }
    slice.sort_unstable_by(paths.items, fn(left, right) *left < *right);
    return paths.items;
};

/// The part of a report a person reads, without the stacks behind it: read in chunks up to the line `MEMORY`, so the
/// stacks, which may be most of 64 MiB, are never read or decoded.
pub const report_read := fn(path: String, memory: *mut arena.Arena) -> Result(String, error.Error) {
    let mut opened := file.File.open(path)!;
    defer opened.close();
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let chunk := context.temporary.push_uninitialized(u8, REPORT_CHUNK_BYTES)!;
    let marker := f"\n{MEMORY_LINE}";
    let mut head := list.DynamicArray(u8).create(memory);
    let mut searched: u64 = 0;
    // A capture that was ended early wrote no stacks, and what it did write is all the more wanted. Each turn takes a
    // byte or ends, and `head` is bounded, so the loop ends.
    while head.items.count < REPORT_TEXT_BYTES_MAX limit none {
        let count := opened.read(chunk)!;
        if count == 0 {
            break;
        }
        head.append(chunk[..count])!;
        // The line may begin in the chunk before.
        let from := if searched >= marker.count { searched - (marker.count - 1) } else { 0 };
        let bytes := head.items;
        if let .some(at) := text.find(bytes[from..], marker.bytes()) {
            return text.from_utf8_lossy(bytes[..from + at], memory)!;
        }
        searched = head.items.count;
    }
    return text.from_utf8_lossy(head.items, memory)!;
};

/// Says that the user lets this report be sent, and returns the name it has from now on.
pub const report_approve := fn(path: String, memory: *mut arena.Arena) -> Result(String, error.Error)
requires text.ends_with(path, EXTENSION) and not text.ends_with(path, APPROVED)
{
    let stem := text.strip_suffix(path, EXTENSION).or(path);
    let approved := arena.print(memory, f"{stem}{APPROVED}")!;
    file.rename(path, approved)!;
    return approved;
};

/// Hands every approved report to `send`, its text alone, and removes what was taken. One that is refused stays for the
/// next run. Nothing here knows an address to send to, and nothing is sent that `report_approve` was not called for.
/// Returns how many went.
pub const reports_send := fn(send: fn(report: String) -> Result(void, error.Error)) -> Result(u64, error.Error) {
    let mut memory := arena.Arena.create(.{ name = "crash reports", capacity_bytes = 1073741824 })!;
    defer memory.destroy();
    let mut sent: u64 = 0;
    for path in reports(&mut memory)! {
        if not text.ends_with(path, APPROVED) {
            continue;
        }
        let mark := memory.scope_begin();
        defer memory.scope_end(mark);
        let words := report_read(*path, &mut memory)!;
        if let .error(failure) := send(words) {
            log.warn("a crash report was not taken", .{ path = *path, failure });
            continue;
        }
        file.remove(*path)!;
        sent += 1;
    }
    return sent;
};

// Starting again.

/// Starts a program again after it crashed, in the same process with the same arguments, a few times in a while, then
/// lets the crash end it. A clean exit never starts again. `NYA_SUPERVISE=1` turns it on for any program.
pub const Supervisor := struct {
    restart_state: rate.Restart;
    /// As C wants them, made at the start.
    path: *u8;
    arguments: Slice(*?*u8);
    variables: Slice(*mut ?*u8);
    /// The variable that carries the count into the next start, its digits written over.
    carried: Slice(*mut u8);
};

const SUPERVISE := "NYA_SUPERVISE";
const CARRIED := "NYA_SUPERVISE_STATE";
/// Room for the name, two numbers of twenty digits, the space between them and the zero byte.
const CARRIED_BYTES: u64 = 64;

/// Turns supervision on from the program itself.
pub const supervise := fn(options: rate.RestartOptions = .{}) -> Result(void, arena.OutOfMemory) {
    context.crashing.supervisor = .some(Supervisor.create(options, context.allocator)!);
};

/// `NYA_SUPERVISE_MAX` restarts within `NYA_SUPERVISE_WINDOW_S` seconds, `NYA_SUPERVISE_BASE_MS` before the first and
/// `NYA_SUPERVISE_CAP_MS` at most before any.
const Supervisor.from_environment := fn(memory: *mut arena.Arena) -> Result(?Supervisor, arena.OutOfMemory) {
    if context.environment.variable(SUPERVISE).or("") != "1" {
        return .value(.none);
    }
    let usual: rate.RestartOptions = .{};
    let options: rate.RestartOptions = .{
        restarts_max = number_of("NYA_SUPERVISE_MAX", usual.restarts_max),
        window = time.seconds(number_of("NYA_SUPERVISE_WINDOW_S", 60)),
        backoff = .{
            base = time.milliseconds(math.max(number_of("NYA_SUPERVISE_BASE_MS", 500), 1)),
            cap = time.milliseconds(number_of("NYA_SUPERVISE_CAP_MS", 30000)),
        },
    };
    return .value(.some(Supervisor.create(options, memory)!));
};

const number_of := fn(name: String, usual: u32) -> u32 {
    let .some(written) := context.environment.variable(name) else {
        return usual;
    };
    let .value(number) := u32.parse(written) else {
        log.warn("a number was expected", .{ name, written, taken = usual });
        return usual;
    };
    return number;
};

const Supervisor.create := fn(
    options: rate.RestartOptions,
    memory: *mut arena.Arena,
) -> Result(Supervisor, arena.OutOfMemory) {
    let program := context.environment;
    let arguments := memory.push_slice(?*u8, program.arguments.count + 2)!;
    arguments[0] = .some(terminated(program.program, memory)!);
    for index in 0 .. program.arguments.count {
        arguments[index + 1] = .some(terminated(program.arguments[index], memory)!);
    }
    let variables := memory.push_slice(?*u8, program.variables.count + 2)!;
    let mut used: u64 = 0;
    for variable in program.variables {
        if variable.name != CARRIED {
            variables[used] = .some(terminated(f"{variable.name}={variable.value}", memory)!);
            used += 1;
        }
    }
    let carried := memory.push_slice(u8, CARRIED_BYTES)!;
    variables[used] = .some(carried.start);

    let mut restart_state: rate.Restart = .{ options };
    if let .some((count, start)) := text.cut(program.variable(CARRIED).or(""), ' ') {
        restart_state.restarts = u32.parse(count).or(0);
        restart_state.window_start = time.EPOCH + time.seconds(u32.parse(start).or(0));
    }
    return .{ restart_state, path = terminated(program.executable, memory)!, arguments, variables, carried };
};

const terminated := fn(words: String, memory: *mut arena.Arena) -> Result(*u8, arena.OutOfMemory) {
    let bytes := memory.push_slice(u8, words.count + 1)!;
    for index in 0 .. words.count {
        bytes[index] = words.bytes()[index];
    }
    return bytes.start;
};

/// Returns only when the program is not to start again or the system refuses.
const Supervisor.restart := fn(supervisor: *mut Supervisor) {
    let state := &mut supervisor.restart_state;
    let .some(delay) := state.next(context.clock.now()) else {
        file_write(ERROR_OUTPUT, f"not started again: {state.options.restarts_max} times were not enough\n");
        return;
    };
    let seconds := math.div_floor((state.window_start - time.EPOCH).nanoseconds(), 1000000000);
    let carried := f"{CARRIED}={state.restarts} {seconds}\0".bytes();
    for index in 0 .. math.min(carried.count, CARRIED_BYTES) {
        supervisor.carried[index] = carried[index];
    }
    file_write(ERROR_OUTPUT, f"starting again in {delay}, for the {state.restarts}. time\n");
    watchdog_set(convert.saturate(u32, delay.nanoseconds() / 1000000000 + WATCHDOG_SECONDS));
    context.clock.sleep(delay);
    if build.target.os == .linux or build.target.os == .android {
        // An alarm would end the program that starts now.
        watchdog_set(0);
        linux.execute(supervisor.path, supervisor.arguments, supervisor.variables);
        watchdog_set(WATCHDOG_SECONDS);
    }
    file_write(ERROR_OUTPUT, "the program cannot be started again here\n");
};

// What a program needs before it starts.

/// Fails with what to install when a program is not there: `require_program("ffmpeg", "to export videos")`.
pub const require_program := fn(name: String, why: String) -> Result(void, error.Error) {
    if process.find(name, context.temporary)! is .none {
        return .error(error.create(.program_missing, f"{name} is not installed, and is needed {why}"));
    }
};

/// No recording holds the answer, so in a replay there is none.
pub const library_present := fn(name: String) -> Result(b8, arena.OutOfMemory) {
    if context.crashing.is_replayed.load(.acquire) {
        return .value(false);
    }
    let bytes := terminated(name, context.temporary)!;
    return switch build.target.os {
        case .windows: { windows.library_present(bytes) };
        case _: { linux.library_present(bytes) };
    };
};

/// `require_program` for a shared library, `libvulkan.so.1`, which it loads and lets go.
pub const require_library := fn(name: String, why: String) -> Result(void, error.Error) {
    if not library_present(name)! {
        return .error(error.create(.library_missing, f"{name} is not installed, and is needed {why}"));
    }
};
