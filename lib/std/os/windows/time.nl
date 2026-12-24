//! The clocks Windows has, in nanoseconds, and the wait on them. `std/clock` is the module over them.
scope time;

const convert := scope "std/convert";
const math := scope "std/math";

/// A `FILETIME` counts these, 100 nanoseconds each.
pub const INTERVAL_NANOSECONDS: u64 = 100;
/// From 1601, where a `FILETIME` starts, to the Unix epoch.
pub const EPOCH_INTERVALS: u64 = 116444736000000000;
const NANOSECONDS_PER_MILLISECOND: u64 = 1000000;

/// `Sleep` takes the largest number for no end.
const SLEEP_MILLISECONDS_MAX: u64 = 0xFFFFFFFE;

@c_layout
pub const FileTime := struct {
    low: u32 = 0;
    high: u32 = 0;
};

@c_import(.{ library = "kernel32", symbol = "GetSystemTimePreciseAsFileTime" })
const get_system_time_precise_as_file_time: fn(out: *mut FileTime);

@c_import(.{ library = "kernel32", symbol = "GetSystemTimeAsFileTime" })
const get_system_time_as_file_time: fn(out: *mut FileTime);

@c_import(.{ library = "mincore", symbol = "QueryUnbiasedInterruptTimePrecise" })
const query_unbiased_interrupt_time_precise: fn(out: *mut u64);

@c_import(.{ library = "kernel32", symbol = "GetCurrentThread" })
const get_current_thread: fn() -> u64;

@c_import(.{ library = "kernel32", symbol = "GetThreadTimes" })
const get_thread_times: fn(
    thread: u64,
    created: *mut FileTime,
    exited: *mut FileTime,
    kernel: *mut FileTime,
    user: *mut FileTime,
) -> s32;

@c_import(.{ library = "kernel32", symbol = "Sleep" })
const sleep: fn(milliseconds: u32);

pub const intervals := fn(moment: *FileTime) -> u64 {
    return (u64.(moment.high) << 32) | moment.low;
};

const wall_of := fn(moment: *FileTime) -> s64 {
    let since_epoch := convert.exact(s64, intervals(moment)) - convert.exact(s64, EPOCH_INTERVALS);
    return since_epoch * convert.exact(s64, INTERVAL_NANOSECONDS);
};

/// Since the Unix epoch, following the system clock, so it can jump either way.
pub const wall := fn() -> s64 {
    let mut moment: FileTime = .{};
    get_system_time_precise_as_file_time(&mut moment);
    return wall_of(&moment);
};

/// The system clock as of its last tick, some 15 milliseconds apart.
pub const wall_coarse := fn() -> s64 {
    let mut moment: FileTime = .{};
    get_system_time_as_file_time(&mut moment);
    return wall_of(&moment);
};

/// From a zero that differs per boot, never backwards, still while the machine is suspended, as Linux's is. The
/// performance counter goes on then.
pub const monotonic := fn() -> s64 {
    let mut intervals_passed: u64 = 0;
    query_unbiased_interrupt_time_precise(&mut intervals_passed);
    return convert.exact(s64, intervals_passed * INTERVAL_NANOSECONDS);
};

/// The processor time the calling thread has used, in steps of the scheduler's tick.
pub const thread_processor := fn() -> s64 {
    let mut created: FileTime = .{};
    let mut exited: FileTime = .{};
    let mut kernel: FileTime = .{};
    let mut user: FileTime = .{};
    let is_asked := get_thread_times(get_current_thread(), &mut created, &mut exited, &mut kernel, &mut user) != 0;
    assert is_asked;
    return convert.exact(s64, (intervals(&kernel) + intervals(&user)) * INTERVAL_NANOSECONDS);
};

/// Waits at least `nanoseconds`, rounded up to the scheduler's tick; zero gives up the rest of the time slice.
pub const sleep := fn(nanoseconds: u64) {
    let mut left := math.div_ceil(nanoseconds, NANOSECONDS_PER_MILLISECOND);
    loop limit none {
        let step := math.min(left, SLEEP_MILLISECONDS_MAX);
        sleep(convert.exact(u32, step));
        left -= step;
        if left == 0 {
            return;
        }
    }
};
