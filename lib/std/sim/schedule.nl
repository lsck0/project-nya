//! Threads that take turns, R-314: each is a real one, and only the one that holds the baton runs. Which one that is
//! follows PCT: every thread has a drawn priority, the highest ready one runs, and at `depth - 1` drawn crossings the
//! running one falls behind all others, which finds a fault of that depth with a known chance.
//!
//! Those crossings are drawn for one stretch of the run after the other, each stretch of a drawn length, so a run of
//! fifty crossings is interrupted as well as the end of one of a million. A thread that keeps its turn for very long
//! falls behind too, since on a real machine whoever it spins for runs at the same time.
//!
//! Threads live as long as the program that started them, over all steps of a model. When a run ends, or their host
//! loses its power, each that is left is woken into a trap its own boundary catches, one after the other, and joined.
//! So the arena a thread was started from has to stay until then too, though the body that started it may have returned.
scope schedule;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const bits := scope "std/bits";
const code := scope "std/os/linux/code";
const convert := scope "std/convert";
const error := scope "std/error";
const iter := scope "std/iter";
const list := scope "std/list";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const property := scope "std/test/property";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";
const visibility := scope "std/sim/visibility";
const worlds := scope "std/sim/world";

/// How many switches are kept to look back at.
pub const SWITCHES_MAX: u64 = 256;

const PRIORITIES: s64 = 65536;

/// One load in this many reads an older value, where it may.
const OLDER_SHARE: u32 = 4;

/// One seed in this many has older values, unless the options say.
const OLDER_SEEDS: u64 = 4;

/// The shortest stretch the changes of priority are drawn for, as a power of two.
const STRETCH_BITS_MIN: u64 = 4;

/// The most a crossing takes that is not interrupted.
const CROSSING_NANOSECONDS_MAX: u64 = 2000;

/// One crossing in this many takes far longer, as when the system runs another program meanwhile.
const PAUSE_SHARE: u32 = 1024;

/// The shortest such pause, as a power of two of nanoseconds.
const PAUSE_BITS_MIN: u64 = 12;

/// How long a yield takes with nobody else ready, as powers of two of nanoseconds: from about a microsecond to a
/// millisecond, twice the last one each time. So who polls gets to the next timer, and passes no packet on the way.
const YIELD_BITS_MIN: u64 = 10;
const YIELD_BITS_MAX: u64 = 20;

/// How often a look may yield or wait before it counts as stuck.
const LOOK_WAITS_MAX: u64 = 1024;

pub const ScheduleOptions := struct {
    /// How many turns have to fall in one order for the faults looked for, R-314.
    depth: u32 = 3;
    /// Crossings one thread may make in one step of a run before it counts as stuck.
    thread_step_budget: u64 = 10000000;
    /// A weak exchange fails on its own once in this many, never for 0, R-333.
    spurious_share: u32 = 8;
    /// Lets a load that is not `.sequential` read a value before the newest where the memory model allows it. Drawn for
    /// `.none`, one seed in four.
    has_older_loads: ?b8 = .none;
    /// About how many crossings a program makes, or the first step of a model. Each later step is taken to be about as
    /// long as the one before.
    crossings_expected: u64 = 4096;
    /// How many crossings a thread makes at one go, before it falls behind the others as one that spins does.
    turn_crossings_max: u64 = 1024;
    /// The longest a thread stands still in the middle of its work. Shorter ones come more often, and none once the run
    /// has healed.
    pause_max: time.Duration = time.seconds(2);
};

pub const ThreadState := enum u8 {
    ready;
    /// Waits for a wake, a timer or both.
    blocked;
    finished;
    /// The run or its host ended under it. It never runs again.
    dead;
};

/// One simulated thread.
@synchronizes
pub const Simulated := struct {
    index: u64;
    name: String;
    state: ThreadState = .ready;
    /// The highest runs.
    priority: s64;
    /// Crossings since the step of the run began, and since it got its turn.
    steps: u64 = 0;
    turn_steps: u64 = 0;
    /// Its yields since then with nobody else ready.
    yields: u64 = 0;
    /// How often it asked to give its turn away in a look, since it last did something the run may feel.
    look_waits: u64 = 0;
    /// Nanoseconds.
    processor: u64 = 0;
    /// What it waits for, 0 for time alone.
    key: u64 = 0;
    /// When it stops waiting.
    until: ?u64 = .none;
    /// The crossing it began to wait at, for whoever looks.
    blocked_at: u64 = 0;
    was_woken: b8 = false;
    /// The program has joined it or let it go.
    is_claimed: b8 = false;
    /// How that went, which says whether `std/thread` gave its record back already.
    is_joined: b8 = false;
    is_abandoned: b8 = false;
    /// A thread waits in `join` for this one, and takes over what it leaves even where its host is lost meanwhile.
    is_awaited: b8 = false;
    /// The one it waits for in `join`.
    joins: ?*mut Simulated = .none;
    /// It leaves by a trap at its next turn.
    is_ending: b8 = false;
    /// The host it runs on and the simulated child program there, 0 for the host's own.
    host: u32 = 0;
    program: u32 = 0;
    /// The host its `Platform.on` works on meanwhile.
    visits: ?u32 = .none;
    /// The exit code the program of that host left with under it.
    left_with: ?u8 = .none;
    /// Its own program or host is gone, while it did something that goes on after that.
    is_over: b8 = false;
    /// The program had not joined it when the step began, or it ran on without that, so the model's state may name it.
    was_held: b8 = false;
    /// Its place in the clocks of `visibility`, which a later thread may take over.
    slot: u64 = 0;
    /// What `std/thread` knows of it, while it waits.
    record: ?*thread.Record = .none;
    /// Where it last began to wait.
    stack: error.Stack = .{};
    view: visibility.View = .{};
    /// 1 while it may run.
    baton: atomic.Atomic(u32) = .{};
    /// The real thread, until it is joined.
    handle: ?u64 = .none;
    /// What the program started it with, `.none` for the first.
    begun: ?*mut thread.Start = .none;
    /// What it allocated in, `.none` where the program named an arena. Whoever joins it has that from then on.
    allocator: ?*mut arena.Child = .none;
};

