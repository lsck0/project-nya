//! How a program starts and ends: the process record behind every `context`, the functions tagged `#program.Startup`
//! and `#program.Shutdown` around `main`, and the exit status, R-206, R-248. No program imports it.
scope start;

const allocation := scope "std/allocation";
const arena := scope "std/arena";
const benchmark := scope "std/bench";
const build := scope "std/build";
const c := scope "std/c";
const clock := scope "std/clock";
const contexts := scope "std/context";
const convert := scope "std/convert";
const cpu := scope "std/cpu";
const crash := scope "std/crash";
const entropy := scope "std/entropy";
const environment := scope "std/environment";
const error := scope "std/error";
const file := scope "std/file";
const hash := scope "std/hash";
const io := scope "std/io";
const iter := scope "std/iter";
const linux := scope "std/os/linux/start";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const net := scope "std/net";
const platform := scope "std/platform";
const process := scope "std/process";
const profile := scope "std/profile";
const random := scope "std/random";
const runner := scope "std/test/run";
const set := scope "std/set";
const slice := scope "std/slice";
const terminal := scope "std/terminal";
const text := scope "std/text";
const thread := scope "std/thread";
const windows := scope "std/os/windows/start";

const ALLOCATOR: arena.Options = .{ name = "program", capacity_bytes = 1 << 36 };

const PATH_BYTES_MAX: u64 = 4096;

/// What a program that could not even start ends with, sysexits' "operating system error".
const STATUS_NO_START: u8 = 71;
/// What an argument that is not UTF-8 ends it with, R-242.
const STATUS_USAGE: u8 = 64;

/// What the contexts of all threads point at. It stands in the program's own arena, whose first push it is, and nothing
/// moves it.
const Process := struct {
    environment: environment.Environment;
    allocator: arena.Arena;
    temporary: arena.Arena;
    logging: log.Program;
    profiler: profile.Profiler;
    defaults: contexts.Defaults;
    crashing: crash.State;
    live: live.Registry;
    allocations: allocation.Ledger;
    allocating: allocation.Table;
    files: file.Table;
    network: net.Network;
    clock: clock.Table;
    entropy: entropy.Table;
    input: terminal.Input;
    output: terminal.Output;
    thread_records: thread.Records;
    threads: thread.Table;
    processes: process.Table;
    platform: platform.Table;
    context: contexts.Context;
};

const StartError := union {
    out_of_memory;
    /// Which argument is no UTF-8, 0 the program's own name.
    not_utf8: u64;
};

/// What C calls. There is no context yet, so nothing here may log, trap or print but `refuse`.
@c_export("main")
const entry := fn(argument_count: c_int, arguments: *?*u8) -> c_int {
    // First of all, since a refusal below is already a write that may find nobody reading.
    if build.target.os == .linux or build.target.os == .android {
        linux.signals_prepare();
    }
    let begun := switch process_make(convert.exact(u64, argument_count), arguments) {
        case .value(made): { made };
        case .error(.out_of_memory): { refuse("the system gives this program no memory", STATUS_NO_START) };
        case .error(.not_utf8(0)): { refuse("the name this program was started under is not UTF-8", STATUS_USAGE) };
        case .error(.not_utf8(index)): { refuse_argument(index) };
    };
    return c.callback(run, &begun.context)(begun);
};

const refuse := fn(reason: String, status: u8) -> noreturn {
    let mut output := terminal.system_output();
    _ = output.write(.error_output, reason.bytes());
    _ = output.write(.error_output, "\n".bytes());
    let mut processes := process.system();
    processes.exit(status);
};

/// `argument 3 is not UTF-8`, counted from 1 as a shell does. The digits are written by hand, since a text with a hole
/// needs a context.
const refuse_argument := fn(index: u64) -> noreturn {
    let mut line: u8[64] = .{};
    let mut count: u64 = 0;
    for byte in "argument ".bytes() {
        line[count] = *byte;
        count += 1;
    }
    let mut scale: u64 = 1;
    while index / scale >= 10 limit iterations 20 {
        scale *= 10;
    }
    while scale > 0 limit iterations 20 {
        line[count] = '0' + convert.exact(u8, index / scale % 10);
        count += 1;
        scale /= 10;
    }
    for byte in " is not UTF-8".bytes() {
        line[count] = *byte;
        count += 1;
    }
    let .value(told) := text.from_utf8(line[..count]) else {
        refuse("an argument is not UTF-8", STATUS_USAGE);
    };
    refuse(told, STATUS_USAGE);
};

