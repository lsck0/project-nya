//! What all simulated tables of one platform share: its memory, time, schedule and faults. `World.cross` is the one way
//! into each table's work, and `World.quietly` runs that work with nothing in between.
scope world;

const allocation := scope "std/allocation";
const arena := scope "std/arena";
const clock := scope "std/sim/clock";
const convert := scope "std/convert";
const faults := scope "std/sim/fault";
const hash := scope "std/hash";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const random := scope "std/random";
const schedules := scope "std/sim/schedule";
const sources := scope "std/test/source";
const terminals := scope "std/terminal";
const thread := scope "std/thread";
const time := scope "std/time";
const timelines := scope "std/sim/timeline";

/// Address space only: a page is backed by memory once something is written to it.
const CAPACITY_BYTES: u64 = 1 << 34;

/// Objects the simulation's own arenas may list.
const OBJECTS_MAX: u64 = 256;

/// Threads one simulation may have at a time.
const THREADS_MAX: u64 = 1024;

const DELAY_NANOSECONDS_MAX: u64 = 100000000;

/// How long a host is away once its power went.
const BOOT_NANOSECONDS_MIN: u64 = 1000000000;
const BOOT_NANOSECONDS_MAX: u64 = 60000000000;

/// What the calling thread is doing inside the simulation.
#context.Field.{ name = "simulated" }
pub const Current := struct {
    /// It does a table's own work, which nothing interrupts and which crosses nothing.
    is_inside: b8 = false;
    /// The machine it runs on, 0 for the one that stands from the start.
    host: u32 = 0;
    /// The simulated program that runs within this one's `start`, 0 for the first.
    program: u32 = 0;
    /// Where that program starts, in place of the disk's own.
    directory: ?String = .none;
};

@synchronizes
pub const World := struct {
    /// Everything the simulation keeps, apart from what the program allocates and counted apart from it.
    memory: arena.Arena;
    ledger: allocation.Ledger;
    registry: live.Registry;
    /// Of the simulated threads, the first of them the one that made the world. They go with it.
    records: thread.Records;
    allocating: allocation.Table;
    /// Where the choices of the run come from, R-339.
    source: *mut sources.Source;
    /// Draws what would be too many choices: how long things take and which exchange fails. One choice seeds it, and each
    /// step of a model anew, so that a step that is left out changes nothing in those after it.
    jitter: random.Generator;
    time: clock.Time;
    /// By host, 0 being the one that stands from the start.
    clocks: Slice(*mut clock.HostClock);
    faults: faults.Faults;
    schedule: schedules.Schedule;
    /// Where the simulation's own lines go, past what the program prints.
    output: *mut terminals.Output;
    /// Set while something catches a power loss and an exit.
    is_bounded: b8 = false;
    /// How many files, directories and links were ever made, the last one's number.
    files_made: u64 = 0;
    timeline: timelines.Timeline;
    /// How many choices had been made when the step began, so that a draw can be told by its place in the step.
    step_choices: u64 = 0;
    /// Of every call, with its thread, its moment and its fault, and of the bytes written and sent.
    trail: hash.Hasher;
    /// What the program did wrong and no call could answer, as closing a file twice.
    misuses: String[];
    /// The programs of hosts that left with nobody there to be told, for a model.
    exits: HostExit[];
    /// Takes from under a host what goes with its program, once no thread is left on it. `sim.platform` sets it.
    host_end: ?fn(world: *mut World, host: u32, how: HostEnd) = .none;
    /// The simulated platform, for `host_end`.
    platform: ?meta.Any = .none;
};

/// What ended everything that ran on a host.
pub const HostEnd := enum u8 {
    power_lost;
    /// Its program left, and its files stay as they are.
    left;
};

pub const HostExit := struct {
    host: u32;
    exit_code: u8;
    /// Nanoseconds of the run.
    at: u64;
};

pub const WorldOptions := struct {
    faults: Slice(*faults.FaultWeight) = .{};
    scripts: Slice(*faults.Script) = .{};
    hosts_count: u32 = 1;
    keeps_timeline: b8 = false;
    schedule: schedules.ScheduleOptions = .{};
};

