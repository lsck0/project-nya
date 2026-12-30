//! `sim.platform`: every effect table of the context, simulated on one seed, and what a program does on them. One host
//! stands from the start, number 0, and `PlatformOptions.hosts` puts others beside it, each with a disk, a clock, programs
//! and threads of its own on one network. Any of them may lose its power while the others go on.
//!
//! ```nya
//! let mut simulated := sim.platform(.{ seed = 3, hosts = .{ .{ name = "replica", address = .some(REPLICA) } } });
//! defer simulated.destroy();
//! _ = simulated.on(1, fn() { replica_start(); });
//! simulated.power_lose(1);
//! ```
scope platform;

const allocation := scope "std/allocation";
const arena := scope "std/arena";
const build := scope "std/build";
const clock := scope "std/sim/clock";
const clocks := scope "std/clock";
const contexts := scope "std/context";
const convert := scope "std/convert";
const cpu := scope "std/cpu";
const disk := scope "std/sim/disk";
const entropies := scope "std/entropy";
const entropy := scope "std/sim/entropy";
const environment := scope "std/environment";
const faults := scope "std/sim/fault";
const file := scope "std/file";
const hash := scope "std/hash";
const machines := scope "std/sim/host";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const net := scope "std/net";
const platforms := scope "std/platform";
const process := scope "std/sim/process";
const processes := scope "std/process";
const property := scope "std/test/property";
const random := scope "std/random";
const schedule := scope "std/sim/schedule";
const sources := scope "std/test/source";
const terminal := scope "std/sim/terminal";
const terminals := scope "std/terminal";
const thread := scope "std/thread";
const time := scope "std/time";
const wire := scope "std/sim/wire";
const worlds := scope "std/sim/world";

/// The exit code of a program that trapped, R-121.
const EXIT_TRAPPED: u8 = 101;

/// How often one run starts again after a power loss, before it counts as one that never gets on.
pub const RESTARTS_MAX: u32 = 64;

const OBJECTS_MAX_DEFAULT: u64 = 1024;

/// Whether the program has a `context.state`.
pub const HAS_STATE: b8 = meta.tagged(contexts.State).count > 0;

/// A host beside the first.
pub const HostSettings := struct {
    name: String;
    /// What leads to it on the network. Without one it can call others and nobody can call it.
    address: ?net.Host = .none;
    files: Slice(*disk.File) = .{};
    disk_capacity_bytes: ?u64 = .none;
    programs: Slice(*process.Program) = .{};
    machine: machines.HostOptions = .{};
};

pub const PlatformOptions := struct {
    /// Fixes everything there is to draw. `sim.run` draws from its own.
    seed: u64 = 0;
    files: Slice(*disk.File) = .{};
    faults: Slice(*faults.FaultWeight) = .{};
    /// Failures at one call each, whatever the weights say.
    scripts: Slice(*faults.Script) = .{};
    program: String = "program";
    arguments: Slice(*String) = .{};
    variables: Slice(*environment.Variable) = .{};
    working_directory: String = "/";
    /// What the program reads as its standard input.
    input: String = "";
    /// The size of the terminal the program runs in, `.none` where its streams are pipes.
    terminal_size: ?terminals.Size = .none;
    /// The time of day it starts at.
    start: time.Instant = clock.START;
    /// The most the files may hold together.
    disk_capacity_bytes: ?u64 = .none;
    /// Which changes of names a power loss may keep without those before them, drawn for `.none`.
    name_order: ?disk.NameOrder = .none;
    /// What leads to the first host on the network. Every address that no host has leads there too.
    address: ?net.Host = .none;
    /// The hosts beside it, by the numbers from 1.
    hosts: Slice(*HostSettings) = .{};
    /// `false` for a disk as FAT has it, where every file is open to everyone and stays so.
    disk_has_permissions: b8 = true;
    /// What `process.start` finds.
    programs: Slice(*process.Program) = .{};
    network: wire.WireOptions = .{};
    machine: machines.HostOptions = .{};
    page_size: u64 = 4096;
    /// None by default, so that a run takes the same path on every machine.
    processor_features: Slice(*cpu.Feature) = .{};
    schedule: schedule.ScheduleOptions = .{};
    /// Whether everything that happens is written down in `world.timeline`.
    keeps_timeline: b8 = false;
    /// How many objects the program of each host has open at once, `live.OBJECTS_MAX` at most. The slots take memory of
    /// the world when the platform is made, and a program past them has the rest counted as dropped.
    objects_max: u64 = OBJECTS_MAX_DEFAULT;
};

