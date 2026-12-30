//! Files and directories as Windows offers them. `std/file` is the module over it.
//!
//! Every path goes to the system whole and in the form that has no limit of 260 characters. A file is opened so that
//! others may read, write, rename and remove it meanwhile, as on every other target, and is renamed and removed through
//! an open handle, so what a link was swapped for in between is never touched in its place.
scope file;

const arena := scope "std/arena";
const code := scope "std/os/windows/code";
const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";
const paths := scope "std/path";
const raw := scope "std/os/raw";
const security := scope "std/os/windows/security";
const time := scope "std/os/windows/time";

/// How deep `tree_remove` goes.
const TREE_DEPTH_MAX: u32 = 256;

/// The longest path the system takes, in units of UTF-16.
const PATH_UNITS_MAX: u64 = 32767;
/// The longest one it takes without the form for long ones, the zero at its end not counted.
const PLAIN_UNITS_MAX: u64 = 259;

/// The units of room the first call of `full_path` gets: what `MAX_PATH` holds, which nearly every path fits.
const FULL_PATH_UNITS_FIRST: u32 = 260;

/// A name another program holds for a moment, as a scanner of new files does, is tried again after 1 ms, 2 ms and so on
/// up to 64 ms, 127 ms in all.
const RENAME_ATTEMPTS_MAX: u32 = 8;
const RENAME_WAIT_NANOSECONDS: u64 = 1000000;

const DELETE: u32 = 0x10000;
const READ_CONTROL: u32 = 0x20000;
const WRITE_LIST: u32 = 0x40000;
const LIST_DIRECTORY: u32 = 1;
const READ_ATTRIBUTES: u32 = 0x80;
const WRITE_ATTRIBUTES: u32 = 0x100;
/// To change who may use a file and whether it is for reading only.
const ACCESS_CHANGE: u32 = READ_CONTROL | WRITE_LIST | READ_ATTRIBUTES | WRITE_ATTRIBUTES;
const GENERIC_READ: u32 = 0x80000000;
const GENERIC_WRITE: u32 = 0x40000000;

/// Others may read and write.
const SHARE_CONTENTS: u32 = 3;
/// And rename and remove.
const SHARE_ALL: u32 = 7;

const CREATE_NEW: u32 = 1;
const OPEN_EXISTING: u32 = 3;
const OPEN_ALWAYS: u32 = 4;

const ATTRIBUTE_READ_ONLY: u32 = 1;
const ATTRIBUTE_DIRECTORY: u32 = 0x10;
const ATTRIBUTE_NORMAL: u32 = 0x80;
const ATTRIBUTE_REPARSE: u32 = 0x400;
const ATTRIBUTES_NONE: u32 = u32.maximum;

/// Lets a call open a directory too.
const FLAG_DIRECTORIES: u32 = 0x2000000;
/// Opens a link and not what it points at.
const FLAG_LINK_ITSELF: u32 = 0x200000;
/// Each change is on the disk when its call returns.
const FLAG_WRITE_THROUGH: u32 = 0x80000000;
/// A path may name another program's pipe, which may then learn who opened it and never act as them.
const FLAG_IDENTIFICATION_ONLY: u32 = 0x110000;

const KIND_DISK: u32 = 1;

/// Set in the tag of a link and of a mount point, which stand for another place, and not in the tag of a file that is
/// compressed or kept in a cloud.
const TAG_STANDS_FOR_ANOTHER: u32 = 0x20000000;
const TAG_LINK: u32 = 0xA000000C;
const TAG_MOUNT: u32 = 0xA0000003;
const TAG_SOCKET: u32 = 0x80000023;
const LINK_READ: u32 = 0x900A8;
const LINK_BYTES_MAX: u64 = 16384;

const INFORMATION_BASIC: s32 = 0;
const INFORMATION_REMOVED: s32 = 4;
const INFORMATION_END: s32 = 6;
const INFORMATION_TAG: s32 = 9;
const INFORMATION_LISTING: s32 = 14;
const INFORMATION_REMOVED_AS: s32 = 21;
const INFORMATION_RENAMED_AS: s32 = 22;

/// The name is free at once, also while others have the file open, and a file for reading only goes too.
const REMOVED_AT_ONCE: u32 = 0x13;
/// A file at the new name goes, also one that is open or for reading only.
const RENAMED_OVER: u32 = 0x43;
/// Where the name stands in what `INFORMATION_RENAMED_AS` takes.
const RENAME_NAME: u64 = 20;

const MOVE_OVER: u32 = 1;
const MOVE_WRITE_THROUGH: u32 = 8;

const LINK_TO_DIRECTORY: u32 = 1;
const LINK_UNPRIVILEGED: u32 = 2;

const LOCK_NOW: u32 = 1;
const LOCK_EXCLUSIVE: u32 = 2;

/// Room for the names of a directory that one call brings, the longest of which takes 578 bytes.
const LISTING_BYTES: u64 = 8192;
/// Where an entry of a listing holds the distance to the next, the bytes of its name and its name.
const LISTING_NAME_BYTES: u64 = 60;
const LISTING_NAME: u64 = 68;

/// The mark in front of a path that has no limit of 260 characters, and the one of a path on a share, which stands in
/// place of the share's own two backslashes.
const VERBATIM := "\\\\?\\";
const VERBATIM_SHARE := "\\\\?\\UNC\\";
const DEVICE := "\\\\.\\";
const SHARE := "\\\\";
/// With `COM` and `LPT` and a digit, the names that are devices in every directory.
const DEVICES: String[_] = .{ "CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$" };
/// What the system writes in front of where a link points.
const INTERNAL := "\\??\\";
const BACKSLASH: u16 = 92;
const SLASH: u16 = 47;
const DOT: u16 = 46;

/// Where a call reads, writes or locks, `OVERLAPPED`.
@c_layout
pub const Place := struct {
    status: u64 = 0;
    moved: u64 = 0;
    offset: u32 = 0;
    offset_high: u32 = 0;
    event: u64 = 0;
};

pub const Place.of := fn(offset: u64) -> Place {
    return .{ offset = convert.truncate(u32, offset), offset_high = convert.exact(u32, offset >> 32) };
};

