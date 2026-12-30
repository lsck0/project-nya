//! Child programs that are functions of this one, behind `context.processes`. A program does its work at its start, on
//! the same simulated disk and network, and its end is seen after the time it is given to take. A signal ends one that
//! has not ended, but what it did stays done.
//!
//! So parent and child never work at the same time: a pipe that is full while both wait, a signal that comes during the
//! child's work and a race of the two are not simulated, R-321. Two programs that do work side by side are two hosts, or
//! two threads. A trap on a second thread of a child ends the whole run, with the child's id told. A child runs on the
//! thread that started it, so it goes when that does.
//!
//! ```nya
//! let mut simulated := sim.platform(.{ programs = .{ .{ name = "git", main = git_answers } } });
//! ```
scope process;

const arena := scope "std/arena";
const code := scope "std/os/linux/code";
const convert := scope "std/convert";
const environment := scope "std/environment";
const faults := scope "std/sim/fault";
const math := scope "std/math";
const meta := scope "std/meta";
const paths := scope "std/path";
const processes := scope "std/process";
const log := scope "std/log";
const property := scope "std/test/property";
const schedule := scope "std/sim/schedule";
const terminal := scope "std/sim/terminal";
const time := scope "std/time";
const worlds := scope "std/sim/world";

/// The exit code of a program that trapped, R-121.
const EXIT_TRAPPED: u8 = 101;

/// Added to a signal's number, as a shell has it.
const EXIT_SIGNALLED: u8 = 128;

pub const PROCESS_ID: u32 = 1;

pub const Program := struct {
    /// What it is started as, a name or a whole path.
    name: String;
    /// Its body, whose `context` holds its own arguments, input and output. What it returns is its exit code.
    main: fn() -> u8;
    /// How long it seems to run.
    duration: time.Duration = time.milliseconds(1);
};

pub const Child := struct {
    id: u32;
    name: String;
    started_at: u64;
    ends_at: u64;
    exit_code: u8 = 0;
    /// The child program that started it, 0 for the host's own.
    outer: u32;
    /// It called `process.exit`.
    has_left: b8 = false;
    /// What ended it, where that was a trap of its own.
    trapped: ?schedule.Trapped = .none;
    /// The thread its body runs on.
    runner: *mut schedule.Simulated;
    /// Its output, where it is captured.
    terminal: ?terminal.Terminal = .none;
    /// What it wrote to its channel, `.none` without one.
    messages: ?u8[] = .none;
    has_taken_channel: b8 = false;
    /// Somebody waited for its end, so its id is free.
    is_reaped: b8 = false;
};

pub const Processes := struct {
    world: *mut worlds.World;
    programs: Slice(*Program);
    /// Every child ever started, by its id less `PROCESS_ID` and one: reaped ones stay, as their ids are positions.
    children: Child[];
    /// The ids of the children that may not be reaped, in the order they started, so no walk visits the reaped.
    live: u32[];
    /// The name this program goes by.
    name: String;
};

pub const create := fn(world: *mut worlds.World, programs: Slice(*Program), name: String) -> *mut Processes {
    let memory := &mut world.memory;
    let simulated := worlds.kept(memory.push_uninitialized(Processes, 1)).start;
    *simulated = .{
        world,
        programs = worlds.kept(memory.copy(programs)),
        children = .create(memory),
        live = .create(memory),
        name = worlds.kept(name.copy(memory)),
    };
    return simulated;
};

const Processes.find := fn(simulated: *Processes, name: String) -> ?*Program {
    for program in simulated.programs {
        if program.name == name or paths.name(name) == program.name {
            return .some(program);
        }
    }
    return .none;
};

const Processes.child := fn(simulated: *mut Processes, id: u32) -> ?*mut Child {
    // The ids go up from this program's.
    if id <= PROCESS_ID or u64.(id - PROCESS_ID) > simulated.children.items.count {
        return .none;
    }
    let child := &mut simulated.children[id - PROCESS_ID - 1];
    return if child.is_reaped { .none } else { .some(child) };
};

