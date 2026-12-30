//! The file system as Linux offers it: files are descriptors, and a refusal is the system's number. `std/file` is the module over it.
scope file;

const build := scope "std/build";
const code := scope "std/os/linux/code";
const convert := scope "std/convert";
const memory := scope "std/memory";
const meta := scope "std/meta";

pub const READ: u32 = 0;
pub const WRITE: u32 = 1;
pub const READ_WRITE: u32 = 2;
pub const CREATE: u32 = 0o100;
pub const EXCLUSIVE: u32 = 0o200;
pub const TRUNCATE: u32 = 0o1000;
pub const APPEND: u32 = 0o2000;

const CLOSE_ON_EXECUTE: u32 = 0o2000000;
const DIRECTORY_ONLY: u32 = switch build.target.arch {
    case .aarch64: { 0o40000 };
    case _: { 0o200000 };
};
const FOLLOW_NOT: u32 = switch build.target.arch {
    case .aarch64: { 0o100000 };
    case _: { 0o400000 };
};

const WORKING_DIRECTORY: s32 = -100;
const AT_FOLLOW_NOT: u32 = 0x100;
const AT_REMOVE_DIRECTORY: u32 = 0x200;
const AT_EMPTY_PATH: u32 = 0x1000;

/// Kind, mode, owner, group, the times of the last read and write, the number, the size and the birth time.
const STATUS_WANTED: u32 = 0xB7B;
const STATUS_BIRTH: u32 = 0x800;

const MODE_KIND: u16 = 0o170000;
pub const MODE_DIRECTORY: u16 = 0o040000;
pub const MODE_REGULAR: u16 = 0o100000;
pub const MODE_LINK: u16 = 0o120000;
/// Without setuid, setgid and the sticky bit: who runs a program as whom is never copied, kept or set here.
const MODE_PERMISSIONS: u16 = 0o777;

const LOCK_EXCLUSIVE: s32 = 2;
const LOCK_EXCLUSIVE_NOW: s32 = 6;
const LOCK_RELEASE: s32 = 8;

/// `F_OFD_GETLK`, `F_OFD_SETLK` and `F_OFD_SETLKW`: the open file owns the lock, not the process.
const RANGE_LOCK_LOOK: s32 = 36;
const RANGE_LOCK_NOW: s32 = 37;
const RANGE_LOCK_WAIT: s32 = 38;
const RANGE_SHARED: s16 = 0;
const RANGE_EXCLUSIVE: s16 = 1;
const RANGE_RELEASE: s16 = 2;

const DOT: u8 = 46;
const SLASH: u8 = 47;

const TIME_OMIT: s64 = 0x3FFFFFFE;

/// The longest path a call takes or gives, its terminator included.
pub const PATH_BYTES_MAX: u64 = 4096;

/// How deep `tree_remove` goes. One descriptor stays open per level.
pub const TREE_DEPTH_MAX: u32 = 256;

@c_layout
pub const StatusTime := struct {
    seconds: s64 = 0;
    nanoseconds: u32 = 0;
    reserved: s32 = 0;
};

@c_layout
const StatusRecord := struct {
    mask: u32 = 0;
    block_size: u32 = 0;
    attributes: u64 = 0;
    link_count: u32 = 0;
    user: u32 = 0;
    group: u32 = 0;
    mode: u16 = 0;
    padding: u16 = 0;
    inode: u64 = 0;
    size: u64 = 0;
    block_count: u64 = 0;
    attributes_mask: u64 = 0;
    accessed: StatusTime = .{};
    created: StatusTime = .{};
    changed: StatusTime = .{};
    modified: StatusTime = .{};
    /// Of the device a device file stands for, then of the one the file is on, a major and a minor number each.
    device_numbers: u32[4] = .{};
    mount: u64 = 0;
    direct_alignment: u32[2] = .{};
    reserved: u64[12] = .{};
};

@c_layout
const DirectoryRecord := struct {
    inode: u64;
    offset: s64;
    length: u16;
    kind: u8;
    /// Its bytes and a zero, up to `length`: most file systems stop at 255, and some go past it.
    name: u8[1];
};
const RECORD_NAME: u64 = 19;

