//! What Windows refuses a call with, for the files beside this one and the platform modules over them, and the text its
//! calls take.
scope code;

const arena := scope "std/arena";
const codes := scope "std/os/code";
const convert := scope "std/convert";
const text := scope "std/text";

pub const Refused := codes.Refused;

pub const INVALID_FUNCTION: s32 = 1;
pub const FILE_NOT_FOUND: s32 = 2;
pub const PATH_NOT_FOUND: s32 = 3;
pub const TOO_MANY_OPEN_FILES: s32 = 4;
pub const ACCESS_DENIED: s32 = 5;
pub const INVALID_HANDLE: s32 = 6;
pub const NOT_ENOUGH_MEMORY: s32 = 8;
pub const INVALID_DRIVE: s32 = 15;
pub const OTHER_DEVICE: s32 = 17;
pub const NO_MORE_FILES: s32 = 18;
pub const WRITE_PROTECTED: s32 = 19;
pub const NOT_READY: s32 = 21;
pub const SHARING_VIOLATION: s32 = 32;
pub const LOCK_VIOLATION: s32 = 33;
pub const END_OF_FILE: s32 = 38;
pub const HANDLE_DISK_FULL: s32 = 39;
pub const NOT_SUPPORTED: s32 = 50;
pub const FILE_EXISTS: s32 = 80;
pub const INVALID_PARAMETER: s32 = 87;
pub const BROKEN_PIPE: s32 = 109;
pub const DISK_FULL: s32 = 112;
pub const BUFFER_TOO_SMALL: s32 = 122;
pub const INVALID_NAME: s32 = 123;
pub const SEEK_ON_DEVICE: s32 = 132;
pub const NOT_EMPTY: s32 = 145;
pub const NOT_LOCKED: s32 = 158;
pub const ALREADY_EXISTS: s32 = 183;
pub const NOT_A_PROGRAM: s32 = 193;
pub const NAME_TOO_LONG: s32 = 206;
pub const PIPE_BUSY: s32 = 231;
pub const NO_DATA: s32 = 232;
pub const PIPE_NOT_CONNECTED: s32 = 233;
pub const NOT_DIRECTORY: s32 = 267;
pub const PIPE_CONNECTED: s32 = 535;
pub const PIPE_LISTENING: s32 = 536;
pub const NEEDS_ELEVATION: s32 = 740;
pub const NOT_COMPLETE: s32 = 996;
pub const PENDING: s32 = 997;
pub const NO_UNICODE_TRANSLATION: s32 = 1113;
pub const DEVICE_FAILED: s32 = 1117;
pub const NOT_FOUND: s32 = 1168;
pub const QUOTA: s32 = 1295;
pub const PRIVILEGE_NOT_HELD: s32 = 1314;
pub const COMMIT_LIMIT: s32 = 1455;
pub const TIMED_OUT: s32 = 1460;
pub const CANNOT_RESOLVE_NAME: s32 = 1921;
pub const NOT_A_LINK: s32 = 4390;

/// The groups `std/os/code` asks for.
pub const MISSING: s32[_] = .{ FILE_NOT_FOUND, PATH_NOT_FOUND, INVALID_DRIVE, NOT_DIRECTORY };
pub const TAKEN: s32[_] = .{ FILE_EXISTS, ALREADY_EXISTS };
pub const FULL: s32[_] = .{ HANDLE_DISK_FULL, DISK_FULL, QUOTA };
/// What a file system answers to a question that came after it was written.
pub const UNKNOWN_CALL: s32[_] = .{ INVALID_FUNCTION, NOT_SUPPORTED, INVALID_PARAMETER };

/// What a call that opens something answers on failure.
pub const HANDLE_NONE: u64 = u64.maximum;

@c_import(.{ library = "kernel32", symbol = "GetLastError" })
const get_last_error: fn() -> u32;

/// The number the last failed call of this thread left.
pub const last := fn() -> s32 {
    return convert.saturate(s32, get_last_error());
};

/// `result` of a call that answers zero on failure.
pub const done := fn(result: s32) -> Result(void, Refused) {
    if result == 0 {
        return .error(.refused(last()));
    }
};

/// `handle` of a call that opens something.
pub const opened := fn(handle: u64) -> Result(u64, Refused) {
    if handle == HANDLE_NONE {
        return .error(.refused(last()));
    }
    return handle;
};

/// `result` of a push as this module's.
pub const pushed := fn(result: Result($T, arena.OutOfMemory)) -> Result(T, Refused) {
    return switch result {
        case .value(value): { .value(value) };
        case .error(.out_of_memory): { .error(.refused(NOT_ENOUGH_MEMORY)) };
    };
};