const process_make := fn(argument_count: u64, arguments: *?*u8) -> Result(*mut Process, StartError) {
    let mut early := arena.Arena.create_early(ALLOCATOR)!;
    let made := early.push_uninitialized(Process, 1)!.start;
    made.allocator = early;
    let memory := &mut made.allocator;
    made.temporary = arena.Arena.create_early(contexts.TEMPORARY)!;
    made.environment = environment_read(memory, argument_count, arguments)!;
    made.crashing = crash.State.create()!;
    made.live = live.Registry.create(memory, live.OBJECTS_MAX)!;
    made.allocations = .{};
    made.allocating = .{};
    made.files = file.system();
    made.network = .{};
    made.clock = clock.system();
    made.entropy = entropy.system();
    made.input = terminal.system_input();
    made.output = terminal.system_output();
    made.thread_records = thread.Records.create(memory, thread.THREADS_MAX)!;
    made.thread_records.slot_open();
    made.threads = thread.system(&mut made.thread_records);
    made.processes = process.system();
    made.platform = platform.system();
    made.defaults = .{ logger = &mut made.logging.console.own_logger, profiler = &mut made.profiler };
    made.context = .{
        environment = &made.environment,
        allocator = memory,
        temporary = &mut made.temporary,
        // `process_open` fills the places of these two before anything reads them.
        logger = made.defaults.logger,
        profiler = made.defaults.profiler,
        defaults = &mut made.defaults,
        // It does not stand yet, and what runs until then opens spans, too.
        profiling = .{ is_inside = true },
        live = &mut made.live,
        allocations = &made.allocations,
        crashing = &mut made.crashing,
        random = random.create(.{ seed = 0 }),
        // `process_open` draws it. A map made before files its entries anew when it next grows.
        hash_key = hash.KEY_FIXED,
        files = &mut made.files,
        network = &mut made.network,
        clock = &mut made.clock,
        entropy = &mut made.entropy,
        input = &mut made.input,
        output = &mut made.output,
        threads = &mut made.threads,
        processes = &mut made.processes,
        platform = &mut made.platform,
        allocating = &mut made.allocating,
    };
    return .value(made);
};

const environment_read := fn(
    memory: *mut arena.Arena,
    argument_count: u64,
    arguments: *?*u8,
) -> Result(environment.Environment, StartError) {
    let given := switch build.target.os {
        case .windows: { windows.arguments(memory)! };
        case _: { arguments_read(memory, argument_count, arguments)! };
    };
    let mut path: u8[PATH_BYTES_MAX] = .{};
    let executable := path_copy(
        memory,
        &path,
        if build.target.os == .windows {
            windows.executable(&mut path)
        } else {
            linux.executable(&mut path)
        },
    )!;
    let working_directory := path_copy(
        memory,
        &path,
        if build.target.os == .windows {
            windows.working_directory(&mut path)
        } else {
            linux.working_directory(&mut path)
        },
    )!;
    let mut features: cpu.Feature[meta.values(cpu.Feature).count] = .{};
    let features_count := cpu.features_read(features[..]);
    let called := if given.count > 0 { given[0] } else { "" };
    let variables: environment.VariablesRead = switch build.target.os {
        // Half a pair of UTF-16 becomes U+FFFD there, so none is lost.
        case .windows: { .{ kept = windows.variables(memory)!, lost = .{} } };
        case _: { environment.variables_read(memory, linux.variables())! };
    };
    return .value(
        .{
            program = called,
            arguments = if given.count > 0 { given[1..] } else { .{} },
            variables = variables.kept,
            variables_lost = variables.lost,
            // Some systems do not say, and then the name it was started under is all there is.
            executable = if executable.count > 0 { executable } else { called },
            working_directory,
            process_id = if build.target.os == .windows { windows.process_id() } else { linux.process_id() },
            // Windows has no such number: `.none` there. Read once: `is_owned` of `std/file` is against this user, so a
            // program that changes its user afterwards sets `user_id` again.
            user_id = if build.target.os == .windows { .none } else { .some(linux.user_id()) },
            platform = .{
                os = build.target.os,
                arch = build.target.arch,
                features = memory.copy(features[..features_count])!,
                page_size = if build.target.os == .windows { windows.page_bytes() } else { linux.page_bytes() },
                processor_count = if build.target.os == .windows {
                    windows.processor_count()
                } else {
                    linux.processor_count()
                },
            },
        },
    );
};