pub const Switch := struct {
    /// Indexes into `Schedule.threads`.
    from: u64 = 0;
    to: u64 = 0;
    crossing: u64 = 0;
    at: time.Duration = .{};
};

/// What ends a run before its body returns.
pub const Stop := union {
    power_lost;
    /// The program left, with its exit code.
    exited: u8;
    failed: Trapped;
};

/// A trap of the program, or what the schedule found.
pub const Trapped := struct {
    kind: meta.TrapKind;
    message: String;
    /// The thread it was in, its host, and the child program there, 0 for the host's own.
    thread: String = "";
    host: u32 = 0;
    program: u32 = 0;
    site: meta.Location = error.NOWHERE;
    stack: error.Stack = .{};
};

/// A copy of what a boundary caught, in the world's memory.
pub const trapped_from := fn(world: *mut worlds.World, trap: *meta.Trap, thread_name: String) -> Trapped {
    let mut stack: error.Stack = .{};
    stack.count = math.min(trap.stack.count, stack.frames.count);
    for index in 0 .. stack.count {
        stack.frames[index] = trap.stack[index];
    }
    return .{
        kind = trap.kind,
        message = worlds.kept(trap.message.copy(&mut world.memory)),
        thread = thread_name,
        host = context.simulated.host,
        program = context.simulated.program,
        site = trap.site,
        stack,
    };
};

pub const Schedule := struct {
    world: *mut worlds.World;
    /// The table the baton itself is passed through.
    inner: *mut thread.Table;
    options: ScheduleOptions;
    /// Every one there ever was, by its index.
    threads: list.DynamicArray(*mut Simulated);
    /// Those that are neither finished nor dead.
    living: list.DynamicArray(*mut Simulated);
    current: u64 = 0;
    crossing: u64 = 0;
    /// The crossings at which the running thread falls behind, in the stretch that ends at `stretch_end`.
    changes: u64[];
    stretch_end: u64 = 0;
    /// How long the longest stretch may be, and at which crossing the step began, which says how long the next one is.
    stretch_max: u64;
    step_crossing: u64 = 0;
    /// How many threads of earlier steps went with their host in this one, finished ones that were not joined too.
    lost_count: u64 = 0;
    /// The priority of the last thread that gave way, below every other.
    lowest: s64 = -1;
    /// The last switches, the next one at `switch_count % SWITCHES_MAX`.
    switches: Switch[SWITCHES_MAX] = .{};
    switch_count: u64 = 0;
    stopped: ?Stop = .none;
    visibility: visibility.Visibility;
    has_older_loads: b8;
    /// Places in the clocks that threads have left.
    slots_free: u64[];
    /// What `pick` found, good until a thread changes its state or priority, or a timer is due: `is_pick_fresh` says so.
    is_pick_fresh: b8 = false;
    pick_best: ?*mut Simulated = .none;
    /// The earliest moment a blocked thread stops waiting at, as of the last `pick`.
    pick_due: ?u64 = .none;
    /// The threads `wake` chose among, kept to be used again.
    waiters: list.DynamicArray(*mut Simulated);
    /// No thread is held up for long any more, in a run that has healed.
    is_calm: b8 = false;
    /// The first thread looks at what the others did: it gives no turn away unless it waits.
    is_checking: b8 = false;
    /// Who ends the thread that has the baton, and gets it back.
    ended_by: ?*mut Simulated = .none;
};

pub const Schedule.create := fn(
    world: *mut worlds.World,
    options: ScheduleOptions,
    inner: *mut thread.Table,
) -> Result(Schedule, arena.OutOfMemory) {
    let memory := &mut world.memory;
    let has_older_loads := if let .some(asked) := options.has_older_loads {
        asked
    } else {
        world.source.within(0 .. OLDER_SEEDS) == OLDER_SEEDS - 1
    };
    let mut schedule := Schedule.{
        world,
        inner,
        options,
        threads = .create(memory),
        living = .create(memory),
        changes = .create(memory),
        stretch_max = math.max(options.crossings_expected, 1 << STRETCH_BITS_MIN),
        visibility = visibility.Visibility.create(memory),
        has_older_loads,
        slots_free = .create(memory),
        waiters = .create(memory),
    };
    _ = schedule.add("main")!;
    return schedule;
};