/// One host as its programs see it, and what stands behind that.
pub const Host := struct {
    name: String;
    files: file.Table;
    clock: clocks.Table;
    processes: processes.Table;
    platform: platforms.Table;
    environment: environment.Environment;
    disk: *mut disk.Disk;
    machine: *mut machines.Host;
    programs: *mut process.Processes;
    random: random.Generator;
    /// How often something began to run on it from outside, each time with random numbers of its own.
    visit_count: u64 = 0;
    /// What its programs opened, apart from the test's own.
    registry: *mut live.Registry;
    /// How often its power went.
    power_losses: u32 = 0;
};

/// The tables are values of its own, those of the first host, and what stands behind them is reached through the fields
/// after them.
pub const Platform := struct {
    files: file.Table;
    network: net.Network;
    clock: clocks.Table;
    entropy: entropies.Table;
    threads: thread.Table;
    processes: processes.Table;
    platform: platforms.Table;
    input: terminals.Input;
    output: terminals.Output;
    allocating: allocation.Table;
    environment: environment.Environment;

    world: *mut worlds.World;
    /// Each host by its number. What is above is a copy of what the first starts with.
    hosts: Slice(*mut Host);
    disk: *mut disk.Disk;
    wires: *mut wire.Wires;
    machine: *mut machines.Host;
    programs: *mut process.Processes;
    terminal: terminal.Terminal;
    /// What the first host's programs opened, apart from the test's own.
    registry: *mut live.Registry;
    ledger: *mut allocation.Ledger;
    restarts: u32 = 0;
};

pub const create := fn(options: PlatformOptions) -> Platform {
    let source := worlds.kept(context.allocator.push_uninitialized(sources.Source, 1)).start;
    *source = sources.Source.from_seed(options.seed, context.allocator);
    return create_on(source, options);
};

/// The platform whose every choice comes from `source`.
pub const create_on := fn(source: *mut sources.Source, options: PlatformOptions) -> Platform {
    let world := worlds.kept(
        worlds.World.create(
            source,
            .{
                faults = options.faults,
                scripts = options.scripts,
                hosts_count = convert.exact(u32, options.hosts.count + 1),
                keeps_timeline = options.keeps_timeline,
                schedule = options.schedule,
            },
            context.threads,
        ),
    );
    world.time.start = options.start;
    let memory := &mut world.memory;
    let first: HostSettings = .{
        name = options.program,
        address = options.address,
        files = options.files,
        disk_capacity_bytes = options.disk_capacity_bytes,
        programs = options.programs,
        machine = options.machine,
    };
    let hosts := worlds.kept(memory.push_uninitialized(Host, options.hosts.count + 1));
    let addresses := worlds.kept(memory.push_uninitialized(?net.Host, hosts.count));
    for index in 0 .. hosts.count {
        let settings := if index == 0 { &first } else { &options.hosts[index - 1] };
        addresses[index] = settings.address;
        hosts[index] = host_create(world, settings, &options, index);
    }
    let own := &hosts[0];
    let wires := wire.create(world, options.network, addresses);
    let shown := terminal.create(
        .{ memory = .some(memory), input = options.input, size = options.terminal_size },
        .some(world),
    );
    let ledger := worlds.kept(memory.push_uninitialized(allocation.Ledger, 1)).start;
    *ledger = .{};

    // The callback knows the platform by what stands in the world's memory, since the platform itself may move.
    let taken := worlds.kept(memory.push_uninitialized(Taken, 1)).start;
    *taken = .{ hosts, wires };
    world.platform = .some(meta.any(taken));
    world.host_end = .some(host_end);

    let mut refuses := world.faults.weight_of(.allocation_fails) > 0;
    for script in options.scripts {
        refuses = refuses or script.fault == .allocation_fails;
    }
    let refusal: allocation.Fault = .{ asks = .some(worlds.allocation_refused), state = .some(meta.any(world)) };
    return .{
        files = own.files,
        network = wire.table_of(wires),
        clock = own.clock,
        entropy = entropy.table_of(entropy.create(world)),
        threads = schedule.table_of(world),
        processes = own.processes,
        platform = own.platform,
        input = shown.input,
        output = shown.output,
        allocating = .{ fault = if refuses { .some(refusal) } else { .none } },
        environment = own.environment,
        world,
        hosts,
        disk = own.disk,
        wires,
        machine = own.machine,
        programs = own.programs,
        terminal = shown,
        registry = own.registry,
        ledger,
    };
};