@c_layout
const HandleInformation := struct {
    attributes: u32 = 0;
    created: time.FileTime = .{};
    accessed: time.FileTime = .{};
    modified: time.FileTime = .{};
    volume: u32 = 0;
    size_high: u32 = 0;
    size_low: u32 = 0;
    link_count: u32 = 0;
    index_high: u32 = 0;
    index_low: u32 = 0;
};

@c_layout
const TagInformation := struct {
    attributes: u32 = 0;
    tag: u32 = 0;
};

/// A time of zero stays as it is.
@c_layout
const BasicInformation := struct {
    created: s64 = 0;
    accessed: s64 = 0;
    modified: s64 = 0;
    changed: s64 = 0;
    attributes: u32 = 0;
    padding: u32 = 0;
};

@c_layout
const RenameHead := struct {
    flags: u32 = RENAMED_OVER;
    padding: u32 = 0;
    directory: u64 = 0;
    name_bytes: u32 = 0;
};

@c_import(.{ library = "kernel32", symbol = "GetFullPathNameW" })
const full_path: fn(path: *u16, units: u32, into: ?*mut u16, leaf: ?*mut ?*u16) -> u32;

@c_import(.{ library = "kernel32", symbol = "GetFinalPathNameByHandleW" })
const final_path: fn(file: u64, into: ?*mut u16, units: u32, flags: u32) -> u32;

@c_import(.{ library = "kernel32", symbol = "CreateFileW" })
const file_create: fn(
    path: *u16,
    access: u32,
    sharing: u32,
    attributes: ?*security.SecurityAttributes,
    creation: u32,
    flags: u32,
    template: u64,
) -> u64;

@c_import(.{ library = "kernel32", symbol = "ReOpenFile" })
const file_reopen: fn(file: u64, access: u32, sharing: u32, flags: u32) -> u64;

@c_import(.{ library = "kernel32", symbol = "CloseHandle" })
const handle_close: fn(handle: u64) -> s32;

@c_import(.{ library = "kernel32", symbol = "ReadFile" })
const file_read: fn(file: u64, into: *mut u8, count: u32, taken: *mut u32, place: ?*mut Place) -> s32;

@c_import(.{ library = "kernel32", symbol = "WriteFile" })
const file_write: fn(file: u64, bytes: *u8, count: u32, taken: *mut u32, place: ?*mut Place) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetFileSizeEx" })
const file_size: fn(file: u64, out: *mut s64) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetFileType" })
const file_kind: fn(file: u64) -> u32;

@c_import(.{ library = "kernel32", symbol = "FlushFileBuffers" })
const file_flush: fn(file: u64) -> s32;

@c_import(.{ library = "kernel32", symbol = "LockFileEx" })
const file_lock: fn(file: u64, flags: u32, reserved: u32, count: u32, count_high: u32, place: *mut Place) -> s32;

@c_import(.{ library = "kernel32", symbol = "UnlockFileEx" })
const file_unlock: fn(file: u64, reserved: u32, count: u32, count_high: u32, place: *mut Place) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetFileInformationByHandle" })
const information_read: fn(file: u64, out: *mut HandleInformation) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetFileInformationByHandleEx" })
const information_ask: fn(file: u64, asked: s32, into: *mut u8, bytes: u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "SetFileInformationByHandle" })
const information_set: fn(file: u64, given: s32, from: *u8, bytes: u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetFileAttributesW" })
const attributes_read: fn(path: *u16) -> u32;

@c_import(.{ library = "kernel32", symbol = "MoveFileExW" })
const file_move: fn(source: *u16, destination: *u16, flags: u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "DeviceIoControl" })
const device_control: fn(
    file: u64,
    asked: u32,
    from: ?*u8,
    from_bytes: u32,
    into: *mut u8,
    into_bytes: u32,
    taken: *mut u32,
    place: ?*mut Place,
) -> s32;

/// Answers one byte, whose others are anything.
@c_import(.{ library = "kernel32", symbol = "CreateSymbolicLinkW" })
const c_link_create: fn(path: *u16, target: *u16, flags: u32) -> u8;

@c_import(.{ library = "kernel32", symbol = "CreateDirectoryW" })
const c_directory_create: fn(path: *u16, attributes: ?*security.SecurityAttributes) -> s32;

/// A path from the root as the system reads it, a zero behind it, in an arena it gives back to.
pub const Name := struct {
    units: Slice(*mut u16);
    memory: *mut arena.Arena;
    mark: arena.Mark;
};

/// Refused is a path that would act on another file than it says: one with a zero byte, where the system would stop, one
/// with a device's name for a part, as `nul` and `up/con.txt`, one with a part that ends in a dot or a space, which the
/// system takes off, and one that names a stream behind a colon. A path that begins with `\\.\` or `\\?\` says itself that
/// it means a device or an odd name, and is taken as it is.
pub const Name.from := fn(path: String, memory: *mut arena.Arena) -> Result(Name, code.Refused) {
    return Name.make(path, memory, 0);
};

/// A path that a program is shown, or that a call takes which knows no other form: as `from` has it only when it is too
/// long for that.
pub const Name.plain := fn(path: String, memory: *mut arena.Arena) -> Result(Name, code.Refused) {
    return Name.make(path, memory, PLAIN_UNITS_MAX);
};