const Schedule.add := fn(schedule: *mut Schedule, name: String) -> Result(*mut Simulated, arena.OutOfMemory) {
    let world := schedule.world;
    let added := world.memory.push_uninitialized(Simulated, 1)!.start;
    let index := schedule.threads.items.count;
    // A place that is used again goes on counting where its last thread stopped, so the new one seems to have seen all
    // that did: it finds fewer older values and never a wrong one.
    let slot := schedule.slots_free.pop().or(schedule.visibility.slot_next());
    let priority := world.jitter.below(PRIORITIES);
    let around := &context.simulated;
    *added = .{
        index,
        name = name.copy(&mut world.memory)!,
        priority,
        slot,
        host = around.host,
        program = around.program,
    };
    schedule.threads.push(added)!;
    schedule.living.push(added)!;
    schedule.pick_forget();
    return added;
};

/// The thread that holds the baton, which is the one that asks.
pub const Schedule.running := fn(schedule: *Schedule) -> *mut Simulated {
    return schedule.threads.items[schedule.current];
};

/// Whoever changes the state or the priority of a thread, or the threads that live, says so, for `pick` to look again.
pub const Schedule.pick_forget := fn(schedule: *mut Schedule) {
    schedule.is_pick_fresh = false;
};

/// The ready thread of the highest priority, once the timers that are due have rung. What it found stands until
/// `pick_forget` or the moment of the first timer, so a crossing that changes nothing costs no pass over the threads.
const Schedule.pick := fn(schedule: *mut Schedule) -> ?*mut Simulated {
    let now := schedule.world.time.elapsed;
    if schedule.is_pick_fresh and now < schedule.pick_due.or(u64.maximum) {
        return schedule.pick_best;
    }
    let mut best: ?*mut Simulated = .none;
    let mut due: ?u64 = .none;
    for entry in schedule.living.items {
        let candidate := *entry;
        if candidate.state == .blocked and candidate.until.or(u64.maximum) <= now {
            candidate.state = .ready;
        }
        if candidate.state == .blocked and let .some(until) := candidate.until {
            due = .some(math.min(due.or(until), until));
        }
        if candidate.state != .ready {
            continue;
        }
        if let .some(found) := best and found.priority >= candidate.priority {
            continue;
        }
        best = .some(candidate);
    }
    schedule.pick_best = best;
    schedule.pick_due = due;
    schedule.is_pick_fresh = true;
    return best;
};

const Schedule.timer_next := fn(schedule: *Schedule) -> ?u64 {
    if schedule.is_pick_fresh {
        return schedule.pick_due;
    }
    let mut earliest: ?u64 = .none;
    for entry in schedule.living.items {
        if entry.state == .blocked and let .some(until) := entry.until {
            earliest = .some(math.min(earliest.or(until), until));
        }
    }
    return earliest;
};

const Schedule.time_reach := fn(schedule: *mut Schedule, moment: u64) {
    let now := schedule.world.time.elapsed;
    if moment > now {
        let skipped := moment - now;
        schedule.world.time.elapsed = moment;
        schedule.world.happened(
            .time,
            fn[skipped](memory) arena.print(memory, f"{span_of(skipped)} pass while nobody runs"),
        );
    }
};

const span_of := fn(count: u64) -> time.Duration {
    return time.nanoseconds(convert.saturate(s64, count));
};

/// `pick`, with time moved on to the next timer when everyone waits. Where there is none either, nothing can happen
/// any more, and the first thread gets the baton to end the run.
const Schedule.pick_waiting := fn(schedule: *mut Schedule) -> *mut Simulated {
    if schedule.stopped is .some(_) {
        return schedule.threads.items[0];
    }
    if let .some(next) := schedule.pick() {
        return next;
    }
    if let .some(moment) := schedule.timer_next() {
        schedule.time_reach(moment);
        if let .some(next) := schedule.pick() {
            return next;
        }
    }
    schedule.found("deadlock: every thread waits and no timer runs");
    return schedule.threads.items[0];
};

/// What the thread is doing, for a person: `worker 2 waits for lock accounts, held by worker 1 since main.nl:12`.
const Simulated.describe := fn(entry: *Simulated, memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    if entry.state != .blocked {
        return arena.print(memory, f"{entry.name} {entry.index} is {entry.state}");
    }
    if let .some(record) := entry.record and record.wait() != .none {
        return arena.print(memory, f"{entry.name} {entry.index} waits for {record.waits_text(memory)!}");
    }
    let waits_for := if entry.key == 0 { "time" } else { "a wake, a file, the network or another program" };
    return arena.print(memory, f"{entry.name} {entry.index} waits for {waits_for}");
};

/// Notes a failure of the run that no trap told of: `reason` and where each thread stands. The lines go out before
/// anything is torn down.
const Schedule.found := fn(schedule: *mut Schedule, reason: String) {
    let world := schedule.world;
    let own := schedule.running();
    let message := world.quietly(
        fn[schedule, world, reason]() {
            // One buffer for all lines, since each print of the growing message would copy it whole again.
            let mut lines := text.Buffer.create(&mut world.memory);
            worlds.kept(lines.write(reason));
            for entry in schedule.living.items {
                let told := worlds.kept(entry.describe(&mut world.memory));
                worlds.kept(lines.write("\n"));
                worlds.kept(lines.write(told));
            }
            return lines.view();
        },
    );
    world.telling(
        fn[schedule, reason]() {
            for entry in schedule.living.items {
                log.error(
                    reason,
                    .{
                        thread = entry.name,
                        index = entry.index,
                        host = entry.host,
                        state = entry.state,
                        steps = entry.steps,
                        waits = entry.describe(context.temporary).or(""),
                        until = entry.until,
                        stack = entry.stack,
                    },
                );
            }
        },
    );
    schedule.end_with(
        .failed(
            .{ kind = .assert, message, thread = own.name, host = own.host, program = own.program, stack = own.stack },
        ),
    );
};