const host_create := fn(
    world: *mut worlds.World,
    settings: *HostSettings,
    options: *PlatformOptions,
    number: u64,
) -> Host {
    let memory := &mut world.memory;
    let storage := disk.create(
        world,
        .{
            files = settings.files,
            working_directory = options.working_directory,
            capacity_bytes = settings.disk_capacity_bytes,
            name_order = options.name_order,
            has_permissions = options.disk_has_permissions,
        },
    );
    let machine := machines.create(world, convert.exact(u32, number), settings.machine);
    let programs := process.create(world, settings.programs, settings.name);
    let registry := worlds.kept(memory.push_uninitialized(live.Registry, 1)).start;
    *registry = worlds.kept(live.Registry.create(memory, options.objects_max));
    return .{
        name = settings.name,
        files = disk.table_of(storage),
        clock = clock.table_of(&mut world.clocks[number]),
        processes = process.table_of(programs),
        platform = machines.table_of(machine),
        environment = .{
            program = settings.name,
            arguments = options.arguments,
            variables = options.variables,
            executable = settings.name,
            working_directory = options.working_directory,
            process_id = process.PROCESS_ID,
            platform = .{
                os = build.target.os,
                arch = build.target.arch,
                features = options.processor_features,
                page_size = options.page_size,
                processor_count = settings.machine.processor_count,
            },
        },
        disk = storage,
        machine,
        programs,
        random = program_random(world),
        registry,
    };
};

const program_random := fn(world: *mut worlds.World) -> random.Generator {
    return random.create(.{ seed = world.jitter.next(u64), name = "simulated program" });
};

/// What the end of a host's program changes.
const Taken := struct {
    hosts: Slice(*mut Host);
    wires: *mut wire.Wires;
};

/// Leaves of a host what its disk kept, after a power loss only what was flushed, and no socket, signal, program nor
/// local connection. What starts there next draws other random numbers than before, as a program does that is started
/// again.
const host_end := fn(world: *mut worlds.World, number: u32, how: worlds.HostEnd) {
    let taken := worlds.state_of(Taken, world.platform);
    world.quietly(
        fn[world, taken, number, how]() {
            let host := &mut taken.hosts[number];
            switch how {
                case .power_lost: {
                    host.disk.power_lose();
                    taken.wires.power_lose(number);
                    host.clock.started = .{};
                    host.power_losses += 1;
                };
                case .left: {
                    host.disk.program_end();
                    taken.wires.program_end(number);
                    host.clock.started = world.clocks[number].monotonic();
                };
            }
            host.files.restarted();
            host.machine.program_end();
            host.programs.program_end();
            registry_clear(host.registry);
            host.random = program_random(world);
        },
    );
};

/// Nothing is open any more, which is no leak: the program did not end.
const registry_clear := fn(registry: *mut live.Registry) {
    for index in 0 .. registry.used_count.load(.acquire) {
        registry.slots[index] = .{};
    }
    for index in 0 .. registry.metrics.count {
        registry.metrics[index] = .{};
    }
    *registry = .{ slots = registry.slots, stacks = registry.stacks, metrics = registry.metrics };
};

/// Gives back all the platform holds.
#resource.Release
pub const Platform.destroy := fn(simulated: *mut Platform) {
    simulated.world.destroy();
};

/// Runs `body` with every effect of the context simulated. A trap in it goes on to the caller, and a program that
/// leaves or loses its power needs `run`.
pub const Platform.within := fn(simulated: *mut Platform, $body: fn() -> $R) -> R {
    return simulated.within_host(0, body);
};

/// The tables of a host, as pointers into where they stand.
const Tables := struct {
    files: *mut file.Table;
    clock: *mut clocks.Table;
    processes: *mut processes.Table;
    platform: *mut platforms.Table;
    environment: *environment.Environment;
};

const Platform.tables_of := fn(simulated: *mut Platform, number: u32) -> Tables {
    if number == 0 {
        return .{
            files = &mut simulated.files,
            clock = &mut simulated.clock,
            processes = &mut simulated.processes,
            platform = &mut simulated.platform,
            environment = &simulated.environment,
        };
    }
    let host := &mut simulated.hosts[number];
    return .{
        files = &mut host.files,
        clock = &mut host.clock,
        processes = &mut host.processes,
        platform = &mut host.platform,
        environment = &host.environment,
    };
};