const Name.make := fn(path: String, memory: *mut arena.Arena, plain_units_max: u64) -> Result(Name, code.Refused) {
    if path.count == 0 {
        return .error(.refused(code.PATH_NOT_FOUND));
    }
    if 0 in path.bytes() {
        return .error(.refused(code.INVALID_PARAMETER));
    }
    let mark := memory.scope_begin();
    defer(.error) memory.scope_end(mark);
    let given := code.wide(memory, path)!;
    if starts_with(given, VERBATIM) or starts_with(given, DEVICE) {
        return .{ units = given, memory, mark };
    }
    let is_explicit := is_explicit_device(path.bytes());
    if not is_explicit and not is_plain_path(path.bytes()) {
        return .error(.refused(code.INVALID_NAME));
    }

    // The working directory may be moved between the calls, so the room is asked for again if it was not enough. A path of
    // an ordinary length, which is nearly every one, takes a single call.
    let mut room: u32 = FULL_PATH_UNITS_FIRST;
    loop limit none {
        let units := code.pushed(memory.push_uninitialized(u16, VERBATIM_SHARE.count + room))!;
        let whole := units[VERBATIM_SHARE.count..];
        let count := full_path(given.start, room, .some(whole.start), .none);
        if count >= room {
            room = count + 1;
            continue;
        }
        if count == 0 {
            return .error(.refused(code.last()));
        }
        // An older system may know a device by a name that is not on the list here.
        if not is_explicit and starts_with(whole, DEVICE) {
            return .error(.refused(code.INVALID_NAME));
        }
        return .{ units = with_mark(units, count, plain_units_max), memory, mark };
    }
};

const is_separator := fn(byte: u8) -> b8 {
    return byte == '/' or byte == '\\';
};

/// `//./` and `//?/`, with either separator.
const is_explicit_device := fn(path: Slice(*u8)) -> b8 {
    if path.count < 4 or not is_separator(path[0]) or not is_separator(path[1]) or not is_separator(path[3]) {
        return false;
    }
    return path[2] == '.' or path[2] == '?';
};

/// Whether the system reads every part of the path as it is written.
const is_plain_path := fn(path: Slice(*u8)) -> b8 {
    let mut start: u64 = 0;
    for position in 0 ..= path.count {
        if position < path.count and not is_separator(path[position]) {
            // One behind the first letter is a drive's.
            if path[position] == ':' and position != 1 {
                return false;
            }
            continue;
        }
        let part := path[start .. position];
        start = position + 1;
        if part.count == 0 or part == ".".bytes() or part == "..".bytes() {
            continue;
        }
        let final := part[part.count - 1];
        if final == '.' or final == ' ' or is_device_name(part) {
            return false;
        }
    }
    return true;
};

/// Whether a file of this name would be a device on some Windows, whatever extension it has. Newer ones take fewer names
/// for devices than older ones, and a name that is a file here and a device there is refused on both.
const is_device_name := fn(part: Slice(*u8)) -> b8 {
    // Behind the drive of `C:nul`.
    let start: u64 = if part.count >= 2 and part[1] == ':' { 2 } else { 0 };
    let mut end := start;
    while end < part.count and part[end] != '.' limit iterations part.count {
        end += 1;
    }
    while end > start and part[end - 1] == ' ' limit iterations part.count {
        end -= 1;
    }
    let stem := part[start .. end];
    for index in 0 .. DEVICES.count {
        if equals_folded(stem, DEVICES[index]) {
            return true;
        }
    }
    if stem.count < 4 {
        return false;
    }
    if not equals_folded(stem[..3], "COM") and not equals_folded(stem[..3], "LPT") {
        return false;
    }
    let number := stem[3..];
    if number.count == 1 {
        return number[0] >= '1' and number[0] <= '9';
    }
    // The raised digits of Latin-1 count too.
    return number == "\u{B9}".bytes() or number == "\u{B2}".bytes() or number == "\u{B3}".bytes();
};

/// `wanted` is in capitals.
const equals_folded := fn(bytes: Slice(*u8), wanted: String) -> b8 {
    if bytes.count != wanted.count {
        return false;
    }
    for index in 0 .. bytes.count {
        let byte := bytes[index];
        let capital := if byte >= 'a' and byte <= 'z' { byte - 32 } else { byte };
        if capital != wanted.bytes()[index] {
            return false;
        }
    }
    return true;
};

/// The path of `count` units behind the room for a mark, with the mark it needs in front of it.
const with_mark := fn(units: Slice(*mut u16), count: u64, plain_units_max: u64) -> Slice(*mut u16) {
    let start := VERBATIM_SHARE.count;
    let end := start + count;
    let whole := units[start .. end];
    // A device, `NUL` among them, has no other form.
    if count <= plain_units_max or starts_with(whole, DEVICE) or starts_with(whole, VERBATIM) {
        return whole;
    }
    let is_share := starts_with(whole, SHARE);
    let mark := if is_share { VERBATIM_SHARE.bytes() } else { VERBATIM.bytes() };
    let first := (if is_share { start + SHARE.count } else { start }) - mark.count;
    for index in 0 .. mark.count {
        units[first + index] = mark[index];
    }
    return units[first .. end];
};

#resource.Release
pub const Name.release := fn(name: *mut Name) {
    name.memory.scope_end(name.mark);
};

pub const Name.start := fn(name: *Name) -> *u16 {
    return name.units.start;
};

const starts_with := fn(units: Slice(*u16), prefix: String) -> b8 {
    let bytes := prefix.bytes();
    if units.count < bytes.count {
        return false;
    }
    for index in 0 .. bytes.count {
        if units[index] != bytes[index] {
            return false;
        }
    }
    return true;
};

/// A path the system gave as `std/path` writes one, `C:/a` or `//server/share/a`, in `memory`.
const shown := fn(memory: *mut arena.Arena, units: Slice(*mut u16)) -> Result(Slice(*mut u8), code.Refused) {
    let mut rest := units;
    if starts_with(units, VERBATIM_SHARE) {
        // The mark's last backslash and the unit before it, which becomes one, are the two a share starts with.
        rest = units[VERBATIM_SHARE.count - SHARE.count..];
        rest[0] = BACKSLASH;
    } else if starts_with(units, VERBATIM) {
        rest = units[VERBATIM.count..];
    }
    for index in 0 .. rest.count {
        if rest[index] == BACKSLASH {
            rest[index] = SLASH;
        }
    }
    return code.wide_bytes(memory, rest);
};

pub const Opening := struct {
    reads: b8 = false;
    writes: b8 = false;
    creates: b8 = false;
    is_new: b8 = false;
    truncates: b8 = false;
    /// Of a file it makes: nobody but this user and the system gets in.
    is_private: b8 = false;
    is_read_only: b8 = false;
};