/// The world stands in memory of its own, which `destroy` gives back. `threads` is the table the real threads under the
/// simulated ones start and sleep through.
pub const World.create := fn(
    source: *mut sources.Source,
    options: WorldOptions,
    threads: *mut thread.Table,
) -> Result(*mut World, arena.OutOfMemory) {
    let mut memory := arena.Arena.create_unlisted(.{ name = "simulation", capacity_bytes = CAPACITY_BYTES })!;
    defer(.error) memory.destroy();
    source.limit_lift();
    let world := memory.push_uninitialized(World, 1)!.start;
    world.memory = memory;
    world.ledger = .{};
    world.registry = live.Registry.create(&mut world.memory, OBJECTS_MAX)!;
    world.records = thread.Records.create(&mut world.memory, THREADS_MAX)!;
    world.records.is_simulated = true;
    world.allocating = .{};
    world.source = source;
    world.jitter = random.create(.{ seed = source.draw_bits(64), name = "simulation" });
    world.time = .{ world = .some(world) };
    world.clocks = world.memory.push_uninitialized(clock.HostClock, options.hosts_count)!;
    for index in 0 .. world.clocks.count {
        world.clocks[index] = .{ time = &mut world.time };
    }
    // First of what may tell something.
    world.timeline = timelines.Timeline.create(&mut world.memory);
    world.timeline.is_kept = options.keeps_timeline;
    world.faults = faults.Faults.create(options.faults, options.scripts, source, &mut world.memory)!;
    world.schedule = schedules.Schedule.create(world, options.schedule, threads)!;
    world.output = context.output;
    world.is_bounded = false;
    world.files_made = 0;
    world.step_choices = source.taken.items.count;
    world.trail = hash.Hasher.create(0);
    world.misuses = .create(&mut world.memory);
    world.exits = .create(&mut world.memory);
    world.host_end = .none;
    world.platform = .none;
    return world;
};

/// Ends every thread that is left and gives the memory back, which each of them has slept in until then.
pub const World.destroy := fn(world: *mut World) {
    world.schedule.threads_end(.{});
    world.schedule.arenas_destroy();
    // The arena holds its own record, so it goes from a copy.
    let mut memory := world.memory;
    memory.destroy();
};

/// The time of day on the host of the calling thread.
pub const World.wall := fn(world: *World) -> time.Instant {
    return world.clocks[context.simulated.host].wall();
};

/// The value, or the end of the run: a simulation without memory cannot go on, and that is no fault of the program.
pub const kept := fn(result: Result($T, arena.OutOfMemory)) -> T {
    return switch result {
        case .value(value): { value };
        case .error(.out_of_memory): { meta.trap(.out_of_memory, "no memory is left for the simulation") };
    };
};

/// What a simulated table keeps behind `state`.
pub const state_of := fn(T: type, state: ?meta.Any) -> *mut T {
    if let .some(held) := state and let .some(found) := meta.cast_mut(T, held) {
        return found;
    }
    meta.trap(.assert, f"no {meta.type_info(T).name} stands behind this table, so `std/sim` did not make it");
};

/// Runs `body` as one step no other thread sees the middle of. Its allocations are the simulation's own, so no fault
/// refuses them and no leak check counts them. It logs nothing and waits for nothing.
pub const World.quietly := fn(world: *mut World, $body: fn() -> $R) -> R {
    with context.simulated.is_inside = true {
        with context.allocations = &mut world.ledger {
            with context.allocating = &mut world.allocating {
                with context.live = &mut world.registry {
                    return body();
                }
            }
        }
    }
};

/// Whether the calling thread does what the run must not feel: a table's own work, or a log line and the like.
pub const is_unfelt := fn() -> b8 {
    return context.simulated.is_inside or context.thread.is_looking;
};

/// Logs a line of the simulation's own. It takes no turn and draws nothing, so a run is the same at every log level.
pub const World.telling := fn(world: *mut World, $body: fn()) {
    with context.simulated.is_inside = true {
        with context.allocating = &mut world.allocating {
            with context.output = world.output {
                body();
            }
        }
    }
};

/// Puts an event into the timeline, whose words `words` prints, where one is kept.
pub const World.happened := fn(
    world: *mut World,
    kind: timelines.Kind,
    $words: fn(memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory),
) {
    if not world.timeline.is_kept {
        return;
    }
    if world.timeline.is_full() {
        world.timeline.dropped += 1;
        return;
    }
    world.quietly(
        fn[world, kind]() {
            let own := world.schedule.running();
            kept(
                world.timeline.push(
                    .{
                        kind,
                        crossing = world.schedule.crossing,
                        at = world.time.passed(),
                        thread = own.index,
                        thread_name = own.name,
                        text = kept(words(&mut world.memory)),
                    },
                ),
            );
        },
    );
};