/// What `number` says, for a log line.
pub const reason := fn(number: s32) -> String {
    return switch number {
        case INVALID_FUNCTION: { "not offered by this file system" };
        case FILE_NOT_FOUND: { "no such file" };
        case PATH_NOT_FOUND: { "no such directory" };
        case TOO_MANY_OPEN_FILES: { "too many files open" };
        case ACCESS_DENIED: { "permission denied" };
        case INVALID_HANDLE: { "not an open handle" };
        case NOT_ENOUGH_MEMORY: { "out of memory" };
        case INVALID_DRIVE: { "no such drive" };
        case OTHER_DEVICE: { "on another file system" };
        case WRITE_PROTECTED: { "write protected" };
        case NOT_READY: { "the device is not ready" };
        case SHARING_VIOLATION: { "in use by another program" };
        case LOCK_VIOLATION: { "locked by another program" };
        case END_OF_FILE: { "at the end of the file" };
        case HANDLE_DISK_FULL, DISK_FULL: { "no space left" };
        case NOT_SUPPORTED: { "not supported here" };
        case FILE_EXISTS, ALREADY_EXISTS: { "already there" };
        case INVALID_PARAMETER: { "invalid argument" };
        case BROKEN_PIPE, NO_DATA, PIPE_NOT_CONNECTED: { "nobody is at the other end of the pipe" };
        case BUFFER_TOO_SMALL: { "the answer does not fit" };
        case INVALID_NAME: { "not a name Windows allows" };
        case SEEK_ON_DEVICE: { "a device has no position" };
        case NOT_EMPTY: { "directory not empty" };
        case NOT_LOCKED: { "not locked" };
        case NOT_A_PROGRAM: { "not a program" };
        case NAME_TOO_LONG: { "name too long" };
        case PIPE_BUSY: { "the pipe is taken" };
        case NOT_DIRECTORY: { "not a directory" };
        case NEEDS_ELEVATION: { "only an administrator may start it" };
        case NO_UNICODE_TRANSLATION: { "a name that is not Unicode" };
        case DEVICE_FAILED: { "input or output failed" };
        case NOT_FOUND: { "not found" };
        case QUOTA: { "quota used up" };
        case PRIVILEGE_NOT_HELD: { "this user may not do that, links need developer mode or an administrator" };
        case COMMIT_LIMIT: { "the page file is used up" };
        case TIMED_OUT: { "timed out" };
        case CANNOT_RESOLVE_NAME: { "too many links or levels" };
        case NOT_A_LINK: { "not a link" };
        case _: { "refused by the system" };
    };
};

/// Writes `value` as the UTF-16 the calls take, a zero behind it, and returns its length without that zero; `.none`
/// when it does not fit.
pub const wide_write := fn(value: String, into: Slice(*mut u16)) -> ?u64 {
    let mut rest := value.bytes();
    let mut count: u64 = 0;
    while rest.count > 0 limit iterations value.count {
        let .character(.{ value as character, count as used }) := text.decode(rest) else {
            unreachable("a string holds whole characters");
        };
        rest = rest[used..];
        let number := character.value();
        if number < 0x10000 {
            if count + 1 >= into.count {
                return .none;
            }
            into[count] = convert.exact(u16, number);
            count += 1;
        } else {
            if count + 2 >= into.count {
                return .none;
            }
            into[count] = convert.exact(u16, 0xD800 + ((number - 0x10000) >> 10));
            into[count + 1] = convert.exact(u16, 0xDC00 + ((number - 0x10000) & 0x3FF));
            count += 2;
        }
    }
    if count == into.count {
        return .none;
    }
    into[count] = 0;
    return .some(count);
};

/// `value` as `wide_write` writes it, with its zero not counted, in `memory`.
pub const wide := fn(memory: *mut arena.Arena, value: String) -> Result(Slice(*mut u16), Refused) {
    // No character takes more units than it has bytes.
    let units := pushed(memory.push_uninitialized(u16, value.count + 1))!;
    let .some(count) := wide_write(value, units) else {
        unreachable("a character has no more units than bytes");
    };
    return units[..count];
};

/// The number at `position`, which moves past it. Half a pair, which a name of Windows may hold, stands for itself.
const wide_next := fn(units: Slice(*u16), position: *mut u64) -> u32 {
    let first: u32 = units[*position];
    *position += 1;
    if first >= 0xD800 and first < 0xDC00 and *position < units.count {
        let second: u32 = units[*position];
        if second >= 0xDC00 and second < 0xE000 {
            *position += 1;
            return 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
        }
    }
    return first;
};

/// UTF-16 units as bytes in `memory`. They are UTF-8 unless a unit is half a pair: that one becomes the three bytes its
/// number would have, which no UTF-8 holds, so `text.from_utf8` refuses them and two names never become one.
pub const wide_bytes := fn(memory: *mut arena.Arena, units: Slice(*u16)) -> Result(Slice(*mut u8), Refused) {
    let bytes := pushed(memory.push_uninitialized(u8, wide_bytes_count(units)))!;
    let mut position: u64 = 0;
    let mut count: u64 = 0;
    while position < units.count limit iterations units.count {
        let number := wide_next(units, &mut position);
        if let .some(character) := char.from(number) {
            let encoded := text.encode(character);
            for index in 0 .. encoded.count {
                bytes[count + index] = encoded.bytes[index];
            }
            count += encoded.count;
        } else {
            bytes[count] = convert.exact(u8, 0xE0 | (number >> 12));
            bytes[count + 1] = convert.exact(u8, 0x80 | ((number >> 6) & 0x3F));
            bytes[count + 2] = convert.exact(u8, 0x80 | (number & 0x3F));
            count += 3;
        }
    }
    return bytes;
};

/// How many bytes `wide_bytes` writes for `units`, so that it takes exactly that much of its arena.
const wide_bytes_count := fn(units: Slice(*u16)) -> u64 {
    let mut position: u64 = 0;
    let mut count: u64 = 0;
    while position < units.count limit iterations units.count {
        let number := wide_next(units, &mut position);
        count += if let .some(character) := char.from(number) { text.encode(character).count } else { 3 };
    }
    return count;
};

/// Writes UTF-16 units as UTF-8 into `into`, U+FFFD for half a pair, and returns the bytes of the whole characters that
/// fit.
pub const wide_read := fn(units: Slice(*u16), into: Slice(*mut u8)) -> u64 {
    let mut position: u64 = 0;
    let mut count: u64 = 0;
    while position < units.count limit iterations units.count {
        let encoded := text.encode(char.from(wide_next(units, &mut position)).or('\u{FFFD}'));
        if count + encoded.count > into.count {
            break;
        }
        for index in 0 .. encoded.count {
            into[count + index] = encoded.bytes[index];
        }
        count += encoded.count;
    }
    return count;
};