/// The run is over: the first thread leaves the body at its next turn. The first reason is the one that counts.
const Schedule.end_with := fn(schedule: *mut Schedule, reason: Stop) {
    schedule.stopped = .some(schedule.stopped.or(reason));
    if let .some(.failed(trap)) := schedule.stopped {
        schedule.world.happened(.failure, fn[trap](_) .value(trap.message));
    }
    let first := schedule.threads.items[0];
    first.is_ending = true;
    first.state = .ready;
    schedule.pick_forget();
};

/// Lets `to` run, and returns once it is the caller's turn again.
const Schedule.hand_over := fn(schedule: *mut Schedule, from: *mut Simulated, to: *mut Simulated) {
    if not meta.same(from, to) {
        schedule.give(from, to);
        schedule.park(from);
    }
    if from.is_ending {
        schedule.leave();
    }
};

const Schedule.give := fn(schedule: *mut Schedule, from: *mut Simulated, to: *mut Simulated) {
    schedule.switches[schedule.switch_count % SWITCHES_MAX] = .{
        from = from.index,
        to = to.index,
        crossing = schedule.crossing,
        at = schedule.world.time.passed(),
    };
    schedule.switch_count += 1;
    schedule.world.happened(
        .switched,
        fn[from, to](memory) arena.print(memory, f"to {to.name} {to.index}, {from.name} is {from.state}"),
    );
    to.turn_steps = 0;
    to.yields = 0;
    schedule.current = to.index;
    // The baton's own atomics cross the real table, or they would ask the schedule for a turn.
    let inner := schedule.inner;
    with context.threads = inner {
        to.baton.store(1, .release);
        inner.wake(&to.baton, 1);
    }
};

/// Sleeps until the baton comes, and takes it.
const Schedule.park := fn(schedule: *mut Schedule, own: *mut Simulated) {
    let inner := schedule.inner;
    with context.threads = inner {
        while own.baton.exchange(0, .acquire) == 0 limit none {
            _ = inner.wait(&own.baton, 0, .none);
        }
    }
};

/// Ends the calling thread, which holds the baton, by a trap that the boundary around its body catches. No `defer`
/// runs, as when the power goes or the process is gone.
pub const Schedule.leave := fn(schedule: *mut Schedule) -> noreturn {
    let own := schedule.running();
    own.is_ending = true;
    if let .some(awaited) := own.joins {
        // It takes over nothing any more.
        own.joins = .none;
        awaited.is_awaited = false;
        if awaited.handle is .none {
            schedule.record_release(awaited);
        }
    }
    let message := switch schedule.stopped {
        case .some(.power_lost): { "the simulated power was lost" };
        case .some(.exited(_)): { "the simulated program left" };
        case .some(.failed(trap)): { trap.message };
        case .none: { "the host or the program of this thread is gone" };
    };
    // What the trap does on its way is nothing the run may feel.
    with context.simulated.is_inside = true {
        meta.trap(.assert, message);
    }
};

/// Ends the run: the calling thread leaves, and the first one leaves the body at the nearest boundary, R-334.
pub const Schedule.stop := fn(schedule: *mut Schedule, reason: Stop) -> noreturn {
    schedule.end_with(reason);
    schedule.leave();
};

/// The first host loses its power: the first thread leaves the body, and whoever catches that begins the program again.
/// Returns only to a thread that lives and works on another host, once that has happened.
pub const Schedule.first_lose := fn(schedule: *mut Schedule) {
    let own := schedule.running();
    if own.host == 0 {
        schedule.stop(.power_lost);
    }
    schedule.end_with(.power_lost);
    schedule.hand_over(own, schedule.threads.items[0]);
};

/// Why the last body ended early, once it has. The threads it started live on, unless the run is over with them.
pub const Schedule.settle := fn(schedule: *mut Schedule) -> ?Stop {
    let stopped := schedule.stopped;
    let first := schedule.threads.items[0];
    schedule.current = 0;
    first.is_ending = false;
    first.state = .ready;
    schedule.pick_forget();
    switch stopped {
        case .some(.power_lost): { schedule.threads_end(.{ host = .some(0) }); };
        case .some(_): { schedule.threads_end(.{}); };
        case .none: {};
    }
    schedule.stopped = .none;
    return stopped;
};

/// Which threads `threads_end` means, every one with neither a host nor a program.
pub const Ended := struct {
    host: ?u32 = .none;
    /// A child program, whose end is nothing to those that visit its host.
    program: ?u32 = .none;
    /// What the host's own program left with, `.none` where the power went.
    exit_code: ?u8 = .none;
};

const Ended.has := fn(ended: *Ended, entry: *Simulated) -> b8 {
    return ended.host.or(entry.host) == entry.host and ended.program.or(entry.program) == entry.program;
};