pub const open := fn(path: String, options: Opening) -> Result(u64, code.Refused) {
    let mut name := Name.from(path, context.temporary)!;
    defer name.release();
    let mut access: u32 = 0;
    if options.reads {
        access |= GENERIC_READ;
    }
    if options.writes {
        access |= GENERIC_WRITE;
    }
    let creation := if options.is_new {
        CREATE_NEW
    } else if options.creates {
        OPEN_ALWAYS
    } else {
        OPEN_EXISTING
    };
    // The attribute is a new file's. The handle that makes it may write all the same.
    let attribute := if options.is_read_only { ATTRIBUTE_READ_ONLY } else { ATTRIBUTE_NORMAL };
    let flags := attribute | FLAG_IDENTIFICATION_ONLY;
    let handle := if options.is_private and creation != OPEN_EXISTING {
        let mut descriptor := security.Descriptor.private()!;
        defer descriptor.release();
        let attributes := descriptor.attributes();
        code.opened(file_create(name.start(), access, SHARE_ALL, .some(&attributes), creation, flags, 0))!
    } else {
        code.opened(file_create(name.start(), access, SHARE_ALL, .none, creation, flags, 0))!
    };
    defer(.error) close(handle);
    // The system's own way to open and empty a file also takes its attributes off and refuses a hidden one.
    if options.truncates {
        truncate(handle, 0)!;
    }
    return handle;
};

pub const close := fn(file: u64) {
    handle_close(file);
};

/// `name` for what its access asks, directories too.
const named_open := fn(name: *Name, access: u32, sharing: u32, flags: u32) -> Result(u64, code.Refused) {
    let whole := flags | FLAG_DIRECTORIES | FLAG_IDENTIFICATION_ONLY;
    return code.opened(file_create(name.start(), access, sharing, .none, OPEN_EXISTING, whole, 0));
};

/// Up to `into.count` bytes from `offset`, and 0 at the end. A pipe and a device read on from where they stand. The
/// handle's own position moves, so nothing here ever asks for it: `std/file` keeps where a file stands.
pub const read := fn(file: u64, into: Slice(*mut u8), offset: u64) -> Result(u64, code.Refused) {
    let mut place := Place.of(offset);
    let mut count: u32 = 0;
    if file_read(file, into.start, convert.saturate(u32, into.count), &mut count, .some(&mut place)) == 0 {
        let number := code.last();
        // A pipe nobody writes any more has ended as a file does.
        if number != code.END_OF_FILE and number != code.BROKEN_PIPE {
            return .error(.refused(number));
        }
    }
    return count;
};

/// The offset that stands for the end of the file, wherever that is by then.
pub const AT_END: u64 = u64.maximum;

/// How many of `bytes` were taken, which may be fewer than all.
pub const write := fn(file: u64, bytes: Slice(*u8), offset: u64) -> Result(u64, code.Refused) {
    let mut place := Place.of(offset);
    let mut count: u32 = 0;
    let asked := convert.saturate(u32, bytes.count);
    code.done(file_write(file, bytes.start, asked, &mut count, .some(&mut place)))!;
    return count;
};

pub const size := fn(file: u64) -> Result(u64, code.Refused) {
    // The system answers for a pipe too, with what stands in it.
    if file_kind(file) != KIND_DISK {
        return .error(.refused(code.SEEK_ON_DEVICE));
    }
    let mut count: s64 = 0;
    code.done(file_size(file, &mut count))!;
    return convert.exact(u64, count);
};

pub const truncate := fn(file: u64, length: u64) -> Result(void, code.Refused) {
    let .some(signed) := convert.checked(s64, length) else {
        return .error(.refused(code.INVALID_PARAMETER));
    };
    let mut end := signed;
    return code.done(information_set(file, INFORMATION_END, raw.typed(u8, &mut end), 8));
};

pub const sync := fn(file: u64) -> Result(void, code.Refused) {
    return code.done(file_flush(file));
};

/// Puts the names in a directory on the disk. A rename here is on the disk when it returns, so a file system that has no
/// such step, or a user who may not ask for it, loses nothing.
pub const directory_sync := fn(path: String) -> Result(void, code.Refused) {
    let mut name := Name.from(path, context.temporary)!;
    defer name.release();
    let directory := switch named_open(&name, GENERIC_WRITE, SHARE_ALL, 0) {
        case .value(handle): { handle };
        case .error(.refused(number)): {
            if number == code.ACCESS_DENIED {
                return;
            }
            return .error(.refused(number));
        };
    };
    defer close(directory);
    if sync(directory) is .error(.refused(number)) {
        if number != code.ACCESS_DENIED and not (number in code.UNKNOWN_CALL) {
            return .error(.refused(number));
        }
    }
};

/// Takes `count` bytes from `start` for this handle, `false` when another holds a part of them and `waits` is not set.
/// What this handle held of the same range before changes to what is asked now. An exclusive lock that is asked for while
/// this handle holds the range already, exclusively too, is given up and taken again, since the system does not say whose
/// lock is in the way: another may come between. The system keeps everyone else from reading or writing bytes held
/// exclusively and from writing shared ones, not only from locking them.
pub const range_lock := fn(file: u64, start: u64, count: u64, is_exclusive: b8, waits: b8) -> Result(b8, code.Refused) {
    range_check(start, count)!;
    if not is_exclusive {
        if not range_take(file, start, count, 0, waits)! {
            return false;
        }
        // The system lays one lock over the other and gives back the exclusive one first. When there was none this gives
        // back the lock just taken, and the next call takes it again.
        range_give(file, start, count)!;
        return range_take(file, start, count, 0, waits);
    }
    if range_take(file, start, count, LOCK_EXCLUSIVE, false)! {
        return true;
    }
    // The lock in the way may be this handle's own, which the system does not turn into the other kind: for a moment
    // nobody holds the range.
    let was_held := range_release(file, start, count)!;
    if range_take(file, start, count, LOCK_EXCLUSIVE, waits)! {
        return true;
    }
    if was_held and not range_take(file, start, count, 0, false)! {
        // Another was faster, so this handle holds nothing now, and the caller has to know.
        return .error(.refused(code.LOCK_VIOLATION));
    }
    return false;
};