/// Nothing that was started here is left.
pub const Processes.program_end := fn(simulated: *mut Processes) {
    for id in simulated.live.items {
        simulated.children[*id - PROCESS_ID - 1].is_reaped = true;
    }
    simulated.live.clear();
};

/// Takes the children that were reaped since out of `live`.
const Processes.live_compact := fn(simulated: *mut Processes) {
    let children := simulated.children.items;
    simulated.live.retain(fn[children](id) not children[*id - PROCESS_ID - 1].is_reaped);
};

const Processes.child_of := fn(
    simulated: *mut Processes,
    process: *processes.Process,
) -> Result(*mut Child, processes.Error) {
    return simulated.child(process.id).or_error(failed(process.program, .wait, code.NO_CHILD));
};

const failed := fn(process: String, operation: processes.Operation, number: s32) -> processes.Error {
    return .failed(.{ process, operation, code = number });
};

const Processes.cross := fn(
    simulated: *mut Processes,
    crossed: faults.Operation,
    process: String,
    operation: processes.Operation,
) -> Result(void, processes.Error) {
    return switch simulated.world.cross(crossed, process) {
        case .some(.start_fails): { .error(failed(process, operation, code.WOULD_BLOCK)) };
        case .some(.read_fails): { .error(failed(process, operation, code.INPUT_OUTPUT)) };
        case .some(.signal_fails), .some(.list_fails): { .error(failed(process, operation, code.DENIED)) };
        case _: { .value(.{}) };
    };
};

pub const table_of := fn(simulated: *mut Processes) -> processes.Table {
    return .{
        start = process_start,
        wait = process_wait,
        wait_ready = process_wait_ready,
        abandon = process_abandon,
        signal = process_signal,
        list = process_list,
        name = process_name,
        usage = process_usage,
        resident_max_reset = process_resident_max_reset,
        children_resident_bytes_max = process_children_resident_bytes_max,
        maps = process_maps,
        descriptors = process_descriptors,
        gpu_usage = process_gpu_usage,
        exit = process_exit,
        channel_take = process_channel_take,
        channel_write = process_channel_write,
        channel_close = process_channel_close,
        state = .some(meta.any(simulated)),
    };
};

const processes_of := fn(table: *mut processes.Table) -> *mut Processes {
    return worlds.state_of(Processes, table.state);
};

const process_start := fn(
    table: *mut processes.Table,
    arguments: Slice(*String),
    options: processes.StartOptions,
) -> Result(processes.Process, processes.Error) {
    let simulated := processes_of(table);
    let world := simulated.world;
    let name := arguments[0];
    simulated.cross(.process_start, name, .start)!;
    let .some(program) := simulated.find(name) else {
        return .error(.not_found(.{ program = name }));
    };

    let is_captured := options.streams == .captured;
    let mut own := world.quietly(
        fn[world, options]() terminal.create(
            .{ memory = .some(&mut world.memory), input = options.input },
            .some(world),
        ),
    );
    let (id, variables) := world.quietly(
        fn[simulated, world, program, options, own, is_captured]() {
            let id := PROCESS_ID + 1 + convert.exact(u32, simulated.children.items.count);
            let started_at := world.time.elapsed;
            let duration := convert.saturate(u64, program.duration.nanoseconds());
            worlds.kept(
                simulated.children.push(
                    .{
                        id,
                        name = program.name,
                        outer = context.simulated.program,
                        runner = world.schedule.running(),
                        started_at,
                        ends_at = math.add_saturate(started_at, duration),
                        terminal = if is_captured { .some(own) } else { .none },
                        messages = if is_captured and options.has_channel {
                            .some(.create(&mut world.memory))
                        } else {
                            .none
                        },
                    },
                ),
            );
            worlds.kept(simulated.live.push(id));
            // Room for every variable that stays and every one that is given, so the pushes below grow nothing.
            let mut variables: environment.Variable[] = .create(&mut world.memory);
            worlds.kept(variables.reserve(context.environment.variables.count + options.environment.count));
            for variable in context.environment.variables {
                if environment.variable_find(options.environment, variable.name) is .none {
                    worlds.kept(variables.push(*variable));
                }
            }
            worlds.kept(variables.append(options.environment));
            return (id, variables.items);
        },
    );

    let seen: environment.Environment = .{
        program = name,
        arguments = arguments[1..],
        variables,
        executable = name,
        working_directory = options.directory.or(context.environment.working_directory),
        process_id = id,
        platform = context.environment.platform,
    };
    let directory: ?String = if options.directory is .some(
        _,
    ) { options.directory } else { context.simulated.directory };
    let exit_code := with context.environment = &seen {
        with context.simulated = .{ host = context.simulated.host, program = id, directory } {
            if options.streams == .inherited {
                program.run(simulated, id)
            } else {
                with context.input = &mut own.input {
                    with context.output = &mut own.output { program.run(simulated, id) }
                }
            }
        }
    };
    simulated.children[id - PROCESS_ID - 1].exit_code = exit_code;

    let mut process: processes.Process = .{ program = name, id, is_group = options.is_group };
    if is_captured {
        let memory := options.memory.or(context.allocator);
        let .value(room) := memory.push_uninitialized(processes.Capture, 1) else {
            return .error(failed(name, .start, code.NO_MEMORY));
        };
        room[0] = .{
            input = .{},
            writer = .none,
            readers = .{ .none, .none, .none },
            contents = .{ .create(memory), .create(memory), .create(memory) },
        };
        process.capture = .some(&mut room[0]);
    }
    return process;
};