/// Ends and joins threads, but for the first and the one that asks. It is all one step: what gives a thread back crosses
/// atomics, and there the caller would leave if it is ending itself, or another thread would start one more meanwhile.
pub const Schedule.threads_end := fn(schedule: *mut Schedule, ended: Ended) {
    with context.simulated.is_inside = true {
        schedule.threads_end_inside(ended);
    }
};

const Schedule.threads_end_inside := fn(schedule: *mut Schedule, ended: Ended) {
    let own := schedule.running();
    if ended.has(own) and let .some(begun) := own.begun {
        // It leaves right after, and what it is listed in may be gone by then.
        begun.record.listed.close();
        begun.record.listed = .{};
        own.is_over = true;
    }
    if ended.program is .none and own.visits is .some(_) and own.visits == ended.host {
        own.left_with = ended.exit_code;
    }
    for index in 0 .. schedule.threads.items.count {
        let entry := schedule.threads.items[index];
        if entry.was_held and ended.program is .none and ended.has(entry) {
            schedule.lost_count += 1;
            entry.was_held = false;
        }
        if meta.same(entry, own) {
            continue;
        }
        if index > 0 and ended.has(entry) {
            schedule.thread_end(own, entry);
        } else if ended.program is .none and entry.visits is .some(_) and entry.visits == ended.host {
            // Only its work there is over.
            entry.left_with = ended.exit_code;
            entry.is_ending = true;
            entry.state = if entry.state == .blocked { .ready } else { entry.state };
            schedule.pick_forget();
        }
    }
};

const Schedule.thread_end := fn(schedule: *mut Schedule, own: *mut Simulated, entry: *mut Simulated) {
    if entry.state == .ready or entry.state == .blocked {
        entry.is_ending = true;
        entry.state = .ready;
        schedule.pick_forget();
        let outer := schedule.ended_by;
        schedule.ended_by = .some(own);
        schedule.give(own, entry);
        schedule.park(own);
        schedule.ended_by = outer;
    }
    let .some(handle) := entry.handle else {
        return;
    };
    entry.handle = .none;
    entry.is_claimed = true;
    let inner := schedule.inner;
    with context.threads = inner {
        if inner.join(handle) is .error(_) {
            meta.trap(.assert, f"simulated thread {entry.name} could not be joined");
        }
    }
    entry.unlist();
    if not entry.is_awaited {
        schedule.record_release(entry);
    }
};

/// Whether nobody gave its record back yet.
const Simulated.has_record := fn(entry: *Simulated) -> b8 {
    return not (entry.is_joined or (entry.is_abandoned and entry.state == .finished));
};

/// Takes an ended thread and its arena out of the registry of its host and the arena out of the ledger. A loss of the host
/// empties the one, and both go with the world, while whoever joined the thread may keep the arena for longer, as the
/// state of a model and a test's own memory do. The arena of a thread that nobody joined is no leak of the program's, and
/// `arenas_destroy` frees it: what lives on may still point there.
const Simulated.unlist := fn(entry: *mut Simulated) {
    with context.simulated.is_inside = true {
        if entry.has_record() and let .some(begun) := entry.begun {
            begun.record.listed.close();
            begun.record.listed = .{};
        }
        if not entry.is_joined and let .some(child) := entry.allocator {
            child.unlist();
        }
    }
};

const Schedule.record_release := fn(schedule: *mut Schedule, entry: *Simulated) {
    with context.simulated.is_inside = true {
        if entry.has_record() and let .some(begun) := entry.begun {
            schedule.world.records.release(begun.record);
        }
    }
};

/// Frees what the threads allocated in that nobody joined, once the run is over and every thread has ended.
pub const Schedule.arenas_destroy := fn(schedule: *mut Schedule) {
    for entry in schedule.threads.items {
        if not entry.is_joined and let .some(child) := entry.allocator {
            child.destroy();
        }
    }
};

/// Whether the calling thread, caught by a boundary within its body, has to leave the next one too.
pub const Schedule.is_leaving := fn(schedule: *Schedule) -> b8 {
    return schedule.stopped is .some(_) or schedule.ended_by is .some(_) or schedule.running().is_over;
};

/// Whether the calling thread lives or works on the host.
pub const Schedule.is_on := fn(schedule: *Schedule, host: u32) -> b8 {
    let own := schedule.running();
    return own.host == host or own.visits == .some(host);
};

/// Whether a thread works on the host through `Platform.on`, which tells it how the program there ended.
pub const Schedule.is_visited := fn(schedule: *Schedule, host: u32) -> b8 {
    return schedule.living.items |> iter.any(fn[host](entry) entry.visits == .some(host));
};

/// How many threads live on a host.
pub const Schedule.living_count := fn(schedule: *Schedule, host: u32) -> u64 {
    let mut count: u64 = 0;
    for entry in schedule.living.items {
        count += if entry.host == host { 1 } else { 0 };
    }
    return count;
};

/// A new step of a run begins: every thread has its whole budget again, and turns are drawn anew.
pub const Schedule.step_begin := fn(schedule: *mut Schedule) {
    let passed := schedule.crossing - schedule.step_crossing;
    if passed > 0 {
        schedule.stretch_max = math.max(passed * 2, 1 << STRETCH_BITS_MIN);
    }
    schedule.step_crossing = schedule.crossing;
    schedule.lost_count = 0;
    schedule.stretch_end = schedule.crossing;
    for entry in schedule.threads.items[1..] {
        entry.was_held = not entry.is_claimed or entry.state == .ready or entry.state == .blocked;
    }
    for entry in schedule.living.items {
        entry.steps = 0;
    }
};