@c_layout
const Moment := struct {
    seconds: s64 = 0;
    nanoseconds: s64 = 0;
};

/// `struct flock`. The offset counts from the start of the file, and the kernel wants a process of 0.
@c_layout
const RangeRecord := struct {
    kind: s16;
    origin: s16 = 0;
    padding: s32 = 0;
    start: s64;
    count: s64;
    process: s32 = 0;
    padding_end: s32 = 0;
};

// C declares it with `...` for the mode. An integer passes there as a fixed argument does on every Linux target.
@c_import(.{ library = "c" })
const openat: fn(directory: s32, path: *u8, flags: s32, mode: u32) -> s32;

@c_import(.{ library = "c", symbol = "close" })
const c_close: fn(file: s32) -> s32;

@c_import(.{ library = "c", symbol = "read" })
const c_read: fn(file: s32, into: *mut u8, count: u64) -> s64;

@c_import(.{ library = "c", symbol = "write" })
const c_write: fn(file: s32, bytes: *u8, count: u64) -> s64;

@c_import(.{ library = "c" })
const pread: fn(file: s32, into: *mut u8, count: u64, offset: s64) -> s64;

@c_import(.{ library = "c" })
const pwrite: fn(file: s32, bytes: *u8, count: u64, offset: s64) -> s64;

@c_import(.{ library = "c" })
const lseek: fn(file: s32, offset: s64, origin: s32) -> s64;

@c_import(.{ library = "c" })
const ftruncate: fn(file: s32, length: s64) -> s32;

@c_import(.{ library = "c" })
const flock: fn(file: s32, operation: s32) -> s32;

// C declares it with `...` for the record, whose address passes as a fixed argument does on every Linux target.
@c_import(.{ library = "c" })
const fcntl: fn(file: s32, command: s32, record: *mut RangeRecord) -> s32;

@c_import(.{ library = "c" })
const fsync: fn(file: s32) -> s32;

@c_import(.{ library = "c" })
const copy_file_range: fn(
    source: s32,
    source_offset: ?*mut s64,
    target: s32,
    target_offset: ?*mut s64,
    count: u64,
    flags: u32,
) -> s64;

@c_import(.{ library = "c" })
const statx: fn(directory: s32, path: *u8, flags: s32, wanted: u32, record: *mut StatusRecord) -> s32;

@c_import(.{ library = "c" })
const geteuid: fn() -> u32;

@c_import(.{ library = "c" })
const chmod: fn(path: *u8, mode: u32) -> s32;

@c_import(.{ library = "c" })
const fchmod: fn(file: s32, mode: u32) -> s32;

@c_import(.{ library = "c" })
const fchown: fn(file: s32, user: u32, group: u32) -> s32;

@c_import(.{ library = "c" })
const utimensat: fn(directory: s32, path: *u8, times: *Moment, flags: s32) -> s32;

@c_import(.{ library = "c" })
const realpath: fn(path: *u8, resolved: *mut u8) -> ?*mut u8;

@c_import(.{ library = "c", symbol = "rename" })
const c_rename: fn(source: *u8, destination: *u8) -> s32;

@c_import(.{ library = "c" })
const unlinkat: fn(directory: s32, path: *u8, flags: s32) -> s32;

@c_import(.{ library = "c" })
const readlink: fn(path: *u8, into: *mut u8, count: u64) -> s64;

@c_import(.{ library = "c" })
const symlink: fn(target: *u8, path: *u8) -> s32;

@c_import(.{ library = "c" })
const mkdir: fn(path: *u8, mode: u32) -> s32;

@c_import(.{ library = "c" })
const fdopendir: fn(directory: s32) -> ?*mut u8;

@c_import(.{ library = "c" })
const readdir: fn(listing: *mut u8) -> ?*DirectoryRecord;

@c_import(.{ library = "c" })
const closedir: fn(listing: *mut u8) -> s32;

@c_import(.{ library = "c" })
const dirfd: fn(listing: *mut u8) -> s32;