/// Gives back all this handle holds of the range, which has to be the whole of what was taken.
pub const range_unlock := fn(file: u64, start: u64, count: u64) -> Result(void, code.Refused) {
    range_check(start, count)!;
    _ = range_release(file, start, count)!;
};

const range_check := fn(start: u64, count: u64) -> Result(void, code.Refused) {
    if convert.checked(s64, start) is .none or convert.checked(s64, count) is .none {
        return .error(.refused(code.INVALID_PARAMETER));
    }
};

const range_take := fn(file: u64, start: u64, count: u64, kind: u32, waits: b8) -> Result(b8, code.Refused) {
    let mut place := Place.of(start);
    let flags := if waits { kind } else { kind | LOCK_NOW };
    if file_lock(file, flags, 0, convert.truncate(u32, count), convert.exact(u32, count >> 32), &mut place) != 0 {
        return true;
    }
    let number := code.last();
    if number == code.LOCK_VIOLATION and not waits {
        return false;
    }
    return .error(.refused(number));
};

/// Gives back one lock; whether there was one.
const range_give := fn(file: u64, start: u64, count: u64) -> Result(b8, code.Refused) {
    let mut place := Place.of(start);
    if file_unlock(file, 0, convert.truncate(u32, count), convert.exact(u32, count >> 32), &mut place) != 0 {
        return true;
    }
    let number := code.last();
    if number == code.NOT_LOCKED {
        return false;
    }
    return .error(.refused(number));
};

const range_release := fn(file: u64, start: u64, count: u64) -> Result(b8, code.Refused) {
    let mut was_held := false;
    while range_give(file, start, count)! limit none {
        was_held = true;
    }
    return was_held;
};

pub const Kind := enum u8 {
    file;
    directory;
    link;
    other;
};

pub const Status := struct {
    kind: Kind = .other;
    size: u64 = 0;
    /// Since the Unix epoch, in nanoseconds; `.none` where the file system does not keep it.
    created: ?s64 = .none;
    accessed: ?s64 = .none;
    modified: ?s64 = .none;
    is_read_only: b8 = false;
    rights: security.Rights = .{};
    /// The volume's serial number and the file's number on it, both zero for what is on no disk.
    volume: u64 = 0;
    index: u64 = 0;
};

/// `reads_access` is set when the caller wants `rights`: who may use the file takes an access list to read, and a file of
/// another user may tell of itself and not of that. Without it, `rights` is empty.
pub const status := fn(path: String, follows_links: b8, reads_access: b8 = true) -> Result(Status, code.Refused) {
    let mut name := Name.from(path, context.temporary)!;
    defer name.release();
    let flags := if follows_links { 0 } else { FLAG_LINK_ITSELF };
    let wanted := if reads_access { READ_ATTRIBUTES | READ_CONTROL } else { READ_ATTRIBUTES };
    // A file of another user may tell of itself and not of who may use it.
    let file := switch named_open(&name, wanted, SHARE_ALL, flags) {
        case .value(handle): { handle };
        case .error(.refused(number)): {
            if number != code.ACCESS_DENIED or not reads_access {
                return .error(.refused(number));
            }
            named_open(&name, READ_ATTRIBUTES, SHARE_ALL, flags)!
        };
    };
    defer close(file);
    return file_status(file, reads_access);
};

pub const file_status := fn(file: u64, reads_access: b8 = true) -> Result(Status, code.Refused) {
    if file_kind(file) != KIND_DISK {
        return .value(.{});
    }
    let mut found: HandleInformation = .{};
    code.done(information_read(file, &mut found))!;
    let kind := kind_of(file, found.attributes);
    return .value(
        .{
            kind,
            size = if kind == .file { (u64.(found.size_high) << 32) | found.size_low } else { 0 },
            created = moment_of(&found.created),
            accessed = moment_of(&found.accessed),
            modified = moment_of(&found.modified),
            // On a directory it means nothing to the system.
            is_read_only = kind == .file and (found.attributes & ATTRIBUTE_READ_ONLY) != 0,
            rights = if reads_access { security.rights(file) } else { .{} },
            volume = found.volume,
            index = (u64.(found.index_high) << 32) | found.index_low,
        },
    );
};

const kind_of := fn(file: u64, attributes: u32) -> Kind {
    if (attributes & ATTRIBUTE_REPARSE) != 0 {
        let mut information: TagInformation = .{};
        if information_ask(file, INFORMATION_TAG, raw.typed(u8, &mut information), 8) != 0 {
            if (information.tag & TAG_STANDS_FOR_ANOTHER) != 0 {
                return .link;
            }
            if information.tag == TAG_SOCKET {
                return .other;
            }
        }
    }
    return if (attributes & ATTRIBUTE_DIRECTORY) != 0 { .directory } else { .file };
};

/// Zero is what a file system writes that does not keep the time.
const moment_of := fn(moment: *time.FileTime) -> ?s64 {
    let since_start := time.intervals(moment);
    if since_start == 0 {
        return .none;
    }
    let interval := convert.exact(s64, time.INTERVAL_NANOSECONDS);
    let since_epoch := convert.saturate(s64, since_start) - convert.exact(s64, time.EPOCH_INTERVALS);
    // Nanoseconds reach some 292 years either way, and a time past that stands at the end of them.
    let bound := s64.maximum / interval;
    return .some(math.max(-bound, math.min(since_epoch, bound)) * interval);
};

/// `is_private` closes it to all but this user and the system, or gives it back the list of its directory, and
/// `is_read_only` is the attribute. Follows links.
pub const permissions_set := fn(path: String, is_private: b8, is_read_only: b8) -> Result(void, code.Refused) {
    let mut name := Name.from(path, context.temporary)!;
    defer name.release();
    let file := named_open(&name, ACCESS_CHANGE, SHARE_ALL, 0)!;
    defer close(file);
    return access_set(file, is_private, is_read_only);
};

