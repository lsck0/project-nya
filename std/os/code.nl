//! What a system refuses a call with, under one name for every target. `std/file` and `std/process` ask here what a number
//! means and find here the number for a refusal of their own; the tables of each system are `std/os/linux/code` and
//! `std/os/windows/code`.
scope code;

const build := scope "std/build";
const linux := scope "std/os/linux/code";
const windows := scope "std/os/windows/code";

const IS_WINDOWS: b8 = build.target.os == .windows;

/// The one error of the files of `std/os`: the system's own number.
pub const Refused := union {
    refused: s32;
};

pub const EXISTS: s32 = if IS_WINDOWS { windows.ALREADY_EXISTS } else { linux.EXISTS };
pub const NO_MEMORY: s32 = if IS_WINDOWS { windows.NOT_ENOUGH_MEMORY } else { linux.NO_MEMORY };
/// What only an administrator may do, or nobody on this file system.
pub const NOT_PERMITTED: s32 = if IS_WINDOWS { windows.ACCESS_DENIED } else { linux.NOT_PERMITTED };
pub const DENIED: s32 = if IS_WINDOWS { windows.ACCESS_DENIED } else { linux.DENIED };
pub const INVALID: s32 = if IS_WINDOWS { windows.INVALID_PARAMETER } else { linux.INVALID };
pub const LINK_LOOP: s32 = if IS_WINDOWS { windows.CANNOT_RESOLVE_NAME } else { linux.LINK_LOOP };
pub const NOT_SUPPORTED: s32 = if IS_WINDOWS { windows.NOT_SUPPORTED } else { linux.NOT_SUPPORTED };
pub const INPUT_OUTPUT: s32 = if IS_WINDOWS { windows.DEVICE_FAILED } else { linux.INPUT_OUTPUT };
/// A name that no `String` can hold.
pub const ILLEGAL_SEQUENCE: s32 = if IS_WINDOWS { windows.NO_UNICODE_TRANSLATION } else { linux.ILLEGAL_SEQUENCE };

/// What `number` says, for a log line.
pub const reason := fn(number: s32) -> String {
    return if IS_WINDOWS { windows.reason(number) } else { linux.reason(number) };
};

/// Whether a path names nothing, or runs through something that is no directory.
pub const is_missing := fn(number: s32) -> b8 {
    return if IS_WINDOWS {
        number in windows.MISSING
    } else {
        number == linux.NO_ENTRY or number == linux.NOT_DIRECTORY
    };
};

/// Whether the name is taken.
pub const is_taken := fn(number: s32) -> b8 {
    return if IS_WINDOWS { number in windows.TAKEN } else { number == linux.EXISTS };
};

/// Whether the disk had no room or the user's quota was spent.
pub const is_full := fn(number: s32) -> b8 {
    return if IS_WINDOWS { number in windows.FULL } else { number == linux.NO_SPACE or number == linux.QUOTA };
};

/// Whether a signal cut the call short, which asks for nothing but the same call again. Windows has no such thing.
pub const is_interrupted := fn(number: s32) -> b8 {
    return not IS_WINDOWS and number == linux.INTERRUPTED;
};

/// Whether a write found nobody left who reads the pipe.
pub const is_unread := fn(number: s32) -> b8 {
    return if IS_WINDOWS {
        number == windows.BROKEN_PIPE or number == windows.NO_DATA
    } else {
        number == linux.BROKEN_PIPE
    };
};
