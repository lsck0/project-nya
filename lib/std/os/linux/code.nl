//! What Linux refuses a call with, for the files beside this one and the platform modules over them.
scope code;

const build := scope "std/build";
const convert := scope "std/convert";
const codes := scope "std/os/code";

pub const Refused := codes.Refused;

pub const NOT_PERMITTED: s32 = 1;
pub const NO_ENTRY: s32 = 2;
pub const NO_PROCESS: s32 = 3;
pub const INTERRUPTED: s32 = 4;
pub const INPUT_OUTPUT: s32 = 5;
pub const BAD_DESCRIPTOR: s32 = 9;
pub const NO_CHILD: s32 = 10;
pub const WOULD_BLOCK: s32 = 11;
pub const NO_MEMORY: s32 = 12;
pub const DENIED: s32 = 13;
pub const BUSY: s32 = 16;
pub const EXISTS: s32 = 17;
pub const OTHER_DEVICE: s32 = 18;
pub const NO_DEVICE: s32 = 19;
pub const NOT_DIRECTORY: s32 = 20;
pub const IS_DIRECTORY: s32 = 21;
pub const INVALID: s32 = 22;
pub const FILES_SYSTEM: s32 = 23;
pub const FILES_PROCESS: s32 = 24;
pub const FILE_TOO_LARGE: s32 = 27;
pub const NO_SPACE: s32 = 28;
pub const READ_ONLY: s32 = 30;
pub const BROKEN_PIPE: s32 = 32;
pub const NAME_TOO_LONG: s32 = 36;
pub const NO_SUCH_CALL: s32 = 38;
pub const NOT_EMPTY: s32 = 39;
pub const LINK_LOOP: s32 = 40;
pub const ILLEGAL_SEQUENCE: s32 = 84;
pub const NOT_SUPPORTED: s32 = 95;
pub const QUOTA: s32 = 122;

@c_import(.{ library = "c", symbol = "__errno_location" })
const location_libc: fn() -> *mut s32;

@c_import(.{ library = "c", symbol = "__errno" })
const location_bionic: fn() -> *mut s32;

const location := fn() -> *mut s32 {
    return if build.target.os == .android { location_bionic() } else { location_libc() };
};

/// The number the last failed call of this thread left.
pub const last := fn() -> s32 {
    return *location();
};

/// Before a call that reports a failure only through the number.
pub const clear := fn() {
    *location() = 0;
};

/// `result` of a call that answers -1 on failure and nothing of use otherwise.
pub const done := fn(result: s32) -> Result(void, Refused) {
    if result < 0 {
        return .error(.refused(last()));
    }
};

/// `result` of a call that answers -1 on failure and a count otherwise.
pub const counted := fn(result: s64) -> Result(u64, Refused) {
    if result < 0 {
        return .error(.refused(last()));
    }
    return convert.exact(u64, result);
};

/// `result` of a call that answers -1 on failure and a descriptor otherwise.
pub const descriptor := fn(result: s32) -> Result(s32, Refused) {
    if result < 0 {
        return .error(.refused(last()));
    }
    return result;
};

/// What `number` says, for a log line.
pub const reason := fn(number: s32) -> String {
    return switch number {
        case NOT_PERMITTED: { "not permitted" };
        case NO_ENTRY: { "no such file" };
        case NO_PROCESS: { "no such process" };
        case INTERRUPTED: { "interrupted by a signal" };
        case INPUT_OUTPUT: { "input or output failed" };
        case NO_CHILD: { "no such child" };
        case WOULD_BLOCK: { "not ready, or no more processes allowed" };
        case NO_MEMORY: { "out of memory" };
        case DENIED: { "permission denied" };
        case BUSY: { "in use" };
        case EXISTS: { "already there" };
        case OTHER_DEVICE: { "on another file system" };
        case NO_DEVICE: { "no such device" };
        case NOT_DIRECTORY: { "not a directory" };
        case IS_DIRECTORY: { "a directory" };
        case INVALID: { "invalid argument" };
        case FILES_SYSTEM: { "the system has too many files open" };
        case FILES_PROCESS: { "this process has too many files open" };
        case FILE_TOO_LARGE: { "file too large" };
        case NO_SPACE: { "no space left" };
        case READ_ONLY: { "read-only file system" };
        case BROKEN_PIPE: { "nobody reads the pipe" };
        case NAME_TOO_LONG: { "name too long" };
        case NO_SUCH_CALL: { "not offered by this kernel" };
        case NOT_EMPTY: { "directory not empty" };
        case LINK_LOOP: { "too many links or levels" };
        case ILLEGAL_SEQUENCE: { "a name that is not UTF-8" };
        case NOT_SUPPORTED: { "not supported here" };
        case QUOTA: { "quota used up" };
        case _: { "refused by the system" };
    };
};