/// `permissions_set` for an open file, whatever has its name by now.
pub const file_permissions_set := fn(file: u64, is_private: b8, is_read_only: b8) -> Result(void, code.Refused) {
    // A handle that was opened to write may not change who else may.
    let other := code.opened(file_reopen(file, ACCESS_CHANGE, SHARE_ALL, 0))!;
    defer close(other);
    return access_set(other, is_private, is_read_only);
};

const access_set := fn(file: u64, is_private: b8, is_read_only: b8) -> Result(void, code.Refused) {
    security.private_set(file, is_private)!;

    let mut found: HandleInformation = .{};
    code.done(information_read(file, &mut found))!;
    let kept := found.attributes & ~ATTRIBUTE_READ_ONLY;
    let is_marked := is_read_only and (found.attributes & ATTRIBUTE_DIRECTORY) == 0;
    let wanted := if is_marked { kept | ATTRIBUTE_READ_ONLY } else { kept };
    if wanted != found.attributes {
        // No attribute at all would mean to leave them alone.
        let mut given: BasicInformation = .{ attributes = if wanted == 0 { ATTRIBUTE_NORMAL } else { wanted } };
        code.done(information_set(file, INFORMATION_BASIC, raw.typed(u8, &mut given), 40))!;
    }
};

/// Follows links, and leaves the contents and the other times alone. `modified` is in nanoseconds since the Unix epoch.
pub const modified_set := fn(path: String, modified: s64) -> Result(void, code.Refused) {
    let mut name := Name.from(path, context.temporary)!;
    defer name.release();
    let file := named_open(&name, WRITE_ATTRIBUTES, SHARE_ALL, 0)!;
    defer close(file);
    let since_epoch := math.div_floor(modified, convert.exact(s64, time.INTERVAL_NANOSECONDS));
    // No `s64` of nanoseconds reaches back to 1601, so this is never zero, which would leave the time alone.
    let since_start := since_epoch + convert.exact(s64, time.EPOCH_INTERVALS);
    let mut given: BasicInformation = .{ modified = since_start };
    return code.done(information_set(file, INFORMATION_BASIC, raw.typed(u8, &mut given), 40));
};

/// The path of an open file in `memory`, with every link resolved.
pub const path_of := fn(file: u64, memory: *mut arena.Arena) -> Result(Slice(*u8), code.Refused) {
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let mut room := final_path(file, .none, 0, 0);
    loop limit none {
        if room == 0 {
            return .error(.refused(code.last()));
        }
        let units := code.pushed(scratch.push_uninitialized(u16, room))!;
        let count := final_path(file, .some(units.start), room, 0);
        if count < room and count > 0 {
            return shown(memory, units[..count]);
        }
        room = count;
    }
};

/// `path` with every link and relative part resolved, in `memory`. It has to exist, on a volume that has a letter or a
/// share.
pub const absolute := fn(path: String, memory: *mut arena.Arena) -> Result(Slice(*u8), code.Refused) {
    let mut name := Name.from(path, arena.scratch(memory))!;
    defer name.release();
    let file := named_open(&name, READ_ATTRIBUTES, SHARE_ALL, 0)!;
    defer close(file);
    return path_of(file, memory);
};

/// Replaces what `destination` names in one step, on one volume, and on the disk when it returns. Directories replace
/// nothing.
pub const rename := fn(source: String, destination: String) -> Result(void, code.Refused) {
    let mut from := Name.from(source, context.temporary)!;
    defer from.release();
    let mut to := Name.from(destination, context.temporary)!;
    defer to.release();
    let mut wait := RENAME_WAIT_NANOSECONDS;
    for _ in 1 .. RENAME_ATTEMPTS_MAX {
        switch rename_once(&from, &to) {
            case .value(_): {
                return;
            };
            case .error(.refused(number)): {
                if number != code.ACCESS_DENIED and number != code.SHARING_VIOLATION {
                    return .error(.refused(number));
                }
            };
        }
        time.sleep(wait);
        wait *= 2;
    }
    return rename_once(&from, &to);
};

const rename_once := fn(from: *Name, to: *Name) -> Result(void, code.Refused) {
    let renamed := handle_rename(from, to);
    if renamed is .error(.refused(number)) and number in code.UNKNOWN_CALL {
        // A file system without the newer call replaces only a file that nobody has open.
        return code.done(file_move(from.start(), to.start(), MOVE_OVER | MOVE_WRITE_THROUGH));
    }
    return renamed;
};

const handle_rename := fn(from: *Name, to: *Name) -> Result(void, code.Refused) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let name_bytes := to.units.count * 2;
    let bytes := RENAME_NAME + name_bytes + 2;
    let room := raw.typed(u8, code.pushed(memory.push_slice(u64, bytes / 8 + 1))!.start);
    *raw.typed(RenameHead, room) = .{ name_bytes = convert.exact(u32, name_bytes) };
    raw.copy(meta.element(room, RENAME_NAME), raw.typed(u8, to.units.start), name_bytes);

    let file := named_open(from, DELETE, SHARE_ALL, FLAG_LINK_ITSELF | FLAG_WRITE_THROUGH)!;
    defer close(file);
    return code.done(information_set(file, INFORMATION_RENAMED_AS, room, convert.exact(u32, bytes)));
};

/// Removes a file, a link itself, or an empty directory.
pub const remove := fn(path: String) -> Result(void, code.Refused) {
    let mut name := Name.from(path, context.temporary)!;
    defer name.release();
    let file := named_open(&name, DELETE, SHARE_ALL, FLAG_LINK_ITSELF)!;
    defer close(file);
    return handle_remove(file);
};

/// Removes what an open handle stands for. The name goes when the handle is closed at the latest.
const handle_remove := fn(file: u64) -> Result(void, code.Refused) {
    let mut flags: u32 = REMOVED_AT_ONCE;
    let removed := code.done(information_set(file, INFORMATION_REMOVED_AS, raw.typed(u8, &mut flags), 4));
    if removed is .error(.refused(number)) and number in code.UNKNOWN_CALL {
        let mut is_removed: u8 = 1;
        return code.done(information_set(file, INFORMATION_REMOVED, &mut is_removed, 1));
    }
    return removed;
};