const Platform.within_host := fn(simulated: *mut Platform, number: u32, $body: fn() -> $R) -> R {
    let host := &mut simulated.hosts[number];
    let tables := simulated.tables_of(number);
    host.visit_count += 1;
    // Its first moment is another one once its program is gone.
    tables.clock.started = host.clock.started;
    with context.environment = tables.environment {
        with context.files = tables.files {
            with context.network = &mut simulated.network {
                with context.clock = tables.clock {
                    with context.entropy = &mut simulated.entropy {
                        with context.processes = tables.processes {
                            with context.platform = tables.platform {
                                with context.input = &mut simulated.input {
                                    with context.output = &mut simulated.output {
                                        with context.random = host.random.child(host.visit_count) {
                                            // Maps come in one order in every run.
                                            with context.hash_key = hash.KEY_FIXED {
                                                return simulated.watched(number, body);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
};

const Platform.watched := fn(simulated: *mut Platform, number: u32, $body: fn() -> $R) -> R {
    with context.live = simulated.hosts[number].registry {
        with context.allocations = simulated.ledger {
            with context.allocating = &mut simulated.allocating {
                with context.simulated = .{ host = number } {
                    // Last, so that nothing above asks the schedule for a turn.
                    with context.threads = &mut simulated.threads {
                        // The calling thread is another one to the program: the first of the simulated ones.
                        with context.thread.record = .none {
                            return body();
                        }
                    }
                }
            }
        }
    }
};

/// How a body of `Platform.bounded` ended.
pub const Ending := union {
    returned;
    /// By a trap of the program, or a hang the schedule found.
    trapped: schedule.Trapped;
    exited: u8;
    power_lost;
};

/// Runs `body` once and catches whatever ends it early. After a power loss the host is as it comes up again.
pub const Platform.bounded := fn(simulated: *mut Platform, $body: fn()) -> Ending {
    return simulated.bounded_on(0, body);
};

const Platform.bounded_on := fn(simulated: *mut Platform, number: u32, $body: fn()) -> Ending {
    let world := simulated.world;
    let own := world.schedule.running();
    own.visits = if number > 0 { .some(number) } else { .none };
    world.is_bounded = true;
    let trapped := property.bounded(
        fn[simulated, number]() {
            simulated.up_wait(number);
            simulated.within_host(number, body);
        },
    );
    world.is_bounded = false;
    own.visits = .none;
    let left_with := own.left_with;
    own.left_with = .none;
    let is_host_lost := own.is_ending and world.schedule.stopped is .none;
    return switch world.schedule.settle() {
        case .some(.power_lost): {
            simulated.host_cut(0);
            .power_lost
        };
        case .some(.exited(exit_code)): { .exited(exit_code) };
        case .some(.failed(trap)): { .trapped(trap) };
        case .none: {
            if let .some(exit_code) := left_with {
                .exited(exit_code)
            } else if is_host_lost {
                .power_lost
            } else if let .some(trap) := trapped {
                .trapped(schedule.trapped_from(world, &trap, own.name))
            } else {
                .returned
            }
        };
    };
};

/// Runs `body` on a host, on the calling thread. The threads it starts belong to the host and live on after it. When the
/// host loses its power meanwhile, by a fault or by `power_lose`, or its program leaves, by `process.exit` in `body` or on
/// one of those threads or by a signal, the rest of `body` never runs. While the host is down the caller waits. What ends
/// the whole run ends the caller too.
pub const Platform.on := fn(simulated: *mut Platform, number: u32, $body: fn()) -> Ending
requires number < simulated.hosts.count
{
    let world := simulated.world;
    if not world.is_bounded {
        return simulated.bounded_on(number, body);
    }
    let own := world.schedule.running();
    meta.check(own.visits is .none, .assert, "a body of `Platform.on` runs on one host at a time");
    simulated.up_wait(number);
    own.visits = .some(number);
    let trapped := property.bounded(fn[simulated, number]() { simulated.within_host(number, body); });
    own.visits = .none;
    let .some(trap) := trapped else {
        return .returned;
    };
    if world.schedule.is_leaving() {
        world.schedule.leave();
    }
    if own.is_ending {
        let left_with := own.left_with;
        own.is_ending = false;
        own.left_with = .none;
        return if let .some(exit_code) := left_with { .exited(exit_code) } else { .power_lost };
    }
    return .trapped(schedule.trapped_from(world, &trap, own.name));
};

/// Passes the time until a host is up, in which the other hosts work on.
const Platform.up_wait := fn(simulated: *mut Platform, number: u32) {
    let world := simulated.world;
    // The power may go again meanwhile.
    while world.up_at(number) > world.time.elapsed limit none {
        world.schedule.sleep(world.up_at(number) - world.time.elapsed);
    }
};

/// Runs a whole program and returns its exit code. After a power loss it starts again on what the disk kept, as often
/// as it takes, but no more than `RESTARTS_MAX` times. What the program did wrong without a trap, `World.misuses`, is in
/// the log.
pub const Platform.run := fn(simulated: *mut Platform, $body: fn() -> $R) -> u8 {
    let mut exit_code: u8 = 0;
    let globals := Globals.create(&mut simulated.world.memory);
    for _ in 0 ..= RESTARTS_MAX {
        let ending := simulated.bounded(fn[mut exit_code]() { exit_code = exit_code_of(body()); });
        if let .some(clause) := simulated.world.source.rejected_by {
            log.error("the simulated run ended early, so it says nothing", .{ reason = clause });
            return EXIT_TRAPPED;
        }
        switch ending {
            case .returned: { return exit_code; };
            case .exited(left): { return left; };
            case .trapped(trap): {
                log.error(
                    "the simulated program trapped",
                    .{
                        kind = trap.kind,
                        message = trap.message,
                        thread = trap.thread,
                        site = trap.site,
                        stack = trap.stack,
                    },
                );
                simulated.terminal.state.keep(.error_output, f"{trap.kind}: {trap.message}\n".bytes());
                return EXIT_TRAPPED;
            };
            case .power_lost: {
                simulated.restarts += 1;
                // Those of this program alone. Every thread has a copy, so what other hosts run keeps its own.
                globals.put_back();
            };
        }
    }
    log.error("the power went at every start", .{ starts = RESTARTS_MAX });
    return EXIT_TRAPPED;
};

/// What stood in `context.state` at some moment, in a program that has one. A program that starts again has none of what
/// it wrote there since.
pub const Globals := struct {
    held: ?meta.Any = .none;
};

/// Room for them, with what stands there now.
pub const Globals.create := fn(memory: *mut arena.Arena) -> Globals {
    return if HAS_STATE { .{ held = .some(held_copy(&context.state, memory)) } } else { .{} };
};

pub const Globals.keep := fn(globals: *Globals) {
    if HAS_STATE {
        *held_of(globals, &context.state) = context.state;
    }
};

pub const Globals.put_back := fn(globals: *Globals) {
    if HAS_STATE {
        context.state = *held_of(globals, &context.state);
    }
};

const held_copy := fn(state: *$T, memory: *mut arena.Arena) -> meta.Any {
    let copied := worlds.kept(memory.push_uninitialized(T, 1)).start;
    *copied = *state;
    return meta.any(copied);
};

/// The second argument only says the type, which has no name here.
const held_of := fn(globals: *Globals, _: *$T) -> *mut T {
    return worlds.state_of(T, globals.held);
};

const exit_code_of := fn(_: void) -> u8 {
    return 0;
};

const exit_code_of := fn(returned: u8) -> u8 {
    return returned;
};

const exit_code_of := fn(returned: processes.Exit) -> u8 {
    return u8.(returned);
};

const Platform.host_cut := fn(simulated: *mut Platform, number: u32) {
    simulated.world.host_cut(number);
    if number == 0 {
        // The first host's programs use the platform's own table, which `host_end` does not know.
        simulated.world.quietly(fn[simulated]() { simulated.files.restarted(); });
    }
};

/// Takes the power from a host now, with all its threads, and it is up again by itself after a while. The caller goes
/// too where it lives or works there. When the first host goes, the program on it begins again before this returns.
pub const Platform.power_lose := fn(simulated: *mut Platform, number: u32 = 0)
requires number < simulated.hosts.count
{
    let world := simulated.world;
    if world.is_bounded and number == 0 {
        world.schedule.first_lose();
        return;
    }
    simulated.host_cut(number);
    if world.is_bounded and world.schedule.is_on(number) {
        world.schedule.leave();
    }
};

/// No weighted fault strikes any more and every partition ends, R-264.
pub const Platform.heal := fn(simulated: *mut Platform) {
    simulated.world.heal();
    simulated.wires.heal();
};

/// What the program wrote to its standard output, in `context.allocator`.
pub const Platform.output_text := fn(simulated: *Platform) -> String {
    return worlds.kept(simulated.terminal.output_text().copy(context.allocator));
};

pub const Platform.error_text := fn(simulated: *Platform) -> String {
    return worlds.kept(simulated.terminal.error_text().copy(context.allocator));
};

/// What a file holds now, `.none` where there is none.
pub const Platform.contents := fn(simulated: *mut Platform, path: String) -> ?Slice(*u8) {
    return simulated.disk.contents(path);
};

/// Every fault that struck, in order.
pub const Platform.struck := fn(simulated: *Platform) -> Slice(*faults.Struck) {
    return simulated.world.faults.struck.items;
};

/// How often each operation was called and how often it was struck.
pub const Platform.tally := fn(simulated: *Platform, operation: faults.Operation) -> faults.Tally {
    return simulated.world.faults.tally(operation);
};