/// Whether a program around the child, on the same thread, has left. That thread then ends up to there.
const Processes.has_outer_left := fn(simulated: *Processes, child: *Child) -> b8 {
    let mut id := child.outer;
    while id > PROCESS_ID limit none {
        let outer := &simulated.children[id - PROCESS_ID - 1];
        if outer.has_left and meta.same(outer.runner, child.runner) {
            return true;
        }
        id = outer.outer;
    }
    return false;
};

/// The exit code of the body, of its `process.exit` or of its trap.
const Program.run := fn(program: *Program, simulated: *mut Processes, id: u32) -> u8 {
    let world := simulated.world;
    let host := context.simulated.host;
    let up_at := world.up_at(host);
    let mut returned: u8 = EXIT_TRAPPED;
    let trapped := property.bounded(fn[program, mut returned]() { returned = program.main(); });
    let own := world.schedule.running();
    let child := &mut simulated.children[id - PROCESS_ID - 1];
    // Its threads go with this one, whatever ended it: one that ran on would end what this one does next.
    world.schedule.threads_end(.{ host = .some(host), program = .some(id) });
    // The child may have left on another thread, and its host be gone before this one had a turn again.
    let is_host_gone := world.up_at(host) != up_at or own.left_with is .some(_);
    let is_child_alone := child.has_left and not simulated.has_outer_left(child);
    if own.is_ending and (world.schedule.is_leaving() or is_host_gone or not is_child_alone) {
        // The run, the host or a program around this one ended within the child, which is theirs to catch.
        world.schedule.leave();
    }
    own.is_ending = false;
    if child.has_left {
        return child.exit_code;
    }
    let .some(trap) := trapped else {
        return returned;
    };
    let told := schedule.trapped_from(world, &trap, own.name);
    child.trapped = .some(told);
    if let .some(written) := &mut child.terminal {
        written.state.keep(.error_output, f"{told.kind}: {told.message}\n".bytes());
    }
    let name := child.name;
    world.telling(
        fn[told, name, id]() {
            log.error(
                "a simulated child program trapped",
                .{
                    program = name,
                    id,
                    kind = told.kind,
                    message = told.message,
                    thread = told.thread,
                    site = told.site,
                    stack = told.stack,
                },
            );
        },
    );
    return EXIT_TRAPPED;
};

/// Ends the child program the calling thread belongs to, or the program of its host, all its threads included.
const process_exit := fn(table: *mut processes.Table, exit_code: u8) -> noreturn {
    let simulated := processes_of(table);
    if let .some(child) := simulated.child(context.simulated.program) {
        child.exit_code = exit_code;
        child.has_left = true;
        child.runner.is_ending = true;
        child.runner.state = .ready;
        simulated.world.schedule.pick_forget();
        simulated.world.schedule.leave();
    }
    simulated.world.program_exit(context.simulated.host, exit_code);
    simulated.world.schedule.leave();
};

