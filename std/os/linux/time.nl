//! The clocks Linux has, in nanoseconds, and the wait on them. `std/clock` is the module over them.
scope time;

const code := scope "std/os/linux/code";
const convert := scope "std/convert";

const REALTIME: s32 = 0;
const MONOTONIC: s32 = 1;
const THREAD_PROCESSOR: s32 = 3;
const REALTIME_COARSE: s32 = 5;

const NANOSECONDS_PER_SECOND: u64 = 1000000000;

@c_layout
pub const Moment := struct {
    seconds: s64 = 0;
    nanoseconds: s64 = 0;
};

@c_import(.{ library = "c" })
const clock_gettime: fn(clock: s32, moment: *mut Moment) -> s32;

@c_import(.{ library = "c" })
const nanosleep: fn(request: *Moment, remaining: ?*mut Moment) -> s32;

const clock_read := fn(clock: s32) -> s64 {
    let mut moment: Moment = .{};
    // The clocks named above exist on every kernel, and `moment` is this frame's, so the call has nothing to refuse.
    let answer := clock_gettime(clock, &mut moment);
    assert answer == 0;
    return moment.seconds * 1000000000 + moment.nanoseconds;
};

/// Since the Unix epoch, following the system clock, so it can jump either way.
pub const wall := fn() -> s64 {
    return clock_read(REALTIME);
};

/// The system clock as of its last tick, the one a file system dates a write with, so it is never after the date of a
/// write that follows it.
pub const wall_coarse := fn() -> s64 {
    return clock_read(REALTIME_COARSE);
};

/// From a zero that differs per boot, never backwards. It stands still while the machine is suspended.
pub const monotonic := fn() -> s64 {
    return clock_read(MONOTONIC);
};

/// The processor time the calling thread has used, in the kernel and outside it.
pub const thread_processor := fn() -> s64 {
    return clock_read(THREAD_PROCESSOR);
};

/// Waits at least `nanoseconds`; zero gives up the rest of the time slice.
pub const sleep := fn(nanoseconds: u64) {
    let mut moment: Moment = .{
        seconds = convert.exact(s64, nanoseconds / NANOSECONDS_PER_SECOND),
        nanoseconds = convert.exact(s64, nanoseconds % NANOSECONDS_PER_SECOND),
    };
    let mut remaining := moment;
    // A signal cuts the wait short, and the kernel hands back what was left of it.
    while nanosleep(&moment, &mut remaining) != 0 and code.last() == code.INTERRUPTED limit none {
        moment = remaining;
    }
};