/// Room for a path as C reads it, left unwritten: `path_write` writes the bytes of the path and a zero behind them, and
/// nothing else of the room is touched, where a zeroed `u8[PATH_BYTES_MAX]` would be written whole at every call.
pub const PathRoom := meta.storage(u8, PATH_BYTES_MAX);

/// Writes `path` and a zero after it into `room` and gives where it starts. One that holds a zero byte is refused: C
/// would stop there and act on another file.
const path_write := fn(room: *mut PathRoom, path: String) -> Result(*u8, code.Refused) {
    if path.count >= PATH_BYTES_MAX {
        return .error(.refused(code.NAME_TOO_LONG));
    }
    if 0 in path.bytes() {
        return .error(.refused(code.INVALID));
    }
    let start := meta.storage_start(room);
    let target: Slice(*mut u8) = .{ start, count = path.count };
    memory.copy(target, path.bytes());
    *meta.element(start, path.count) = 0;
    return start;
};

/// `flags` is a union of the constants above and `mode` the permission bits of a file it creates.
pub const open := fn(path: String, flags: u32, mode: u32) -> Result(s32, code.Refused) {
    let mut room := meta.unwritten(PathRoom);
    let start := path_write(&mut room, path)!;
    return open_at(WORKING_DIRECTORY, start, flags, mode);
};

const open_at := fn(directory: s32, path: *u8, flags: u32, mode: u32) -> Result(s32, code.Refused) {
    return code.descriptor(openat(directory, path, convert.exact(s32, flags | CLOSE_ON_EXECUTE), mode));
};

pub const close := fn(file: s32) {
    c_close(file);
};

/// `close` with what the system says to it. A file system on a network tells here first that it could not keep what was
/// written. The descriptor is gone whatever the answer is.
pub const close_told := fn(file: s32) -> Result(void, code.Refused) {
    return code.done(c_close(file));
};

/// Up to `into.count` bytes, and 0 at the end.
pub const read := fn(file: s32, into: Slice(*mut u8)) -> Result(u64, code.Refused) {
    return code.counted(c_read(file, into.start, into.count));
};

/// How many of `bytes` were taken, which may be fewer than all.
pub const write := fn(file: s32, bytes: Slice(*u8)) -> Result(u64, code.Refused) {
    return code.counted(c_write(file, bytes.start, bytes.count));
};

/// `read` from `offset`, with the position left where it is.
pub const read_at := fn(file: s32, into: Slice(*mut u8), offset: u64) -> Result(u64, code.Refused) {
    let .some(signed) := convert.checked(s64, offset) else {
        return .error(.refused(code.INVALID));
    };
    return code.counted(pread(file, into.start, into.count, signed));
};

/// `write` at `offset`, with the position left where it is.
pub const write_at := fn(file: s32, bytes: Slice(*u8), offset: u64) -> Result(u64, code.Refused) {
    let .some(signed) := convert.checked(s64, offset) else {
        return .error(.refused(code.INVALID));
    };
    return code.counted(pwrite(file, bytes.start, bytes.count, signed));
};

/// The new position. `origin` is 0 from the start, 1 from where it stands, 2 from the end.
pub const seek := fn(file: s32, offset: s64, origin: s32) -> Result(u64, code.Refused) {
    return code.counted(lseek(file, offset, origin));
};

pub const truncate := fn(file: s32, length: u64) -> Result(void, code.Refused) {
    let .some(signed) := convert.checked(s64, length) else {
        return .error(.refused(code.INVALID));
    };
    return code.done(ftruncate(file, signed));
};

/// An advisory lock on the whole file against other lockers, gone when the file closes. `false` when another holds it
/// and `waits` is not set.
pub const lock := fn(file: s32, waits: b8) -> Result(b8, code.Refused) {
    let operation := if waits { LOCK_EXCLUSIVE } else { LOCK_EXCLUSIVE_NOW };
    while flock(file, operation) != 0 limit none {
        let number := code.last();
        if number == code.WOULD_BLOCK {
            return false;
        }
        // A signal ends the wait without the lock.
        if number != code.INTERRUPTED {
            return .error(.refused(number));
        }
    }
    return true;
};