const process_channel_take := fn(table: *mut processes.Table) -> Result(?s64, processes.Error) {
    let simulated := processes_of(table);
    let .some(child) := simulated.child(context.simulated.program) else {
        return .value(.none);
    };
    if child.messages is .none or child.has_taken_channel {
        return .value(.none);
    }
    child.has_taken_channel = true;
    return .value(.some(child.id));
};

const process_channel_write := fn(
    table: *mut processes.Table,
    handle: s64,
    bytes: Slice(*u8),
) -> Result(void, code.Refused) {
    let simulated := processes_of(table);
    let .some(child) := simulated.child(convert.exact(u32, handle)) else {
        // Whoever would read it has given the program up.
        return .error(.refused(code.BROKEN_PIPE));
    };
    if let .some(messages) := &mut child.messages {
        simulated.world.quietly(fn[messages, bytes]() { worlds.kept(messages.append(bytes)); });
    }
};

/// What was written stays for the parent to read.
const process_channel_close := fn(_: *mut processes.Table, _: s64) {};

const process_wait := fn(
    table: *mut processes.Table,
    process: *mut processes.Process,
    timeout: ?time.Duration,
) -> Result(?processes.End, processes.Error) {
    let simulated := processes_of(table);
    let world := simulated.world;
    simulated.cross(.process_wait, process.program, .wait)!;
    let end := deadline(world, timeout);
    loop limit none {
        let child := simulated.child_of(process)!;
        if child.ends_at <= world.time.elapsed {
            return .value(.some(child.reap(process, world)!));
        }
        if world.time.elapsed >= end {
            return .value(.none);
        }
        _ = world.schedule.block(meta.address(simulated), .some(math.min(end, child.ends_at)));
    }
};

/// The moment `timeout` is over.
const deadline := fn(world: *worlds.World, timeout: ?time.Duration) -> u64 {
    return if let .some(duration) := timeout {
        math.add_saturate(world.time.elapsed, convert.saturate(u64, duration.nanoseconds()))
    } else {
        u64.maximum
    };
};

const Child.reap := fn(
    child: *mut Child,
    process: *mut processes.Process,
    world: *worlds.World,
) -> Result(processes.End, processes.Error) {
    if let (.some(capture), .some(written)) := (process.capture, &child.terminal) {
        for (kept, index) in .{ written.state.output.items, written.state.error_output.items } {
            if capture.contents[index].append(kept) is .error(_) {
                return .error(failed(process.program, .read, code.NO_MEMORY));
            }
        }
        if let .some(messages) := &child.messages and capture.contents[2].append(messages.items) is .error(_) {
            return .error(failed(process.program, .read, code.NO_MEMORY));
        }
    }
    child.is_reaped = true;
    let ran := math.min(child.ends_at, world.time.elapsed) - child.started_at;
    return .{
        exit_code = child.exit_code,
        processor = time.nanoseconds(convert.saturate(s64, ran)),
        resident_bytes_max = 0,
    };
};

const process_wait_ready := fn(
    table: *mut processes.Table,
    waited: Slice(**processes.Process),
    timeout: ?time.Duration,
) -> Result(void, processes.Error) {
    let simulated := processes_of(table);
    let world := simulated.world;
    simulated.cross(.process_wait, "processes", .wait)!;
    let end := deadline(world, timeout);
    loop limit none {
        let mut first: ?u64 = .none;
        for process in waited {
            if process.end is .none and let .some(child) := simulated.child(process.id) {
                first = .some(math.min(first.or(child.ends_at), child.ends_at));
            }
        }
        let .some(ends_at) := first else {
            return;
        };
        if ends_at <= world.time.elapsed or world.time.elapsed >= end {
            return;
        }
        _ = world.schedule.block(meta.address(simulated), .some(math.min(end, ends_at)));
    }
};