const arguments_read := fn(memory: *mut arena.Arena, count: u64, given: *?*u8) -> Result(Slice(*String), StartError) {
    let read := memory.push_uninitialized(String, count)!;
    for index in 0 .. count {
        let .some(argument) := *meta.element(given, index) else {
            return .value(read[..index]);
        };
        let .value(whole) := text.from_c(argument) else {
            return .error(.not_utf8(index));
        };
        read[index] = whole.copy(memory)!;
    }
    return .value(read);
};

const path_copy := fn(
    memory: *mut arena.Arena,
    path: *u8[PATH_BYTES_MAX],
    count: u64,
) -> Result(String, arena.OutOfMemory) {
    // A path that is no UTF-8 cannot be a `String`, so nothing is known of it.
    return text.from_utf8(path[..count]).or("").copy(memory);
};

/// The program with its context standing. It returns the exit status to C.
@c_export("nya_run")
const run := fn(begun: *mut Process) -> c_int {
    process_open(begun);
    root(build.mode);
};

const process_open := fn(begun: *mut Process) {
    begun.allocator.list(ALLOCATOR);
    begun.temporary.list(contexts.TEMPORARY);
    // Each push asks for the thread's id. A child that C code forks keeps the record, and so stays the thread that may push
    // into `temporary`, though the system gives it another id.
    thread.record_ready();
    let .value(profiler) := profile.Profiler.create(&mut begun.allocator, .{ source = .processor }) else {
        refuse("there is no memory for the profiler", STATUS_NO_START);
    };
    begun.profiler = profiler;
    context.profiling = .{};
    context.logger = begun.logging.open();
    context.defaults.logger = context.logger;
    // A test or a simulation states its seed instead. On a system without randomness every run would have one seed, and
    // so give the same ids, and no key could be made at all.
    switch random.create_from_entropy() {
        case .value(seeded): { context.random = seeded; };
        case .error(_): { refuse("the system gives no randomness", STATUS_NO_START); };
    }
    let mut drawn: u64[2] = .{};
    switch context.entropy.fill(meta.bytes_mut(&mut drawn)) {
        case .value(_): { context.hash_key = (drawn[0], drawn[1]); };
        case .error(failure): {
            context.hash_key = hash_key_guess();
            log.warn("the keys of maps are hashed under a key that may be guessed", .{ failure });
        };
    }
    // Never the value, which may be a secret, as may an entry without a name.
    for name in begun.environment.variables_lost {
        if name.count > 0 {
            log.warn("a variable is not UTF-8, so this program and its children lack it", .{ name = *name });
        } else {
            log.warn("an entry of the environment is not UTF-8 and has no name, so it is left out");
        }
    }
};

/// From what differs between two runs, for a system without entropy: harder to guess than a constant, and no more.
const hash_key_guess := fn() -> (u64, u64) {
    let started := context.clock.now();
    let running := context.clock.monotonic();
    let mut hasher := hash.Hasher.create_keyed(hash.KEY_FIXED);
    hasher.write(meta.bytes(&started));
    hasher.write(meta.bytes(&running));
    hasher.write_word(context.environment.process_id);
    let first := hasher.finish();
    hasher.write_word(first);
    return (first, hasher.finish());
};

/// What the build runs: the program, its tests or its benchmarks. It never returns, so that nothing runs after the last
/// shutdown function.
@lang(.root)
const root := fn(mode: build.Mode) -> noreturn {
    startup();
    context.live.opened_before_main = context.live.opened_count;
    let status := switch mode {
        case .test, .fuzz, .coverage: { status_of(runner.main()) };
        case .bench: { status_of(benchmark.main()) };
        case _: { main_run(PROGRAM) };
    };
    leave(status);
};

const PROGRAM := program_find();