/// One of `count` ways to go on, 0 the simplest. `what` says in the timeline what was chosen.
pub const World.choose := fn(world: *mut World, count: u64, what: String) -> u64
requires count > 0
{
    let place := world.source.taken.items.count - world.step_choices;
    let drawn := world.quietly(fn[world, count]() world.source.within(0 .. count));
    world.happened(
        .draw,
        fn[place, drawn, count, what](memory) arena.print(memory, f"draw {place} = {drawn} of {count}: {what}"),
    );
    return drawn;
};

/// Tells of what the program did wrong. A run fails with it, and a program alone goes on.
pub const World.misused := fn(world: *mut World, what: String) {
    let said := kept(what.copy(&mut world.memory));
    kept(world.misuses.push(said));
    world.happened(.failure, fn[said](_) .value(said));
    world.telling(fn[said]() { log.error("the program misused the system", .{ what = said }); });
};

/// A new step begins: the draws are counted from here, and how long things take no longer hangs on the steps before.
pub const World.step_begin := fn(world: *mut World) {
    world.step_choices = world.source.taken.items.count;
    let seed := world.quietly(fn[world]() world.source.draw_bits(64));
    world.jitter = random.create(.{ seed, name = "simulation" });
    world.happened(.draw, fn(memory) arena.print(memory, "draw 0: how long everything takes"));
    world.schedule.step_begin();
};

/// The model looks at what the program did. Until `checks_end` no fault is drawn and the first thread keeps its turn, but
/// for what it waits for.
pub const World.checks_begin := fn(world: *mut World) {
    world.faults.is_paused = true;
    world.schedule.is_checking = true;
};

pub const World.checks_end := fn(world: *mut World) {
    world.faults.is_paused = false;
    world.schedule.is_checking = false;
};

/// The start of each call into a table: another thread may run first, and then the fault is drawn, told and handed to
/// the table. A delay has passed when it returns, but on the network, where what is sent is late and not the call.
pub const World.cross := fn(world: *mut World, operation: faults.Operation, subject: String) -> ?faults.Fault {
    if is_unfelt() {
        return .none;
    }
    world.schedule.step();
    if passes_memory(operation) {
        world.schedule.system_pass();
    }
    let drawn := world.fault_draw(operation, subject);
    let .some(fault) := drawn else {
        return .none;
    };
    if fault == .power_loss {
        world.power_cut();
    }
    if fault == .delayed and not faults.is_network(operation) {
        world.schedule.sleep(world.delay_draw());
    }
    return .some(fault);
};

/// Whether a call hands memory from thread to thread, as the locks of a real kernel do on the way.
const passes_memory := fn(operation: faults.Operation) -> b8 {
    return switch operation {
        case .clock_now, .clock_sleep, .entropy_fill, .thread_start, .thread_wait, .allocation: { false };
        case _: { true };
    };
};

/// Counts a call and draws, tells and keeps what goes wrong with it.
const World.fault_draw := fn(world: *mut World, operation: faults.Operation, subject: String) -> ?faults.Fault {
    let drawn := world.quietly(
        fn[world, operation, subject]() kept(world.faults.draw(operation, subject, world.time.passed())),
    );
    world.trail.write_word(meta.enum_value(operation));
    world.trail.write_word(world.schedule.current);
    world.trail.write_word(world.time.elapsed);
    world.trail.write_word(if let .some(fault) := drawn { meta.enum_value(fault) + 1 } else { 0 });
    let choice := world.faults.choice;
    let place := math.subtract_saturate(world.source.taken.items.count, world.step_choices + 1);
    world.happened(
        .call,
        fn[operation, subject, choice, place](memory) if let .some((value, count)) := choice {
            arena.print(memory, f"{operation} {subject}, draw {place} = {value} of {count}")
        } else {
            arena.print(memory, f"{operation} {subject}")
        },
    );
    if let .some(fault) := drawn {
        let struck := world.faults.struck[world.faults.struck.items.count - 1];
        world.happened(
            .fault,
            fn[fault, operation, subject](memory) arena.print(memory, f"{fault} strikes {operation} {subject}"),
        );
        world.telling(fn[struck]() { struck.tell(); });
    }
    return drawn;
};