pub const unlock := fn(file: s32) -> Result(void, code.Refused) {
    return code.done(flock(file, LOCK_RELEASE));
};

/// An advisory lock on `count` bytes from `start`, which `fcntl` locks of other programs meet and `lock` does not.
/// `false` when another holds a part of it and `waits` is not set.
pub const range_lock := fn(file: s32, start: u64, count: u64, is_exclusive: b8, waits: b8) -> Result(b8, code.Refused) {
    let mut record := range_record(if is_exclusive { RANGE_EXCLUSIVE } else { RANGE_SHARED }, start, count)!;
    while fcntl(file, if waits { RANGE_LOCK_WAIT } else { RANGE_LOCK_NOW }, &mut record) != 0 limit none {
        let number := code.last();
        // POSIX lets a file system say either for a lock another holds.
        if not waits and (number == code.WOULD_BLOCK or number == code.DENIED) {
            return false;
        }
        if number != code.INTERRUPTED {
            return .error(.refused(number));
        }
    }
    return true;
};

/// Whether another holds a lock on a part of the bytes. It takes none itself, so nobody is kept from one by the look.
pub const range_is_locked := fn(file: s32, start: u64, count: u64) -> Result(b8, code.Refused) {
    let mut record := range_record(RANGE_EXCLUSIVE, start, count)!;
    code.done(fcntl(file, RANGE_LOCK_LOOK, &mut record))!;
    return record.kind != RANGE_RELEASE;
};

pub const range_unlock := fn(file: s32, start: u64, count: u64) -> Result(void, code.Refused) {
    let mut record := range_record(RANGE_RELEASE, start, count)!;
    return code.done(fcntl(file, RANGE_LOCK_NOW, &mut record));
};

const range_record := fn(kind: s16, start: u64, count: u64) -> Result(RangeRecord, code.Refused) {
    let (.some(signed_start), .some(signed_count)) := (convert.checked(s64, start), convert.checked(s64, count)) else {
        return .error(.refused(code.INVALID));
    };
    return .value(.{ kind, start = signed_start, count = signed_count });
};

pub const sync := fn(file: s32) -> Result(void, code.Refused) {
    return code.done(fsync(file));
};

/// Copies up to `count` bytes from where `source` stands to where `target` stands in the kernel, moving both, and gives
/// how many; 0 at the end of `source`.
pub const range_copy := fn(source: s32, target: s32, count: u64) -> Result(u64, code.Refused) {
    return code.counted(copy_file_range(source, .none, target, .none, count, 0));
};

/// Whether a refusal of `range_copy` says that this kernel, or these two files, cannot be copied so, which asks for a
/// copy through a buffer, and not that the copy failed.
pub const range_copy_is_unsupported := fn(number: s32) -> b8 {
    return number == code.OTHER_DEVICE
        or number == code.NO_SUCH_CALL
        or number == code.INVALID
        or number == code.NOT_SUPPORTED
        or number == code.BAD_DESCRIPTOR
        or number == code.NOT_PERMITTED;
};

/// Puts the names in a directory on the disk, which makes a rename inside it survive a power cut. A file system that has
/// no such step says so with `INVALID`, and is as safe as it gets.
pub const directory_sync := fn(path: String) -> Result(void, code.Refused) {
    let directory := open(path, READ | DIRECTORY_ONLY, 0)!;
    defer close(directory);
    if sync(directory) is .error(.refused(number)) and number != code.INVALID {
        return .error(.refused(number));
    }
};

pub const Status := struct {
    /// One of the `MODE_` constants, or another kind this module does not name.
    kind: u16;
    permissions: u16;
    size: u64;
    accessed: StatusTime;
    modified: StatusTime;
    /// `.none` where the file system keeps no birth time.
    created: ?StatusTime;
    /// Whether the file is the effective user's that `status_at` was given, which `std/start` read once at the start.
    is_owned: b8;
    user: u32;
    group: u32;
    /// The file system it is on, and its number there.
    device: u64;
    inode: u64;
};