/// Draws where the running thread falls behind in the crossings to come. 0 stands for nowhere, and for the longest
/// stretch, so the simplest run is the one with the fewest turns.
const Schedule.stretch_begin := fn(schedule: *mut Schedule) {
    let world := schedule.world;
    let bits_max := 63 - bits.leading_zeros(schedule.stretch_max);
    let shorter := world.choose(bits_max - STRETCH_BITS_MIN + 1, "how much shorter the next stretch of turns is");
    let length := u64.(1) << (bits_max - shorter);
    schedule.changes.clear();
    for _ in 1 .. math.max(schedule.options.depth, 1) {
        let place := world.choose(length + 1, "after how many crossings the running thread falls behind");
        if place > 0 {
            worlds.kept(schedule.changes.push(schedule.crossing + place - 1));
        }
    }
    schedule.stretch_end = schedule.crossing + length;
    for entry in schedule.living.items {
        entry.priority = world.jitter.below(PRIORITIES);
    }
    schedule.pick_forget();
    schedule.lowest = -1;
};

const Simulated.fall_behind := fn(own: *mut Simulated, schedule: *mut Schedule) {
    schedule.lowest -= 1;
    own.priority = schedule.lowest;
    schedule.pick_forget();
};

/// What the call takes, and once in a while much more.
const Schedule.time_pass := fn(schedule: *mut Schedule, own: *mut Simulated) {
    let world := schedule.world;
    let taken := world.jitter.range(1 ..= CROSSING_NANOSECONDS_MAX);
    own.processor += taken;
    world.time.elapsed += taken;
    let most := convert.saturate(u64, schedule.options.pause_max.nanoseconds());
    if schedule.is_calm or schedule.is_checking or most < (1 << PAUSE_BITS_MIN)
        or world.jitter.below(PAUSE_SHARE) != 0
        {
            return;
        }
    // Each length twice another is as likely as that one.
    let bits_drawn := world.jitter.range(PAUSE_BITS_MIN ..= 63 - bits.leading_zeros(most));
    let paused := math.min((u64.(1) << bits_drawn) + world.jitter.below(u64.(1) << bits_drawn), most);
    world.time.elapsed += paused;
    world.happened(.time, fn[paused](memory) arena.print(memory, f"held up for {span_of(paused)}"));
};

/// A call into the system, whose own locks order the memory of those that go through it.
pub const Schedule.system_pass := fn(schedule: *mut Schedule) {
    let own := schedule.running();
    schedule.visibility.system_pass(&mut own.view);
};

/// Every crossing comes by here, and other threads may run before it returns.
pub const Schedule.step := fn(schedule: *mut Schedule) {
    if worlds.is_unfelt() {
        return;
    }
    let own := schedule.running();
    if own.is_ending {
        // Something caught the trap that ended it, and went on.
        schedule.leave();
    }
    own.look_waits = 0;
    schedule.crossing += 1;
    own.steps += 1;
    own.turn_steps += 1;
    schedule.time_pass(own);
    if own.steps > schedule.options.thread_step_budget {
        own.stack = error.Stack.capture();
        schedule.found("thread made no progress");
        schedule.leave();
    }
    // One thread alone has nobody to give way to, which is most of what crosses.
    if schedule.living.items.count == 1 or (schedule.is_checking and own.index == 0) {
        return;
    }
    if schedule.crossing >= schedule.stretch_end {
        schedule.world.quietly(fn[schedule]() { schedule.stretch_begin(); });
    }
    for change in schedule.changes.items {
        if *change == schedule.crossing {
            own.fall_behind(schedule);
        }
    }
    if own.turn_steps >= schedule.options.turn_crossings_max {
        own.turn_steps = 0;
        own.fall_behind(schedule);
    }
    if let .some(next) := schedule.pick() {
        schedule.hand_over(own, next);
    }
};

/// A look keeps its turn whatever it asks for, `thread.looking`, or the run would hang on whether somebody looks. What it
/// waits for never comes then: another thread stands still with the lock, and the run ends and says so.
const Schedule.look_keep := fn(schedule: *mut Schedule) {
    let own := schedule.running();
    own.look_waits += 1;
    if own.look_waits > LOOK_WAITS_MAX {
        own.stack = error.Stack.capture();
        schedule.found("a look at the program waits for another thread, which gets no turn meanwhile");
        schedule.leave();
    }
};

/// Waits for `wake(key)` or for the moment `until`, and returns whether it was woken. In a look it returns at once.
pub const Schedule.block := fn(schedule: *mut Schedule, key: u64, until: ?u64) -> b8 {
    if worlds.is_unfelt() {
        schedule.look_keep();
        return true;
    }
    let own := schedule.running();
    if own.is_ending {
        schedule.leave();
    }
    own.state = .blocked;
    own.key = key;
    own.until = until;
    own.was_woken = false;
    own.blocked_at = schedule.crossing;
    // Only a run that keeps its timeline reports where each thread waits, which costs a walk of the frames per block.
    if schedule.world.timeline.is_kept {
        own.stack = error.Stack.capture();
    }
    own.record = context.thread.record;
    schedule.pick_forget();
    schedule.hand_over(own, schedule.pick_waiting());
    return own.was_woken;
};

