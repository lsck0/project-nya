//! Times as tokens and rows hold them: whole seconds since 1970.
scope moment;

const convert := scope "std/convert";
const time := scope "std/time";

const NANOSECONDS_PER_SECOND: u64 = 1000000000;

/// The last second a `time.Instant` holds, in the year 2262.
const SECONDS_MAX: u64 = 9223372036;

/// 0 before 1970.
pub const seconds := fn(at: time.Instant) -> u64 {
    if at < time.EPOCH {
        return 0;
    }
    return convert.exact(u64, (at - time.EPOCH).nanoseconds()) / NANOSECONDS_PER_SECOND;
};

/// `.none` for a count past what an `Instant` holds, which a client may well have written.
pub const instant := fn(count: u64) -> ?time.Instant {
    if count > SECONDS_MAX {
        return .none;
    }
    return time.EPOCH + time.seconds(convert.exact(s64, count));
};