/// Ends a child that has not ended with what a shell makes of the signal.
const Child.strike := fn(child: *mut Child, signal: processes.Signal, world: *worlds.World) {
    if child.ends_at <= world.time.elapsed {
        return;
    }
    child.ends_at = world.time.elapsed;
    let number: u8 = switch signal {
        case .interrupt: { 2 };
        case .kill: { 9 };
        case .terminate: { 15 };
    };
    child.exit_code = EXIT_SIGNALLED + number;
};

const process_abandon := fn(
    table: *mut processes.Table,
    process: *mut processes.Process,
) -> Result(processes.End, processes.Error) {
    let simulated := processes_of(table);
    simulated.world.schedule.step();
    let child := simulated.child_of(process)!;
    child.strike(.kill, simulated.world);
    // Nothing more of its output is read.
    child.terminal = .none;
    child.messages = .none;
    return child.reap(process, simulated.world);
};

const process_signal := fn(
    table: *mut processes.Table,
    process: *mut processes.Process,
    signal: processes.Signal,
) -> Result(void, processes.Error) {
    let simulated := processes_of(table);
    simulated.cross(.process_signal, process.program, .signal)!;
    simulated.child_of(process)!.strike(signal, simulated.world);
    simulated.world.schedule.wake(meta.address(simulated), u32.maximum);
};

const process_list := fn(
    table: *mut processes.Table,
    memory: *mut arena.Arena,
) -> Result(Slice(*u32), processes.Error) {
    let simulated := processes_of(table);
    simulated.cross(.process_read, "processes", .list)!;
    let mut ids: u32[] = .create(memory);
    let mut is_kept := ids.push(PROCESS_ID) is .value(_);
    simulated.live_compact();
    for id in simulated.live.items {
        is_kept = is_kept and ids.push(*id) is .value(_);
    }
    return if is_kept { .value(ids.items) } else { .error(failed("processes", .list, code.NO_MEMORY)) };
};

const process_name := fn(
    table: *mut processes.Table,
    id: u32,
    memory: *mut arena.Arena,
) -> Result(String, processes.Error) {
    let simulated := processes_of(table);
    simulated.cross(.process_read, "a process", .information)!;
    let name := if id == PROCESS_ID {
        simulated.name
    } else if let .some(child) := simulated.child(id) {
        child.name
    } else {
        return .error(failed("a process", .information, code.NO_ENTRY));
    };
    return name.copy(memory).or_error(failed(name, .information, code.NO_MEMORY));
};

/// A simulated program shares this one's memory, so only the time is its own.
const process_usage := fn(table: *mut processes.Table, id: u32) -> Result(processes.Usage, code.Refused) {
    let simulated := processes_of(table);
    let now := simulated.world.time.elapsed;
    let ran := if id == PROCESS_ID {
        now
    } else if let .some(child) := simulated.child(id) {
        math.min(child.ends_at, now) - child.started_at
    } else {
        return .error(.refused(code.NO_ENTRY));
    };
    return .{
        processor = time.nanoseconds(convert.saturate(s64, ran)),
        resident_bytes = 0,
        resident_bytes_max = 0,
        virtual_bytes = 0,
        swapped_bytes = 0,
        thread_count = if id == PROCESS_ID {
            convert.exact(u32, simulated.world.schedule.living_count(context.simulated.host))
        } else {
            1
        },
    };
};

const process_resident_max_reset := fn(_: *mut processes.Table) -> Result(void, processes.Error) {
    return .value(.{});
};

const process_children_resident_bytes_max := fn(_: *mut processes.Table) -> Result(u64, processes.Error) {
    return 0;
};

/// None: the program's own addresses are outside of what a seed fixes, R-332.
const process_maps := fn(
    _: *mut processes.Table,
    _: *mut arena.Arena,
) -> Result(Slice(*processes.Map), processes.Error) {
    return .value(.{});
};

const process_descriptors := fn(
    _: *mut processes.Table,
    _: *mut arena.Arena,
) -> Result(Slice(*processes.Descriptor), processes.Error) {
    return .value(.{});
};

const process_gpu_usage := fn(
    _: *mut processes.Table,
    _: *mut processes.GpuMonitor,
) -> Result(processes.GpuUsage, processes.Error) {
    return .error(failed("self", .information, code.NOT_SUPPORTED));
};