/// Where a link or a mount point points, as it was written, in `memory`.
pub const link_read := fn(path: String, memory: *mut arena.Arena) -> Result(Slice(*u8), code.Refused) {
    let scratch := arena.scratch(memory);
    let mut name := Name.from(path, scratch)!;
    defer name.release();
    let file := named_open(&name, READ_ATTRIBUTES, SHARE_ALL, FLAG_LINK_ITSELF)!;
    defer close(file);

    let start := raw.typed(u8, code.pushed(scratch.push_slice(u64, LINK_BYTES_MAX / 8))!.start);
    let mut count: u32 = 0;
    code.done(device_control(file, LINK_READ, .none, 0, start, convert.exact(u32, LINK_BYTES_MAX), &mut count, .none))!;
    let record: Slice(*mut u8) = .{ start, count };
    // The name to show, or where there is none the one the system follows, both behind the record's head.
    let names_start: u64 = switch u32_at(record, 0)! {
        case TAG_LINK: { 20 };
        case TAG_MOUNT: { 16 };
        case _: { return .error(.refused(code.NOT_A_LINK)); };
    };
    let is_named := u16_at(record, 14)! > 0;
    let field: u64 = if is_named { 12 } else { 8 };
    let first := names_start + u16_at(record, field)!;
    let end := first + u16_at(record, field + 2)!;
    if end > record.count or first % 2 != 0 {
        return .error(.refused(code.INVALID_PARAMETER));
    }
    let units: Slice(*mut u16) = .{ start = raw.typed(u16, meta.element(start, first)), count = (end - first) / 2 };
    return shown(memory, if starts_with(units, INTERNAL) { units[INTERNAL.count..] } else { units });
};

/// A number of a record the system wrote, whose parts are where its file system says.
const u32_at := fn(record: Slice(*mut u8), offset: u64) -> Result(u32, code.Refused) {
    if offset + 4 > record.count {
        return .error(.refused(code.INVALID_PARAMETER));
    }
    return *raw.typed(u32, meta.element(record.start, offset));
};

const u16_at := fn(record: Slice(*mut u8), offset: u64) -> Result(u64, code.Refused) {
    if offset + 2 > record.count {
        return .error(.refused(code.INVALID_PARAMETER));
    }
    return u64.(*raw.typed(u16, meta.element(record.start, offset)));
};

/// The system keeps whether a link is one to a directory, so a `target` that is there is asked, and one that is not
/// counts as a file.
pub const link_create := fn(path: String, target: String) -> Result(void, code.Refused) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let mut name := Name.from(path, memory)!;
    defer name.release();
    if target.count == 0 or 0 in target.bytes() {
        return .error(.refused(code.INVALID_PARAMETER));
    }
    let points_at := code.wide(memory, target)!;
    for index in 0 .. points_at.count {
        // A link with the other separator is made and leads nowhere.
        if points_at[index] == SLASH {
            points_at[index] = BACKSLASH;
        }
    }

    let mut seen := Name.from(code.pushed(paths.join(memory, paths.directory(path), target))!, memory)!;
    defer seen.release();
    let attributes := attributes_read(seen.start());
    let is_directory := attributes != ATTRIBUTES_NONE and (attributes & ATTRIBUTE_DIRECTORY) != 0;
    let flags := if is_directory { LINK_TO_DIRECTORY } else { 0 };
    if c_link_create(name.start(), points_at.start, flags | LINK_UNPRIVILEGED) != 0 {
        return;
    }
    let number := code.last();
    // A system from before developer mode knows no such flag, and only an administrator may there.
    if number == code.INVALID_PARAMETER and c_link_create(name.start(), points_at.start, flags) != 0 {
        return;
    }
    return .error(.refused(number));
};

pub const directory_create := fn(path: String, is_private: b8) -> Result(void, code.Refused) {
    let mut name := Name.from(path, context.temporary)!;
    defer name.release();
    if not is_private {
        return code.done(c_directory_create(name.start(), .none));
    }
    let mut descriptor := security.Descriptor.private()!;
    defer descriptor.release();
    let attributes := descriptor.attributes();
    return code.done(c_directory_create(name.start(), .some(&attributes)));
};

/// A directory being read. `next` gives a name that lives until the next call.
pub const Listing := struct {
    directory: u64;
    /// `LISTING_BYTES` of entries, each on 8 bytes.
    entries: *mut u8;
    /// Where the next entry stands, `.none` when the system has to be asked for more.
    position: ?u64 = .none;
};

/// Its buffer is in `memory`.
pub const Listing.open := fn(path: String, memory: *mut arena.Arena) -> Result(Listing, code.Refused) {
    let mut name := Name.from(path, arena.scratch(memory))!;
    defer name.release();
    let directory := named_open(&name, LIST_DIRECTORY | READ_ATTRIBUTES, SHARE_ALL, 0)!;
    defer(.error) close(directory);
    let mut found: HandleInformation = .{};
    code.done(information_read(directory, &mut found))!;
    if (found.attributes & ATTRIBUTE_DIRECTORY) == 0 {
        return .error(.refused(code.NOT_DIRECTORY));
    }
    return Listing.of(directory, memory);
};

const Listing.of := fn(directory: u64, memory: *mut arena.Arena) -> Result(Listing, code.Refused) {
    let entries := code.pushed(memory.push_uninitialized(u64, LISTING_BYTES / 8))!;
    return .{ directory, entries = raw.typed(u8, entries.start) };
};