/// The power of the calling thread's host goes, and the thread with it.
pub const World.power_cut := fn(world: *mut World) -> noreturn {
    if not world.is_bounded {
        meta.trap(.assert, "a simulated power loss needs `sim.run` or `Platform.run` around it to start again");
    }
    let host := context.simulated.host;
    if host == 0 {
        world.schedule.first_lose();
    } else {
        world.host_cut(host);
    }
    world.schedule.leave();
};

/// The program of a host leaves, with its threads and the child programs those run. On the first host that is the
/// simulated program itself, and the run is over with it. Returns only to a caller that lives and works elsewhere.
pub const World.program_exit := fn(world: *mut World, host: u32, exit_code: u8) {
    if host == 0 {
        world.schedule.stop(.exited(exit_code));
    }
    world.happened(
        .thread,
        fn[host, exit_code](memory) arena.print(memory, f"the program of host {host} leaves with {exit_code}"),
    );
    world.telling(fn[host, exit_code]() { log.info("the program of a host left", .{ host, exit_code }); });
    if not world.schedule.is_visited(host) {
        let at := world.time.elapsed;
        world.quietly(fn[world, host, exit_code, at]() { kept(world.exits.push(.{ host, exit_code, at })); });
    }
    world.schedule.threads_end(.{ host = .some(host), exit_code = .some(exit_code) });
    if let .some(host_end) := world.host_end {
        host_end(world, host, .left);
    }
    if world.schedule.is_on(host) {
        world.schedule.leave();
    }
};

/// Takes the power from a host: its threads are gone, but for the one that asks, and what it had not flushed may be. It
/// comes up again by itself after a while.
pub const World.host_cut := fn(world: *mut World, host: u32) {
    world.happened(.power, fn[host](memory) arena.print(memory, f"host {host} loses its power"));
    world.schedule.threads_end(.{ host = .some(host) });
    let boots_at := math.add_saturate(
        world.time.elapsed,
        world.jitter.range(BOOT_NANOSECONDS_MIN ..= BOOT_NANOSECONDS_MAX),
    );
    world.clocks[host].booted_at = boots_at;
    if let .some(host_end) := world.host_end {
        host_end(world, host, .power_lost);
    }
    world.happened(
        .power,
        fn[world, host](memory) {
            let down := world.clocks[host].booted_at - world.time.elapsed;
            return arena.print(memory, f"host {host} is up again in {time.nanoseconds(convert.saturate(s64, down))}");
        },
    );
};

/// When the host is up, a moment gone by where it is now.
pub const World.up_at := fn(world: *World, host: u32) -> u64 {
    return world.clocks[host].booted_at;
};

/// Whether an allocation fails, which `allocation.Table` asks. It is no turn for another thread.
pub const allocation_refused := fn(state: ?meta.Any, action: *allocation.Action) -> b8 {
    let world := state_of(World, state);
    if is_unfelt() {
        return false;
    }
    return world.fault_draw(.allocation, action.name) == .some(.allocation_fails);
};

pub const World.delay_draw := fn(world: *mut World) -> u64 {
    return world.jitter.range(1 ..= DELAY_NANOSECONDS_MAX);
};

/// How many of `count` things a short transfer does: at least one, and not all where there is more than one.
pub const World.part_draw := fn(world: *mut World, count: u64) -> u64 {
    return if count <= 1 { count } else { world.jitter.range(1 .. count) };
};

/// Turns one bit of `bytes` over.
pub const World.corrupt := fn(world: *mut World, bytes: Slice(*mut u8)) {
    if bytes.count > 0 {
        let index := world.jitter.below(bytes.count);
        bytes[index] = bytes[index] ^ (u8.(1) << world.jitter.below(u8.(8)));
    }
};

/// No weighted fault strikes from here on, so the checks after it test that the program recovers, R-264.
pub const World.heal := fn(world: *mut World) {
    world.faults.is_healed = true;
    world.schedule.is_calm = true;
    let (crossing, count) := (world.faults.crossing, world.faults.struck.items.count);
    world.telling(fn[crossing, count]() { log.debug("simulation healed", .{ crossing, faults = count }); });
};