pub const Schedule.sleep := fn(schedule: *mut Schedule, nanoseconds: u64) {
    if nanoseconds == 0 {
        schedule.give_way();
        return;
    }
    _ = schedule.block(0, .some(math.add_saturate(schedule.world.time.elapsed, nanoseconds)));
};

/// Wakes up to `count` of those that wait for `key`, in a drawn order, since no system promises one. One pass over the
/// threads finds them; each round draws one of those left by the reservoir of the order they stand in, one draw for
/// each waiter after the first, so that a seed stored before replays the same schedule.
pub const Schedule.wake := fn(schedule: *mut Schedule, key: u64, count: u32)
requires key != 0
{
    schedule.waiters.clear();
    for entry in schedule.living.items {
        if entry.state == .blocked and entry.key == key {
            worlds.kept(schedule.waiters.push(*entry));
        }
    }
    let found := schedule.waiters.items.count;
    if found == 0 {
        return;
    }
    for _ in 0 .. math.min(u64.(count), found) {
        let waiters := schedule.waiters.items;
        let mut chosen: u64 = 0;
        for waiting in 2 ..= u32.(waiters.count) {
            if schedule.world.jitter.below(waiting) == 0 {
                chosen = u64.(waiting) - 1;
            }
        }
        let next := schedule.waiters.remove(chosen);
        next.state = .ready;
        next.was_woken = true;
        // The system's own lock around the wait hands over what the waker had seen.
        next.view.join(&schedule.running().view);
    }
    schedule.pick_forget();
};

/// Falls behind every other thread. With nobody else ready, time moves on towards the next timer.
const Schedule.give_way := fn(schedule: *mut Schedule) {
    if worlds.is_unfelt() {
        schedule.look_keep();
        return;
    }
    let own := schedule.running();
    own.fall_behind(schedule);
    let mut has_other := false;
    for entry in schedule.living.items {
        has_other = has_other or (entry.state == .ready and entry.index != own.index);
    }
    if not has_other and let .some(moment) := schedule.timer_next() {
        let bits_taken := math.min(YIELD_BITS_MIN + own.yields, YIELD_BITS_MAX);
        own.yields += 1;
        schedule.time_reach(math.min(moment, schedule.world.time.elapsed + (u64.(1) << bits_taken)));
    }
    schedule.step();
};

// The table.

pub const table_of := fn(world: *mut worlds.World) -> thread.Table {
    return .{
        start = thread_start,
        join = thread_join,
        detach = thread_detach,
        wait = thread_wait,
        wake = thread_wake,
        yield = thread_yield,
        cross = thread_cross,
        number = thread.number_next,
        records = .some(&mut world.records),
        inner = .some(world.schedule.inner),
        state = .some(meta.any(world)),
        is_simulated = true,
    };
};

const world_of := fn(table: *mut thread.Table) -> *mut worlds.World {
    return worlds.state_of(worlds.World, table.state);
};

const thread_start := fn(table: *mut thread.Table, begun: *mut thread.Start) -> Result(u64, thread.Refused) {
    let world := world_of(table);
    if world.cross(.thread_start, begun.name) == .some(.thread_refused) {
        return .error(.refused(code.WOULD_BLOCK));
    }
    return world.quietly(fn[world, begun]() world.schedule.start(begun));
};

/// The real thread runs a body of the schedule's own, which waits for its first turn before the program's begins.
const Schedule.start := fn(schedule: *mut Schedule, begun: *mut thread.Start) -> Result(u64, thread.Refused) {
    let world := schedule.world;
    let parent := schedule.running();
    let entry := worlds.kept(schedule.add(begun.name));
    schedule.visibility.thread_start(&parent.view, &mut entry.view, entry.slot);
    entry.begun = .some(begun);
    entry.allocator = begun.allocator;
    let body := fn[schedule, entry]() { schedule.thread_run(entry); };
    let outer := worlds.kept(world.memory.push_uninitialized(thread.Start, 1)).start;
    *outer = .{
        index = begun.index,
        name = begun.name,
        record = begun.record,
        context = begun.context,
        allocator = begun.allocator,
        body = worlds.kept(meta.clone_deep(&body, &mut world.memory)),
        stack_bytes = begun.stack_bytes,
        is_carrier = true,
    };
    outer.context.threads = schedule.inner;
    let around := &context.simulated;
    outer.context.simulated = .{ host = around.host, program = around.program, directory = around.directory };
    switch schedule.inner.start(outer) {
        case .value(handle): {
            entry.handle = .some(handle);
            schedule.world.happened(
                .thread,
                fn[entry](memory) arena.print(memory, f"{entry.name} {entry.index} starts on host {entry.host}"),
            );
            return entry.index;
        };
        case .error(.refused(number)): {
            _ = schedule.threads.pop();
            _ = schedule.living.pop();
            schedule.pick_forget();
            worlds.kept(schedule.slots_free.push(entry.slot));
            return .error(.refused(number));
        };
    }
};

const Schedule.thread_run := fn(schedule: *mut Schedule, own: *mut Simulated) {
    let .some(begun) := own.begun else {
        unreachable("a started thread has what it was started with");
    };
    // A trap ends this run and not the process, and the first thread tells of it.
    let trapped := property.bounded(
        fn[schedule, own, begun]() {
            schedule.park(own);
            if own.is_ending {
                // It never had a turn.
                schedule.leave();
            }
            with context.threads = begun.context.threads {
                begun.run();
            }
        },
    );
    with context.simulated.is_inside = true {
        schedule.thread_ended(own, begun, trapped);
    }
};