/// `user` is the one the process acts as, where the caller knows it, so that no system call asks for it: `.none` asks.
pub const status := fn(path: String, follows_links: b8, user: ?u32 = .none) -> Result(Status, code.Refused) {
    let mut room := meta.unwritten(PathRoom);
    let start := path_write(&mut room, path)!;
    return status_at(WORKING_DIRECTORY, start, if follows_links { 0 } else { AT_FOLLOW_NOT }, user);
};

pub const file_status := fn(file: s32, user: ?u32 = .none) -> Result(Status, code.Refused) {
    return status_at(file, "", AT_EMPTY_PATH, user);
};

/// The user the process acts as, which `status` takes to tell what is its own. A call of the system each time.
pub const user_effective := fn() -> u32 {
    return geteuid();
};

const status_at := fn(directory: s32, path: *u8, flags: u32, user: ?u32) -> Result(Status, code.Refused) {
    let mut record: StatusRecord = .{};
    code.done(statx(directory, path, convert.exact(s32, flags), STATUS_WANTED, &mut record))!;
    let effective := if let .some(known) := user { known } else { user_effective() };
    return .{
        kind = record.mode & MODE_KIND,
        permissions = record.mode & MODE_PERMISSIONS,
        size = record.size,
        accessed = record.accessed,
        modified = record.modified,
        created = if (record.mask & STATUS_BIRTH) != 0 { .some(record.created) } else { .none },
        is_owned = record.user == effective,
        user = record.user,
        group = record.group,
        device = (u64.(record.device_numbers[2]) << 32) | record.device_numbers[3],
        inode = record.inode,
    };
};

pub const permissions_set := fn(path: String, permissions: u16) -> Result(void, code.Refused) {
    let mut room := meta.unwritten(PathRoom);
    let start := path_write(&mut room, path)!;
    return code.done(chmod(start, permissions & MODE_PERMISSIONS));
};

pub const file_permissions_set := fn(file: s32, permissions: u16) -> Result(void, code.Refused) {
    return code.done(fchmod(file, permissions & MODE_PERMISSIONS));
};

pub const file_owner_set := fn(file: s32, user: u32, group: u32) -> Result(void, code.Refused) {
    return code.done(fchown(file, user, group));
};

/// Follows links, and leaves the contents and the time of the last read alone.
pub const modified_set := fn(path: String, seconds: s64, nanoseconds: u32) -> Result(void, code.Refused) {
    let mut room := meta.unwritten(PathRoom);
    let start := path_write(&mut room, path)!;
    let times: Moment[2] = .{ .{ nanoseconds = TIME_OMIT }, .{ seconds, nanoseconds } };
    return code.done(utimensat(WORKING_DIRECTORY, start, &times[0], 0));
};

/// Resolves links and relative parts; the length of what it wrote.
pub const absolute := fn(path: String, into: *mut u8[PATH_BYTES_MAX]) -> Result(u64, code.Refused) {
    return absolute_write(path, &mut into[0]);
};

/// `absolute` into room that is not written first: the bytes of the answer are all that are.
pub const absolute_room := fn(path: String, into: *mut PathRoom) -> Result(Slice(*u8), code.Refused) {
    let start := meta.storage_start(into);
    let count := absolute_write(path, start)!;
    return .{ start, count };
};

const absolute_write := fn(path: String, into: *mut u8) -> Result(u64, code.Refused) {
    let mut room := meta.unwritten(PathRoom);
    let start := path_write(&mut room, path)!;
    let .some(resolved) := realpath(start, into) else {
        return .error(.refused(code.last()));
    };
    return terminated_count(resolved, PATH_BYTES_MAX);
};

/// Replaces what `destination` names in one step, on one volume.
pub const rename := fn(source: String, destination: String) -> Result(void, code.Refused) {
    let mut from_room := meta.unwritten(PathRoom);
    let mut to_room := meta.unwritten(PathRoom);
    let from := path_write(&mut from_room, source)!;
    let to := path_write(&mut to_room, destination)!;
    return code.done(c_rename(from, to));
};