const program_find := fn() -> meta.Declaration {
    for declaration in meta.root().declarations {
        if declaration.name == "main" {
            return declaration;
        }
    }
    meta.fail_at_value(meta.root().path, "the file that starts the program has no `main`");
};

/// Runs a program's `main` and gives the status it ends with, after printing the error it returned.
pub const main_run := fn($program: meta.Declaration) -> u8 {
    return status_of(program());
};

const status_of := fn(_: void) -> u8 {
    return lost_or(0);
};

const status_of := fn(answer: Result(void, $E)) -> u8 {
    let told := fn[answer]() -> Result(void, error.Error) { answer!; };
    return if let .error(failure) := told() { failed(&failure) } else { lost_or(0) };
};

const status_of := fn(answer: Result(process.Exit, $E)) -> u8 {
    let told := fn[answer]() -> Result(process.Exit, error.Error) { answer! };
    return switch told() {
        case .value(status): { lost_or(u8.(status)) };
        case .error(failure): { failed(&failure) };
    };
};

const failed := fn(failure: *error.Error) -> u8 {
    _ = io.flush();
    let is_asked := context.environment.variable("NYA_TRACE").or("") == "1";
    error.print(failure, build.mode != .release or is_asked);
    return failure.exit_code;
};

/// `status`, unless the program says it went well and something it printed was lost.
const lost_or := fn(status: u8) -> u8 {
    _ = io.flush();
    return if status == 0 { io.exit_code() } else { status };
};

/// Says on standard error why standard output is not whole. That its reader is gone is no news to anybody.
const loss_tell := fn() {
    if let .some(lost) := io.loss(.output) and lost.exit_code != io.BrokenPipe.exit_code {
        io.eprintln(f"error: standard output: {lost.reason}, code {lost.code}, {lost.bytes} bytes lost");
        _ = io.flush();
    }
};

/// The orderly end, of a `main` that returned and of `process.exit`. A status of 0 becomes another one when something
/// that was printed is lost, a print of the shutdown functions too.
pub const leave := fn(status: u8) -> noreturn {
    let state := context.crashing;
    if state.crashed.load(.acquire) != 0 {
        crash.leave(status);
    }
    // One that ends while it ends does so at once.
    if not state.is_ending.exchange(true, .acquire_release) {
        shutdown();
    }
    let last := lost_or(status);
    loss_tell();
    // After the last print, which it holds until here. A write that fails in it no longer changes the status.
    terminal.restore();
    context.processes.exit(last);
};

// The order of what runs around `main`.

const startup := fn() {
    unroll for module in MODULES {
        unroll for hook in meta.tagged(program.Startup) {
            if hook.target.span.file == module {
                hook.target();
            }
        }
    }
};

/// What startup began, in the reverse order.
const shutdown := fn() {
    // First, since a thread that still runs may use what the functions below end.
    thread.leaks_report();
    unroll for module in MODULES |> iter.reverse() {
        unroll for hook in meta.tagged(program.Shutdown) |> iter.reverse() {
            if hook.target.span.file == *module {
                hook.target();
            }
        }
    }
    if build.mode == .debug or build.mode == .test {
        _ = context.live.leaks_print(context.live.opened_before_main);
        context.allocations.leaks_print();
    }
};

/// The files of the program, each after those it imports, and otherwise by their paths.
const MODULES := modules_order();

const modules_order := fn() -> Slice(*String) {
    let mut found := list.DynamicArray(String).create(meta.arena());
    let mut seen: set.Set(String) = .create(meta.arena());
    module_visit(meta.root(), &mut found, &mut seen).or({});
    return found.items;
};

const module_visit := fn(
    module: meta.Scope,
    found: *mut list.DynamicArray(String),
    seen: *mut set.Set(String),
) -> Result(void, arena.OutOfMemory)
limit depth 1024
{
    // Two modules may import each other, and then the one reached first runs last.
    let is_first_visit := seen.insert(module.path)!;
    if not is_first_visit {
        return;
    }
    let imports := (meta.imports(module) |> iter.map(fn(edge) edge.target) |> iter.collect(meta.arena()))!;
    slice.sort_by(imports, fn(left, right) left.path < right.path);
    for imported in imports {
        module_visit(*imported, found, seen)!;
    }
    found.push(module.name_span.file)!;
};