/// The thread has run for the last time but for giving the baton on.
const Schedule.thread_ended := fn(
    schedule: *mut Schedule,
    own: *mut Simulated,
    begun: *mut thread.Start,
    trapped: ?meta.Trap,
) {
    if let .some(trap) := trapped {
        own.state = .dead;
        if not own.is_ending {
            schedule.end_with(.failed(trapped_from(schedule.world, &trap, own.name)));
        }
        // What `Start.run` does at its end, which it did not get to.
        arena.scratch_release();
        begun.record.is_finished.store(true, .release);
        if let .some(temporary) := begun.temporary {
            temporary.destroy();
        }
        begun.temporary = .none;
    } else {
        own.state = .finished;
    }
    schedule.wake(meta.address(own), u32.maximum);
    schedule.living.retain(fn[own](entry) not meta.same(*entry, own));
    schedule.pick_forget();
    worlds.kept(schedule.slots_free.push(own.slot));
    schedule.world.happened(.thread, fn[own](memory) arena.print(memory, f"{own.name} {own.index} is {own.state}"));
    let next := if let .some(ending) := schedule.ended_by { ending } else { schedule.pick_waiting() };
    schedule.give(own, next);
};

/// A handle is good for one `join` or one `detach`.
const Schedule.claim := fn(schedule: *mut Schedule, handle: u64) -> Result(*mut Simulated, thread.Refused) {
    if handle == 0 or handle >= schedule.threads.items.count or schedule.threads.items[handle].is_claimed {
        return .error(.refused(code.INVALID));
    }
    let entry := schedule.threads.items[handle];
    entry.is_claimed = true;
    return entry;
};

const thread_join := fn(table: *mut thread.Table, handle: u64) -> Result(void, thread.Refused) {
    let schedule := &mut world_of(table).schedule;
    schedule.step();
    let ended := schedule.claim(handle)!;
    let own := schedule.running();
    own.joins = .some(ended);
    ended.is_awaited = true;
    while ended.state == .ready or ended.state == .blocked limit none {
        _ = schedule.block(meta.address(ended), .none);
    }
    // From here to the end of `Thread.join` nobody else has a turn, but for the crossings of a recording.
    own.joins = .none;
    ended.is_awaited = false;
    own.view.join(&ended.view);
    // It has had its last turn, so the real wait is short.
    let inner := schedule.inner;
    if let .some(handle) := ended.handle {
        ended.handle = .none;
        with context.threads = inner {
            inner.join(handle)!;
        }
    }
    ended.unlist();
    ended.is_joined = true;
};

const thread_detach := fn(table: *mut thread.Table, handle: u64) -> Result(void, thread.Refused) {
    let schedule := &mut world_of(table).schedule;
    schedule.step();
    // The real one stays to be joined, since nothing of the run may outlive its memory.
    schedule.claim(handle)!.is_abandoned = true;
};

const thread_wait := fn(
    table: *mut thread.Table,
    word: *atomic.Atomic(u32),
    expected: u32,
    timeout_nanoseconds: ?u64,
) -> b8 {
    let world := world_of(table);
    if world.cross(.thread_wait, context.thread.name) == .some(.wakes_early) {
        return true;
    }
    // Only the holder of the baton runs, so nothing comes between this look at the word and the wait.
    if word.value != expected {
        return true;
    }
    let until: ?u64 = if let .some(nanoseconds) := timeout_nanoseconds {
        .some(math.add_saturate(world.time.elapsed, nanoseconds))
    } else {
        .none
    };
    return world.schedule.block(meta.address(word), until);
};

const thread_wake := fn(table: *mut thread.Table, word: *atomic.Atomic(u32), count: u32) {
    let schedule := &mut world_of(table).schedule;
    schedule.step();
    schedule.wake(meta.address(word), count);
};

const thread_yield := fn(table: *mut thread.Table) {
    world_of(table).schedule.give_way();
};

const thread_cross := fn(table: *mut thread.Table, crossing: thread.Crossing) -> thread.Decision {
    if worlds.is_unfelt() {
        return .proceeds;
    }
    let world := world_of(table);
    let schedule := &mut world.schedule;
    schedule.step();
    let share := schedule.options.spurious_share;
    if crossing.kind == .compare_exchange_weak and share > 0 and world.jitter.below(share) == 0 {
        world.happened(.memory, fn(_) .value("a weak exchange fails for nothing"));
        return .fails;
    }
    if not schedule.has_older_loads {
        return .proceeds;
    }
    let own := schedule.running();
    let wants_older := world.jitter.below(OLDER_SHARE) == 0;
    let took_older := world.quietly(
        fn[schedule, own, crossing, wants_older]() worlds.kept(
            schedule.visibility.crossed(&mut own.view, own.slot, &crossing, wants_older, &mut schedule.world.jitter),
        ),
    );
    if not took_older {
        return .proceeds;
    }
    world.happened(
        .memory,
        fn[crossing](memory) arena.print(memory, f"a load with {crossing.ordering} reads an older value"),
    );
    return .older;
};