/// The next name but `.` and `..`.
pub const Listing.next := fn(listing: *mut Listing) -> Result(?Slice(*u16), code.Refused) {
    loop limit none {
        let position := switch listing.position {
            case .some(place): { place };
            case .none: {
                let room := convert.exact(u32, LISTING_BYTES);
                if information_ask(listing.directory, INFORMATION_LISTING, listing.entries, room) == 0 {
                    let number := code.last();
                    // The second is what the empty root of a drive answers.
                    if number != code.NO_MORE_FILES and number != code.FILE_NOT_FOUND {
                        return .error(.refused(number));
                    }
                    return .value(.none);
                }
                0
            };
        };
        // Where an entry stands and how long its name is come from the file system, which may be another machine.
        if position % 8 != 0 or position + LISTING_NAME > LISTING_BYTES {
            return .error(.refused(code.INVALID_PARAMETER));
        }
        let entry := meta.element(listing.entries, position);
        let distance := *raw.typed(u32, entry);
        let name_bytes: u64 = *raw.typed(u32, meta.element(entry, LISTING_NAME_BYTES));
        if position + LISTING_NAME + name_bytes > LISTING_BYTES {
            return .error(.refused(code.INVALID_PARAMETER));
        }
        listing.position = if distance == 0 { .none } else { .some(position + distance) };
        let name: Slice(*u16) = .{ start = raw.typed(u16, meta.element(entry, LISTING_NAME)), count = name_bytes / 2 };
        let is_self := name.count == 1 and name[0] == DOT;
        let is_parent := name.count == 2 and name[0] == DOT and name[1] == DOT;
        if not is_self and not is_parent {
            return .value(.some(name));
        }
    }
};

#resource.Release
pub const Listing.close := fn(listing: *mut Listing) {
    close(listing.directory);
};

/// Removes a directory and all under it. Each directory is held open, so that nobody can rename or remove it, while what
/// is in it goes, so none is swapped for a link on the way and none is followed. A root that is a link is refused, and so
/// is a whole drive or share, which the system would not remove once it is empty. It carries on past a failure and gives
/// the first.
pub const tree_remove := fn(path: String) -> Result(void, code.Refused) {
    let memory := context.temporary;
    let mut name := Name.from(path, memory)!;
    defer name.release();
    if not name.trim() {
        return .error(.refused(code.ACCESS_DENIED));
    }
    let (root, kind) := held_open(&name)!;
    defer close(root);
    if kind != .directory {
        return .error(.refused(if kind == .link { code.INVALID_PARAMETER } else { code.NOT_DIRECTORY }));
    }
    let emptied := directory_empty(root, &name, 0);
    let removed := handle_remove(root);
    emptied!;
    return removed;
};

/// Takes the separators at the end off, with which a link would count as what it points at and an entry's path would hold
/// an empty part. `false` for a whole drive or share.
const Name.trim := fn(name: *mut Name) -> b8 {
    let mut end := name.units.count;
    while end > 0 and name.units[end - 1] == BACKSLASH limit iterations name.units.count {
        end -= 1;
    }
    let is_share := starts_with(name.units, VERBATIM_SHARE);
    let start := if is_share { VERBATIM_SHARE.count } else { VERBATIM.count };
    let mut separator_count: u64 = 0;
    for index in start .. math.max(start, end) {
        if name.units[index] == BACKSLASH {
            separator_count += 1;
        }
    }
    // One stands behind a drive, and two behind a server and its share.
    if separator_count < (if is_share { 2 } else { 1 }) {
        return false;
    }
    if end < name.units.count {
        name.units[end] = 0;
        name.units = name.units[..end];
    }
    return true;
};

/// Opens what `name` stands for itself, to be removed, and a directory also to be read and so that it keeps its place.
const held_open := fn(name: *Name) -> Result((u64, Kind), code.Refused) {
    let whole := DELETE | LIST_DIRECTORY | READ_ATTRIBUTES;
    let mut first: s32 = 0;
    let file := switch named_open(name, whole, SHARE_CONTENTS, FLAG_LINK_ITSELF) {
        case .value(handle): { handle };
        case .error(.refused(number)): {
            // A file may be gone from while others hold it to remove it too, and by one who may not read it.
            if number != code.SHARING_VIOLATION and number != code.ACCESS_DENIED {
                return .error(.refused(number));
            }
            first = number;
            named_open(name, DELETE | READ_ATTRIBUTES, SHARE_ALL, FLAG_LINK_ITSELF)!
        };
    };
    defer(.error) close(file);
    let mut found: HandleInformation = .{};
    code.done(information_read(file, &mut found))!;
    let kind := kind_of(file, found.attributes);
    if first != 0 and kind == .directory {
        return .error(.refused(first));
    }
    return .value((file, kind));
};

const directory_empty := fn(directory: u64, name: *Name, depth: u32) -> Result(void, code.Refused)
limit depth TREE_DEPTH_MAX
{
    let memory := name.memory;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let mut listing := Listing.of(directory, memory)!;
    let mut first: Result(void, code.Refused) = .value(.{});
    loop limit none {
        switch listing.next() {
            case .value(.some(leaf)): {
                let removed := entry_remove(name, leaf, depth + 1);
                if first is .value(_) {
                    first = removed;
                }
            };
            case .value(.none): {
                return first;
            };
            case .error(refused): {
                first!;
                return .error(refused);
            };
        }
    }
};

const entry_remove := fn(parent: *Name, leaf: Slice(*u16), depth: u32) -> Result(void, code.Refused)
limit depth TREE_DEPTH_MAX
{
    let mut name := parent.child(leaf)!;
    defer name.release();
    let (file, kind) := held_open(&name)!;
    defer close(file);
    if kind != .directory {
        return handle_remove(file);
    }
    if depth >= TREE_DEPTH_MAX {
        return .error(.refused(code.CANNOT_RESOLVE_NAME));
    }
    let emptied := directory_empty(file, &name, depth);
    let removed := handle_remove(file);
    emptied!;
    return removed;
};

/// The path of an entry of the directory `parent`.
const Name.child := fn(parent: *Name, leaf: Slice(*u16)) -> Result(Name, code.Refused) {
    let memory := parent.memory;
    let mark := memory.scope_begin();
    defer(.error) memory.scope_end(mark);
    let head := parent.units.count;
    let count := head + 1 + leaf.count;
    if count > PATH_UNITS_MAX {
        return .error(.refused(code.NAME_TOO_LONG));
    }
    let units := code.pushed(memory.push_uninitialized(u16, count + 1))!;
    for index in 0 .. head {
        units[index] = parent.units[index];
    }
    units[head] = BACKSLASH;
    for index in 0 .. leaf.count {
        units[head + 1 + index] = leaf[index];
    }
    units[count] = 0;
    return .{ units = units[..count], memory, mark };
};
