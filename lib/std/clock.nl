//! The clocks and the wait on them, R-372. `context.clock` is the program's `Table`: `sim.clock` stands in for it in a
//! simulation, where time moves only as the schedule says, sleeps last no real time, and the wall clock may jump back.
//!
//! ```nya
//! let started := context.clock.elapsed();
//! context.clock.sleep(time.milliseconds(20));
//! log.info("slept", .{ waited = context.clock.elapsed() - started });
//! ```
scope clock;

const build := scope "std/build";
const convert := scope "std/convert";
const linux := scope "std/os/linux/time";
const math := scope "std/math";
const meta := scope "std/meta";
const thread := scope "std/thread";
const time := scope "std/time";
const windows := scope "std/os/windows/time";

/// What `std/clock` asks of a system.
@synchronizes
pub const Table := struct {
    /// The time of day. It follows the system clock, so it can jump either way, and no duration is measured with it.
    now: fn(table: *mut Table) -> time.Instant;
    /// The time of day as of the last tick, the clock a file system dates a write with, so it is never after the date
    /// of a write that follows it.
    now_coarse: fn(table: *mut Table) -> time.Instant;
    /// From a zero that differs per boot, never backwards, still while the machine is suspended.
    monotonic: fn(table: *mut Table) -> time.Duration;
    /// The processor time the calling thread has used, which stands still while it waits.
    thread_processor: fn(table: *mut Table) -> time.Duration;
    /// Waits at least `duration`, and as much longer as the system's scheduler rounds up to. Zero or less gives up the
    /// rest of the time slice.
    sleep: fn(table: *mut Table, duration: time.Duration);
    /// `monotonic` when the program started.
    started: time.Duration = .{};
    /// The table this one wraps.
    inner: ?*mut Table = .none;
    /// What a table that stands in for the system's keeps, as a simulated one of `std/sim`.
    state: ?meta.Any = .none;
};

/// Since the program started, never backwards.
pub const Table.elapsed := fn(table: *mut Table) -> time.Duration {
    return table.monotonic() - table.started;
};

/// The table of the machine the program runs on, which a program starts with in `context.clock`.
pub const system := fn() -> Table {
    return switch build.target.os {
        case .linux, .android: {
            .{
                now = linux_now,
                now_coarse = linux_now_coarse,
                monotonic = linux_monotonic,
                thread_processor = linux_thread_processor,
                sleep = linux_sleep,
                started = time.nanoseconds(linux.monotonic()),
            }
        };
        case .windows: {
            .{
                now = windows_now,
                now_coarse = windows_now_coarse,
                monotonic = windows_monotonic,
                thread_processor = windows_thread_processor,
                sleep = windows_sleep,
                started = time.nanoseconds(windows.monotonic()),
            }
        };
        case .none, .web: { unimplemented("this target has no clock table") };
    };
};

const linux_now := fn(_: *mut Table) -> time.Instant {
    return time.EPOCH + time.nanoseconds(linux.wall());
};

const linux_now_coarse := fn(_: *mut Table) -> time.Instant {
    return time.EPOCH + time.nanoseconds(linux.wall_coarse());
};

const linux_monotonic := fn(_: *mut Table) -> time.Duration {
    return time.nanoseconds(linux.monotonic());
};

const linux_thread_processor := fn(_: *mut Table) -> time.Duration {
    return time.nanoseconds(linux.thread_processor());
};

const linux_sleep := fn(_: *mut Table, duration: time.Duration) {
    let nanoseconds := convert.exact(u64, math.max(duration.nanoseconds(), 0));
    thread.sleeping(fn[nanoseconds]() { linux.sleep(nanoseconds); });
};

const windows_now := fn(_: *mut Table) -> time.Instant {
    return time.EPOCH + time.nanoseconds(windows.wall());
};

const windows_now_coarse := fn(_: *mut Table) -> time.Instant {
    return time.EPOCH + time.nanoseconds(windows.wall_coarse());
};

const windows_monotonic := fn(_: *mut Table) -> time.Duration {
    return time.nanoseconds(windows.monotonic());
};

const windows_thread_processor := fn(_: *mut Table) -> time.Duration {
    return time.nanoseconds(windows.thread_processor());
};

const windows_sleep := fn(_: *mut Table, duration: time.Duration) {
    let nanoseconds := convert.exact(u64, math.max(duration.nanoseconds(), 0));
    thread.sleeping(fn[nanoseconds]() { windows.sleep(nanoseconds); });
};