/// Removes a file, a link itself, or an empty directory.
pub const remove := fn(path: String) -> Result(void, code.Refused) {
    let mut room := meta.unwritten(PathRoom);
    let start := path_write(&mut room, path)!;
    if unlinkat(WORKING_DIRECTORY, start, 0) != 0 {
        let number := code.last();
        if number != code.IS_DIRECTORY {
            return .error(.refused(number));
        }
        return directory_remove(WORKING_DIRECTORY, start);
    }
};

/// Where a link points; the length of what it wrote.
pub const link_read := fn(path: String, into: *mut u8[PATH_BYTES_MAX]) -> Result(u64, code.Refused) {
    return link_write(path, &mut into[0]);
};

/// `link_read` into room that is not written first: the bytes of the answer are all that are.
pub const link_read_room := fn(path: String, into: *mut PathRoom) -> Result(Slice(*u8), code.Refused) {
    let start := meta.storage_start(into);
    let count := link_write(path, start)!;
    return .{ start, count };
};

const link_write := fn(path: String, into: *mut u8) -> Result(u64, code.Refused) {
    let mut room := meta.unwritten(PathRoom);
    let start := path_write(&mut room, path)!;
    let count := code.counted(readlink(start, into, PATH_BYTES_MAX))!;
    // The kernel cuts a target to the room without saying so, and a full buffer is the one sign of it.
    if count == PATH_BYTES_MAX {
        return .error(.refused(code.NAME_TOO_LONG));
    }
    return count;
};

pub const link_create := fn(path: String, target: String) -> Result(void, code.Refused) {
    let mut room := meta.unwritten(PathRoom);
    let mut target_room := meta.unwritten(PathRoom);
    let start := path_write(&mut room, path)!;
    let points_at := path_write(&mut target_room, target)!;
    return code.done(symlink(points_at, start));
};

pub const directory_create := fn(path: String, permissions: u16) -> Result(void, code.Refused) {
    let mut room := meta.unwritten(PathRoom);
    let start := path_write(&mut room, path)!;
    return code.done(mkdir(start, permissions));
};

/// A directory being read. `next` gives a name that lives until the next call.
pub const Listing := struct {
    stream: *mut u8;
};

pub const Listing.open := fn(path: String) -> Result(Listing, code.Refused) {
    return listing_of(open(path, READ | DIRECTORY_ONLY, 0)!);
};

/// Takes `directory` over, closing it also when it fails.
const listing_of := fn(directory: s32) -> Result(Listing, code.Refused) {
    let .some(stream) := fdopendir(directory) else {
        let number := code.last();
        close(directory);
        return .error(.refused(number));
    };
    return .{ stream };
};

/// The next name but `.` and `..`, with a zero byte after its last.
pub const Listing.next := fn(listing: *mut Listing) -> Result(?Slice(*u8), code.Refused) {
    let .some(record) := listing.next_record()! else {
        return .value(.none);
    };
    return .value(.some(record.name));
};

/// What a directory record says of an entry: its name, and its kind as the system numbers kinds, `KIND_UNKNOWN` where
/// the file system does not fill it.
pub const ListedName := struct {
    name: Slice(*u8);
    kind: u8;
};

pub const KIND_UNKNOWN: u8 = 0;
pub const KIND_DIRECTORY: u8 = 4;
pub const KIND_REGULAR: u8 = 8;
pub const KIND_LINK: u8 = 10;

/// `next` with the kind the record tells.
pub const Listing.next_record := fn(listing: *mut Listing) -> Result(?ListedName, code.Refused) {
    loop limit none {
        // The end and a failure are both a missing record, told apart by the number alone.
        code.clear();
        let .some(record) := readdir(listing.stream) else {
            let number := code.last();
            if number != 0 {
                return .error(.refused(number));
            }
            return .value(.none);
        };
        if record.length <= RECORD_NAME {
            return .error(.refused(code.INPUT_OUTPUT));
        }
        let start := &record.name[0];
        let name: Slice(*u8) = .{ start, count = terminated_count(start, record.length - RECORD_NAME) };
        if not is_self_or_parent(name) {
            return .value(.some(.{ name, kind = record.kind }));
        }
    }
};

