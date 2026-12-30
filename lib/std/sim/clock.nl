//! Simulated time. It moves by a drawn step at each crossing, and to the next timer once every thread waits. Each host has
//! a monotonic clock, which starts again when the host does, and a wall clock, which only a fault sets, R-314.
//!
//! ```nya
//! let mut clock := sim.clock(.{ start = time.EPOCH });
//! with context.clock = &mut clock.table {
//!     clock.advance(time.seconds(30));
//!     assert session.is_expired(context.clock.now());
//! }
//! ```
scope clock;

const clocks := scope "std/clock";
const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";
const thread := scope "std/thread";
const time := scope "std/time";
const worlds := scope "std/sim/world";

/// How often `now_coarse` ticks, as Linux's does at 250 Hz.
const TICK_NANOSECONDS: u64 = 4000000;

const JUMP_BACK_NANOSECONDS_MAX: u64 = 3600000000000;
const JUMP_FORWARD_NANOSECONDS_MAX: u64 = 86400000000000;

const LATE_NANOSECONDS_MAX: u64 = 100000000;

/// 2026-01-01T00:00:00Z.
pub const START: time.Instant = time.EPOCH + time.seconds(1767225600);

pub const Time := struct {
    /// Nanoseconds since the simulation began.
    elapsed: u64 = 0;
    /// The time of day it began.
    start: time.Instant = START;
    /// What `sim.platform` puts here. A clock alone moves only by `advance` and by sleeps.
    world: ?*mut worlds.World = .none;
};

pub const Time.passed := fn(simulated: *Time) -> time.Duration {
    return time.nanoseconds(convert.saturate(s64, simulated.elapsed));
};

/// The clocks of one host.
pub const HostClock := struct {
    time: *mut Time;
    /// When its monotonic clock was 0.
    booted_at: u64 = 0;
    /// How far faults have set its wall clock forward, below 0 back.
    set_forward: s64 = 0;
};

pub const HostClock.monotonic := fn(own: *HostClock) -> time.Duration {
    return time.nanoseconds(convert.saturate(s64, own.time.elapsed - own.booted_at));
};

pub const HostClock.wall := fn(own: *HostClock) -> time.Instant {
    return own.wall_at(own.time.elapsed);
};

const HostClock.wall_at := fn(own: *HostClock, elapsed: u64) -> time.Instant {
    let since := math.add_saturate(convert.saturate(s64, elapsed), own.set_forward);
    return own.time.start + time.nanoseconds(since);
};

pub const ClockOptions := struct {
    start: time.Instant = START;
};

pub const Clock := struct {
    table: clocks.Table;
    time: *mut Time;
};

/// A clock on its own, which stands still until `advance` or a sleep moves it. Its state is in `context.allocator`.
pub const create := fn(options: ClockOptions = .{}, site: meta.Location = meta.caller()) -> Clock {
    let simulated := worlds.kept(context.allocator.push(Time, site));
    *simulated = .{ start = options.start };
    let own := worlds.kept(context.allocator.push_uninitialized(HostClock, 1, site)).start;
    *own = .{ time = simulated };
    return .{ table = table_of(own), time = simulated };
};

pub const Clock.advance := fn(simulated: *mut Clock, duration: time.Duration)
requires duration.nanoseconds() >= 0
{
    simulated.time.elapsed += convert.exact(u64, duration.nanoseconds());
};

/// The clocks of a host that starts now.
pub const table_of := fn(own: *mut HostClock) -> clocks.Table {
    return .{
        now = clock_now,
        now_coarse = clock_now_coarse,
        monotonic = clock_monotonic,
        thread_processor = clock_thread_processor,
        sleep = clock_sleep,
        started = own.monotonic(),
        state = .some(meta.any(own)),
    };
};

const clock_of := fn(table: *mut clocks.Table) -> *mut HostClock {
    return worlds.state_of(HostClock, table.state);
};

/// Every read lets time pass, so a loop that waits for a moment reaches it.
const HostClock.read := fn(own: *HostClock) {
    if let .some(world) := own.time.world {
        world.schedule.step();
    }
};

const clock_now := fn(table: *mut clocks.Table) -> time.Instant {
    let own := clock_of(table);
    if let .some(world) := own.time.world {
        let set: s64 = switch world.cross(.clock_now, "the wall clock") {
            case .some(.clock_jumps_back): { -convert.exact(s64, world.jitter.range(1 ..= JUMP_BACK_NANOSECONDS_MAX)) };
            case .some(.clock_jumps_forward): { convert.exact(
                s64,
                world.jitter.range(1 ..= JUMP_FORWARD_NANOSECONDS_MAX),
            ) };
            case _: { 0 };
        };
        own.set_forward = math.add_saturate(own.set_forward, set);
    }
    return own.wall();
};

const clock_now_coarse := fn(table: *mut clocks.Table) -> time.Instant {
    let own := clock_of(table);
    own.read();
    return own.wall_at(own.time.elapsed / TICK_NANOSECONDS * TICK_NANOSECONDS);
};

const clock_monotonic := fn(table: *mut clocks.Table) -> time.Duration {
    let own := clock_of(table);
    own.read();
    return own.monotonic();
};

/// What the thread's own crossings took. The time it was held up is another program's.
const clock_thread_processor := fn(table: *mut clocks.Table) -> time.Duration {
    let own := clock_of(table);
    own.read();
    let .some(world) := own.time.world else {
        return own.monotonic();
    };
    return time.nanoseconds(convert.saturate(s64, world.schedule.running().processor));
};

const clock_sleep := fn(table: *mut clocks.Table, duration: time.Duration) {
    let simulated := clock_of(table).time;
    let mut nanoseconds := convert.saturate(u64, duration.nanoseconds());
    let .some(world) := simulated.world else {
        simulated.elapsed += nanoseconds;
        return;
    };
    if world.cross(.clock_sleep, "a sleep") == .some(.sleeps_late) {
        nanoseconds += world.jitter.range(1 ..= LATE_NANOSECONDS_MAX);
    }
    thread.sleeping(fn[world, nanoseconds]() { world.schedule.sleep(nanoseconds); });
};