#resource.Release
pub const Listing.close := fn(listing: *mut Listing) {
    closedir(listing.stream);
};

const is_self_or_parent := fn(name: Slice(*u8)) -> b8 {
    return switch name.count {
        case 1: { name[0] == DOT };
        case 2: { name[0] == DOT and name[1] == DOT };
        case _: { false };
    };
};

const terminated_count := fn(start: *u8, bound: u64) -> u64 {
    let mut count: u64 = 0;
    while count < bound and *meta.element(start, count) != 0 limit iterations bound {
        count += 1;
    }
    return count;
};

/// Removes a directory and all under it, each entry named from its open parent, so a directory swapped for a link while
/// this runs goes as the link and is never followed. A root that is a link is refused, and so is one that the system
/// would not remove once it is empty: `/`, and a path that ends in `.` or `..`. It carries on past a failure and gives
/// the first.
pub const tree_remove := fn(path: String) -> Result(void, code.Refused) {
    // With a separator behind it a link counts as the directory it points at.
    let bytes := path.bytes();
    let mut end := bytes.count;
    while end > 0 and bytes[end - 1] == SLASH limit iterations bytes.count {
        end -= 1;
    }
    if end == 0 and bytes.count > 0 {
        return .error(.refused(code.BUSY));
    }
    let mut start := end;
    while start > 0 and bytes[start - 1] != SLASH limit iterations bytes.count {
        start -= 1;
    }
    if is_self_or_parent(bytes[start .. end]) {
        return .error(.refused(code.INVALID));
    }
    let mut room := meta.unwritten(PathRoom);
    let root_path := path_write(&mut room, path[..end])!;
    let root := switch open_at(WORKING_DIRECTORY, root_path, READ | DIRECTORY_ONLY | FOLLOW_NOT, 0) {
        case .value(opened): { opened };
        case .error(.refused(number)): {
            return .error(.refused(if number == code.LINK_LOOP { code.INVALID } else { number }));
        };
    };
    let emptied := directory_empty(root, 0);
    let removed := directory_remove(WORKING_DIRECTORY, root_path);
    emptied!;
    return removed;
};

const directory_remove := fn(parent: s32, name: *u8) -> Result(void, code.Refused) {
    return code.done(unlinkat(parent, name, convert.exact(s32, AT_REMOVE_DIRECTORY)));
};

/// Takes `directory` over and closes it.
const directory_empty := fn(directory: s32, depth: u32) -> Result(void, code.Refused)
limit depth TREE_DEPTH_MAX
{
    let mut listing := listing_of(directory)!;
    defer listing.close();
    let mut first: Result(void, code.Refused) = .value(.{});
    loop limit none {
        switch listing.next() {
            case .value(.some(name)): {
                let removed := entry_remove(dirfd(listing.stream), name.start, depth + 1);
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

const entry_remove := fn(parent: s32, name: *u8, depth: u32) -> Result(void, code.Refused)
limit depth TREE_DEPTH_MAX
{
    if unlinkat(parent, name, 0) == 0 {
        return .value(.{});
    }
    let number := code.last();
    if number != code.IS_DIRECTORY and number != code.NOT_PERMITTED {
        return .error(.refused(number));
    }
    if depth >= TREE_DEPTH_MAX {
        return .error(.refused(code.INVALID));
    }
    let child := switch open_at(parent, name, READ | DIRECTORY_ONLY | FOLLOW_NOT, 0) {
        case .value(opened): { opened };
        case .error(.refused(refused)): {
            // Swapped for a link or a file since the first try, so it goes as what it is now.
            if refused == code.LINK_LOOP or refused == code.NOT_DIRECTORY {
                return code.done(unlinkat(parent, name, 0));
            }
            return .error(.refused(refused));
        };
    };
    let emptied := directory_empty(child, depth);
    let removed := directory_remove(parent, name);
    emptied!;
    return removed;
};
