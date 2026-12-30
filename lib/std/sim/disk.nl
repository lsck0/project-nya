//! A disk in memory behind `context.files`. What the program sees and what would survive a power loss are kept apart:
//! contents reach the disk with a flush of the file, names with a flush of their directory, R-264. `Disk.walk` and
//! `Node.surviving` show both. What of the rest a power loss leaves is drawn, by the rules in `std/sim/durability`.
//!
//! It is a Linux disk on every target, with its error numbers. What Windows does otherwise is not simulated, R-321: it
//! refuses to rename over or remove a file that somebody has open, and its names do not tell large letters from small.
scope disk;

const arena := scope "std/arena";
const code := scope "std/os/linux/code";
const convert := scope "std/convert";
const durability := scope "std/sim/durability";
const faults := scope "std/sim/fault";
const file := scope "std/file";
const iter := scope "std/iter";
const list := scope "std/list";
const math := scope "std/math";
const meta := scope "std/meta";
const paths := scope "std/path";
const storage := scope "std/memory";
const text := scope "std/text";
const time := scope "std/time";
const worlds := scope "std/sim/world";

/// Links followed on the way to one file, as on Linux.
const LINKS_MAX: u64 = 40;

/// The one device all simulated files are on.
const DEVICE: u64 = 1;
/// The user and the group the program runs as. As an ordinary user it can give no file to another one.
const PROGRAM_OWNER: file.Owner = .{ user = 1000, group = 1000 };
const PERMISSIONS_FILE: u16 = 0o644;
const PERMISSIONS_DIRECTORY: u16 = 0o755;
const PERMISSIONS_LINK: u16 = 0o777;
const PERMISSIONS_ALL: u16 = 0o777;
const PERMISSIONS_READ: u16 = 0o400;
const PERMISSIONS_WRITE: u16 = 0o200;

const HANDLE_FIRST: u64 = 3;

/// A file the disk starts with. Its directories are made too.
pub const File := struct {
    path: String;
    bytes: String;
    owner: file.Owner = PROGRAM_OWNER;
};

pub const Entry := struct {
    name: String;
    node: *mut Node;
};

/// A name that a directory got or lost and a power loss may take back.
pub const NameChange := struct {
    directory: *mut Node;
    name: String;
    /// What the name stands for from then on, `.none` for nothing.
    node: ?*mut Node;
    /// One step with the change before it.
    is_joined: b8 = false;
};

/// Which changes of names a power loss may keep without the ones before them.
pub const NameOrder := enum u8 {
    /// None, as on ext4, XFS, APFS and NTFS. A flush of one directory keeps every earlier change of any.
    ordered;
    /// Those of other directories, as on ext2 and FAT. A file moved between two may then stand in both or in neither.
    each_directory;
};

/// A file, a directory or a link, whatever names it.
pub const Node := struct {
    kind: file.Kind;
    /// Counted up and never given again, so a run has the same ones from the same seed.
    number: u64;
    parent: ?*mut Node = .none;
    permissions: u16;
    owner: file.Owner = PROGRAM_OWNER;
    created: time.Instant;
    modified: time.Instant;
    accessed: time.Instant;
    /// The contents of a file as the program reads them, or where a link points.
    bytes: u8[];
    /// The contents a power loss leaves.
    flushed: u8[];
    pending: durability.Pending[];
    /// The bytes of all `pending` writes in one list, which is emptied when they are flushed or settled.
    pending_bytes: u8[];
    /// The names in a directory, and those a power loss leaves for sure.
    entries: Entry[];
    entries_flushed: Entry[];
    /// How many names and open handles lead here. With neither its bytes are free.
    names: u64 = 0;
    handles: u64 = 0;
    /// The last power loss it was brought back after.
    restored: u64 = 0;
    /// The handle that holds the lock of the whole file.
    locked_by: ?u64 = .none;
    ranges: RangeLock[];
};

pub const RangeLock := struct {
    handle: u64;
    start: u64;
    end: u64;
    sharing: file.Sharing;
};

/// An open file.
pub const Handle := struct {
    node: *mut Node;
    path: String;
    options: file.OpenOptions;
    position: u64 = 0;
    is_open: b8 = true;
    /// The power took it, so nobody closes it twice who closes it now.
    is_lost: b8 = false;
};

pub const Disk := struct {
    world: *mut worlds.World;
    root: *mut Node;
    /// Where a path without a leading separator starts.
    working_directory: String;
    /// Room for contents, no limit for `.none`.
    capacity_bytes: ?u64;
    /// Of every file that has a name or is open, once.
    has_permissions: b8;
    used_bytes: u64 = 0;
    name_order: NameOrder;
    /// In the order they were made, but for those a flush has kept.
    name_changes: NameChange[];
    /// By number, less `HANDLE_FIRST`. A number that is closed is given again, the lowest first, as every Unix does.
    handles: Handle[];
    power_losses: u64 = 0;
};

pub const DiskOptions := struct {
    files: Slice(*File) = .{};
    working_directory: String = "/";
    capacity_bytes: ?u64 = .none;
    /// Drawn for `.none`.
    name_order: ?NameOrder = .none;
    /// `false` for a disk as FAT has it: every file is the program's, open to everyone, and nothing changes that.
    has_permissions: b8 = true;
};

pub const create := fn(world: *mut worlds.World, options: DiskOptions) -> *mut Disk {
    let memory := &mut world.memory;
    let root := node_create(world, .directory, PERMISSIONS_DIRECTORY, .none);
    let disk := worlds.kept(memory.push_uninitialized(Disk, 1)).start;
    *disk = .{
        world,
        root,
        working_directory = worlds.kept(options.working_directory.copy(memory)),
        capacity_bytes = options.capacity_bytes,
        name_order = options.name_order.or(name_order_draw(world)),
        name_changes = .create(memory),
        has_permissions = options.has_permissions,
        handles = .create(memory),
    };
    root.names = 1;
    disk.directories_ensure(options.working_directory);
    for initial in options.files {
        disk.file_put(initial);
    }
    return disk;
};

const name_order_draw := fn(world: *mut worlds.World) -> NameOrder {
    return if world.jitter.below(u32.(4)) == 0 { .each_directory } else { .ordered };
};

/// The permissions a new file or directory gets that asks for `wanted`.
const Disk.permissions_of := fn(disk: *Disk, wanted: u16) -> u16 {
    return if disk.has_permissions { wanted & PERMISSIONS_ALL } else { PERMISSIONS_DIRECTORY };
};

/// As Linux does on FAT, a disk without permissions takes the change without an error and drops it.
const Disk.permissions_change := fn(disk: *Disk, node: *mut Node, permissions: u16) {
    if disk.has_permissions {
        node.permissions = permissions & PERMISSIONS_ALL;
    }
};

const node_create := fn(world: *mut worlds.World, kind: file.Kind, permissions: u16, parent: ?*mut Node) -> *mut Node {
    let memory := &mut world.memory;
    let now := world.wall();
    let node := worlds.kept(memory.push_uninitialized(Node, 1)).start;
    world.files_made += 1;
    *node = .{
        kind,
        number = world.files_made,
        parent,
        permissions,
        created = now,
        modified = now,
        accessed = now,
        bytes = .create(memory),
        flushed = .create(memory),
        pending = .create(memory),
        pending_bytes = .create(memory),
        entries = .create(memory),
        entries_flushed = .create(memory),
        ranges = .create(memory),
    };
    return node;
};

const Node.find := fn(node: *Node, name: String) -> ?u64 {
    for (entry, index) in node.entries.items {
        if entry.name == name {
            return .some(index);
        }
    }
    return .none;
};

const Disk.directories_ensure := fn(disk: *mut Disk, path: String) -> *mut Node {
    let mut node := disk.root;
    for part in text.split(path, paths.SEPARATOR) {
        if part.count == 0 or part == "." {
            continue;
        }
        if let .some(index) := node.find(part) {
            node = node.entries[index].node;
            continue;
        }
        let made := node_create(disk.world, .directory, PERMISSIONS_DIRECTORY, .some(node));
        disk.entry_put(node, part, made);
        entry_set(&mut node.entries_flushed, part, .some(made));
        node = made;
    }
    return node;
};

/// Puts a file there as if it had always been, on the disk and flushed.
pub const Disk.file_put := fn(disk: *mut Disk, initial: *File) {
    let memory := &mut disk.world.memory;
    let whole := worlds.kept(paths.join(memory, disk.working_directory, initial.path));
    let directory := disk.directories_ensure(paths.directory(whole));
    let node := node_create(disk.world, .file, disk.permissions_of(PERMISSIONS_FILE), .some(directory));
    node.owner = if disk.has_permissions { initial.owner } else { PROGRAM_OWNER };
    worlds.kept(node.bytes.append(initial.bytes.bytes()));
    worlds.kept(node.flushed.append(initial.bytes.bytes()));
    disk.used_bytes += initial.bytes.count;
    disk.entry_put(directory, paths.name(whole), node);
    entry_set(&mut directory.entries_flushed, paths.name(whole), .some(node));
};

/// What a file holds now, whoever wrote it, `.none` where there is no file.
pub const Disk.contents := fn(disk: *mut Disk, path: String) -> ?Slice(*u8) {
    let .value(found) := disk.world.quietly(fn[disk, path]() disk.find(path, true)) else {
        return .none;
    };
    let .some(node) := found.node else {
        return .none;
    };
    return if node.kind == .file { .some(node.bytes.items) } else { .none };
};

/// What every power loss would leave of a file now.
pub const Node.surviving := fn(node: *Node) -> Slice(*u8) {
    return node.flushed.items;
};

/// Puts `node` under a free name.
const Disk.entry_put := fn(disk: *mut Disk, directory: *mut Node, name: String, node: *mut Node) {
    let kept := worlds.kept(name.copy(&mut disk.world.memory));
    worlds.kept(directory.entries.push(.{ name = kept, node }));
    node.parent = .some(directory);
    node.names += 1;
    directory.modified = disk.world.wall();
};

/// `entry_put` that a power loss may take back.
const Disk.entry_add := fn(
    disk: *mut Disk,
    directory: *mut Node,
    name: String,
    node: *mut Node,
    is_joined: b8 = false,
) {
    disk.entry_put(directory, name, node);
    let kept := directory.entries[directory.entries.items.count - 1].name;
    worlds.kept(disk.name_changes.push(.{ directory, name = kept, node = .some(node), is_joined }));
};

/// Makes `name` stand for `node`, or for nothing, in a list of names.
const entry_set := fn(entries: *mut Entry[], name: String, node: ?*mut Node) {
    entries.retain(fn[name](entry) entry.name != name);
    if let .some(there) := node {
        worlds.kept(entries.push(.{ name, node = there }));
    }
};

/// Takes back the bytes of a file nothing leads to any more.
const Disk.node_leave := fn(disk: *mut Disk, node: *mut Node) {
    if node.names == 0 and node.handles == 0 and node.kind == .file {
        disk.used_bytes -= node.bytes.items.count;
    }
};

/// Whether any flush of `flushed` keeps `change` too.
const Disk.is_flushed_with := fn(disk: *Disk, change: *NameChange, flushed: *mut Node) -> b8 {
    return disk.name_order == .ordered or meta.same(change.directory, flushed);
};

/// durability.Keeps what `directory` has now for good, and with it what the disk writes before.
const Disk.names_flush := fn(disk: *mut Disk, directory: *mut Node) {
    let mut end: u64 = 0;
    for index in 0 .. disk.name_changes.items.count {
        if meta.same(disk.name_changes[index].directory, directory) {
            end = index + 1;
        }
    }
    // The other half of a rename is of the same step of the journal.
    while disk.name_order == .ordered and end > 0 and end < disk.name_changes.items.count
        and disk.name_changes[end].is_joined
        limit none
        {
            end += 1;
        }
    let mut left: u64 = 0;
    let mut is_alone := false;
    for index in 0 .. disk.name_changes.items.count {
        let mut change := disk.name_changes[index];
        if index < end and disk.is_flushed_with(&change, directory) {
            entry_set(&mut change.directory.entries_flushed, change.name, change.node);
            is_alone = true;
        } else {
            // The half of a rename whose other half is kept stands by itself.
            change.is_joined = change.is_joined and not is_alone;
            is_alone = false;
            disk.name_changes[left] = change;
            left += 1;
        }
    }
    disk.name_changes.truncate(left);
};

/// Where a path leads: the directory, the name in it, and what stands there.
const Found := struct {
    directory: *mut Node;
    name: String;
    node: ?*mut Node;
};

const Disk.find := fn(disk: *mut Disk, path: String, follows_last: b8) -> Result(Found, s32) {
    if path.count == 0 {
        return .error(code.NO_ENTRY);
    }
    let start := if paths.is_absolute(path) { disk.root } else { disk.directories_ensure(disk.place()) };
    let mut links: u64 = 0;
    return disk.find_from(start, path, follows_last, &mut links);
};

/// Where a path without a leading separator starts now.
const Disk.place := fn(disk: *Disk) -> String {
    return context.simulated.directory.or(disk.working_directory);
};

const Disk.find_from := fn(
    disk: *mut Disk,
    start: *mut Node,
    path: String,
    follows_last: b8,
    links: *mut u64,
) -> Result(Found, s32) {
    let mut found: Found = .{ directory = start, name = ".", node = .some(start) };
    let mut rest := path;
    while rest.count > 0 limit iterations path.count + 1 {
        let (part, after) := text.cut(rest, paths.SEPARATOR).or((rest, ""));
        rest = after;
        if part.count == 0 or part == "." {
            continue;
        }
        let .some(at) := found.node else {
            return .error(code.NO_ENTRY);
        };
        if at.kind != .directory {
            return .error(code.NOT_DIRECTORY);
        }
        if part == ".." {
            let above := at.parent.or(at);
            found = .{ directory = above.parent.or(above), name = "..", node = .some(above) };
            continue;
        }
        let index := at.find(part);
        let node: ?*mut Node = if let .some(place) := index { .some(at.entries[place].node) } else { .none };
        found = .{ directory = at, name = part, node };
        let is_last := text.split(rest, paths.SEPARATOR) |> iter.all(fn(left) left.count == 0);
        if let .some(link) := found.node and link.kind == .link and (follows_last or not is_last) {
            *links += 1;
            if *links > LINKS_MAX {
                return .error(code.LINK_LOOP);
            }
            let target := text.from_utf8(link.bytes.items).or("");
            let from := if paths.is_absolute(target) { disk.root } else { at };
            found = disk.find_from(from, target, true, links)!;
        }
    }
    return found;
};

const Disk.find_there := fn(disk: *mut Disk, path: String, follows_last: b8) -> Result((Found, *mut Node), s32) {
    let found := disk.find(path, follows_last)!;
    let .some(node) := found.node else {
        return .error(code.NO_ENTRY);
    };
    return (found, node);
};

const answer := fn(result: Result($T, s32), path: String, operation: file.Operation) -> Result(T, file.Error) {
    return switch result {
        case .value(value): { .value(value) };
        case .error(number): {
            if number == code.NO_ENTRY or number == code.NOT_DIRECTORY {
                .error(.not_found(.{ path, operation, code = number }))
            } else {
                .error(.failed(.{ path, operation, code = number }))
            }
        };
    };
};

// Contents.

const Disk.has_room := fn(disk: *Disk, bytes_more: u64) -> b8 {
    return bytes_more == 0 or disk.used_bytes + bytes_more <= disk.capacity_bytes.or(u64.maximum);
};

const Disk.write_at := fn(
    disk: *mut Disk,
    handle: *mut Handle,
    bytes: Slice(*u8),
    offset: u64,
    fault: ?faults.Fault,
) -> Result(u64, s32) {
    let node := handle.node;
    if handle.options.access == .read {
        return .error(code.BAD_DESCRIPTOR);
    }
    if convert.checked(s64, offset) is .none {
        return .error(code.INVALID);
    }
    if fault == .some(.write_fails) {
        return .error(code.INPUT_OUTPUT);
    }
    let mut part := if fault == .some(.short_write) { bytes[..disk.world.part_draw(bytes.count)] } else { bytes };
    let start := if handle.options.appends { node.bytes.items.count } else { offset };
    if fault == .some(.no_space) {
        return .error(code.NO_SPACE);
    }
    if part.count == 0 {
        // Past the end too it changes nothing.
        return 0;
    }
    let grown := math.subtract_saturate(start + part.count, node.bytes.items.count);
    if not disk.has_room(grown) {
        // A full disk takes what still fits, and fails once nothing does.
        let room := math.subtract_saturate(disk.capacity_bytes.or(u64.maximum), disk.used_bytes);
        let fitting := math.subtract_saturate(node.bytes.items.count + room, start);
        if fitting == 0 {
            return .error(code.NO_SPACE);
        }
        part = part[..math.min(part.count, fitting)];
    }

    let before := node.bytes.items.count;
    durability.bytes_put(&mut node.bytes, start, part);
    disk.used_bytes += node.bytes.items.count - before;
    node.modified = disk.world.wall();
    if fault != .some(.write_dropped) {
        let held_start := node.pending_bytes.items.count;
        worlds.kept(node.pending_bytes.append(part));
        let is_early := fault == .some(.write_reordered);
        worlds.kept(node.pending.push(.{ offset = start, start = held_start, count = part.count, is_early }));
    }
    return part.count;
};

const Disk.read_at := fn(
    disk: *mut Disk,
    handle: *mut Handle,
    into: Slice(*mut u8),
    offset: u64,
    fault: ?faults.Fault,
) -> Result(u64, s32) {
    let node := handle.node;
    if node.kind == .directory {
        return .error(code.IS_DIRECTORY);
    }
    if handle.options.access == .write {
        return .error(code.BAD_DESCRIPTOR);
    }
    if fault == .some(.read_fails) {
        return .error(code.INPUT_OUTPUT);
    }
    if offset >= node.bytes.items.count {
        return 0;
    }
    let mut count := math.min(into.count, node.bytes.items.count - offset);
    if fault == .some(.short_read) {
        count = disk.world.part_draw(count);
    }
    if count > 0 {
        storage.copy(into[..count], node.bytes.items[offset .. offset + count]);
    }
    if fault == .some(.read_corrupted) {
        disk.world.corrupt(into[..count]);
    }
    node.accessed = disk.world.wall();
    return count;
};

const Disk.truncate := fn(disk: *mut Disk, node: *mut Node, size_bytes: u64) -> Result(void, s32) {
    let before := node.bytes.items.count;
    if size_bytes > before {
        if not disk.has_room(size_bytes - before) {
            return .error(code.NO_SPACE);
        }
        durability.bytes_put(&mut node.bytes, size_bytes, .{});
        disk.used_bytes += size_bytes - before;
    } else {
        node.bytes.truncate(size_bytes);
        disk.used_bytes -= before - size_bytes;
    }
    node.modified = disk.world.wall();
    worlds.kept(node.pending.push(.{ offset = size_bytes, start = 0, count = 0, is_truncate = true }));
};

const Node.flush := fn(node: *mut Node) {
    for write in node.pending.items {
        write.apply(node.pending_bytes.items, &mut node.flushed);
    }
    node.pending.clear();
    node.pending_bytes.clear();
};

const Disk.keeps_draw := fn(disk: *mut Disk, what: String) -> durability.Keeps {
    return switch disk.world.choose(4, what) {
        case 0: { .nothing };
        case 1: { .some };
        case 2: { .until };
        case _: { .all };
    };
};

/// The power went: every open file is closed, and of what was not flushed is left what a real disk may have by then.
pub const Disk.power_lose := fn(disk: *mut Disk) {
    for handle in disk.handles.items {
        handle.is_lost = handle.is_open or handle.is_lost;
        handle.is_open = false;
    }
    disk.power_losses += 1;
    disk.names_settle(disk.keeps_draw("the unflushed names a power loss leaves"));
    let keeps := disk.keeps_draw("the unflushed bytes a power loss leaves");
    disk.used_bytes = 0;
    disk.node_restore(disk.root, keeps);
};

/// The program has left, which closes its files and loses nothing.
pub const Disk.program_end := fn(disk: *mut Disk) {
    for index in 0 .. disk.handles.items.count {
        if disk.handles[index].is_open {
            disk.handle_shut(index + HANDLE_FIRST);
            disk.handles[index].is_lost = true;
        }
    }
};

/// Leaves of the unflushed names those up to some change, of all or of each directory.
const Disk.names_settle := fn(disk: *mut Disk, keeps: durability.Keeps) {
    let count := disk.name_changes.items.count;
    let mut ends: (*mut Node, u64)[] = .create(&mut disk.world.memory);
    for index in 0 .. count {
        let change := disk.name_changes[index];
        let mut end: ?u64 = .none;
        for known in ends.items {
            end = if disk.is_flushed_with(&change, known.0) { .some(known.1) } else { end };
        }
        let last := end.or(disk.names_end_draw(index, keeps));
        if end is .none {
            worlds.kept(ends.push((change.directory, last)));
        }
        if index < last {
            entry_set(&mut change.directory.entries_flushed, change.name, change.node);
        }
    }
    disk.name_changes.clear();
};

/// Before which change the disk stopped to write, `first` being the first of those that keep their order.
const Disk.names_end_draw := fn(disk: *mut Disk, first: u64, keeps: durability.Keeps) -> u64 {
    let count := disk.name_changes.items.count;
    let mut end := switch keeps {
        case .nothing: { first };
        case .all: { count };
        case .until, .some: { first + disk.world.jitter.below(count - first + 1) };
    };
    // Never between the halves of a rename, unless they are in two directories that know nothing of each other.
    while end > first and end < count and disk.name_changes[end].is_joined
        and disk.is_flushed_with(&disk.name_changes[end], disk.name_changes[end - 1].directory)
        limit none
        {
            end -= 1;
        }
    return end;
};

/// Everything under `node` as the disk has it. What no name leads to is gone.
const Disk.node_restore := fn(disk: *mut Disk, node: *mut Node, keeps: durability.Keeps) {
    if node.restored == disk.power_losses {
        // A file on its way from one directory to another may stand in both.
        node.names += 1;
        return;
    }
    node.restored = disk.power_losses;
    node.locked_by = .none;
    node.ranges.clear();
    node.handles = 0;
    node.names = 1;
    if node.kind == .file {
        durability.settle(disk.world, &mut node.flushed, &mut node.pending, &mut node.pending_bytes, keeps);
        // A file that no write was left of, and whose flush a drive did not fake, reads as it did.
        if not (node.bytes.items == node.flushed.items) {
            node.bytes.clear();
            worlds.kept(node.bytes.append(node.flushed.items));
        }
        disk.used_bytes += node.bytes.items.count;
    }
    node.entries.clear();
    for entry in node.entries_flushed.items {
        // Moves flushed apart may leave a directory in two places, even within itself. The first stays, as after a check.
        if entry.node.kind == .directory and entry.node.restored == disk.power_losses {
            continue;
        }
        worlds.kept(node.entries.push(*entry));
        entry.node.parent = .some(node);
        disk.node_restore(entry.node, keeps);
    }
    node.entries_flushed.clear();
    worlds.kept(node.entries_flushed.append(node.entries.items));
};

// Handles.

/// Writing the file back failed. As on Linux its pages count as clean, so no later flush writes them, and what got there
/// is there.
const Disk.writeback_fail := fn(disk: *mut Disk, node: *mut Node) {
    let keeps := disk.keeps_draw("the bytes a failed flush wrote");
    durability.settle(disk.world, &mut node.flushed, &mut node.pending, &mut node.pending_bytes, keeps);
};

const Disk.handle_of := fn(disk: *mut Disk, opened: *file.File) -> Result(*mut Handle, s32) {
    let number := convert.checked(u64, opened.handle).or(0);
    if number < HANDLE_FIRST or number - HANDLE_FIRST >= disk.handles.items.count {
        return .error(code.BAD_DESCRIPTOR);
    }
    let handle := &mut disk.handles[number - HANDLE_FIRST];
    return if handle.is_open { .value(handle) } else { .error(code.BAD_DESCRIPTOR) };
};

const Disk.open := fn(
    disk: *mut Disk,
    path: String,
    options: file.OpenOptions,
    fault: ?faults.Fault,
) -> Result(s64, s32) {
    switch fault {
        case .some(.open_fails): { return .error(code.DENIED); };
        case .some(.interrupted): { return .error(code.INTERRUPTED); };
        case _: {};
    }
    let found := disk.find(path, not options.is_new)!;
    let node := if let .some(there) := found.node {
        if options.is_new {
            return .error(code.EXISTS);
        }
        let writes := options.access != .read;
        if writes and there.kind == .directory {
            return .error(code.IS_DIRECTORY);
        }
        let needed := switch options.access {
            case .read: { PERMISSIONS_READ };
            case .write: { PERMISSIONS_WRITE };
            case .read_write: { PERMISSIONS_READ | PERMISSIONS_WRITE };
        };
        if (there.permissions & needed) != needed {
            return .error(code.DENIED);
        }
        if options.truncates {
            disk.truncate(there, 0)!;
        }
        there
    } else {
        if not (options.creates or options.is_new) {
            return .error(code.NO_ENTRY);
        }
        if fault == .some(.no_space) {
            return .error(code.NO_SPACE);
        }
        let made := node_create(disk.world, .file, disk.permissions_of(options.permissions), .some(found.directory));
        disk.entry_add(found.directory, found.name, made);
        made
    };
    node.handles += 1;
    // The slot that a closed handle left is the lowest, and keeps the path it had, which is the same where a file is
    // opened and closed in a loop.
    let mut place := disk.handles.items.count;
    for index in 0 .. disk.handles.items.count {
        if not disk.handles[index].is_open {
            place = index;
            break;
        }
    }
    let is_known := place < disk.handles.items.count and disk.handles[place].path == path;
    let kept := if is_known { disk.handles[place].path } else { worlds.kept(path.copy(&mut disk.world.memory)) };
    let opened: Handle = .{ node, path = kept, options };
    if place < disk.handles.items.count {
        disk.handles[place] = opened;
    } else {
        worlds.kept(disk.handles.push(opened));
    }
    return convert.exact(s64, place + HANDLE_FIRST);
};

/// Whether the lock is the handle's now.
const Disk.lock_take := fn(disk: *mut Disk, opened: *file.File) -> Result(b8, s32) {
    let handle := disk.handle_of(opened)!;
    let own := convert.exact(u64, opened.handle);
    if handle.node.locked_by.or(own) != own {
        return false;
    }
    handle.node.locked_by = .some(own);
    return true;
};

const RangeLock.meets := fn(held: *RangeLock, start: u64, end: u64) -> b8 {
    return held.start < end and start < held.end;
};

/// Takes `start .. end` off what `handle` holds, cutting what reaches past it.
const Node.range_release := fn(node: *mut Node, handle: u64, start: u64, end: u64) {
    let mut index: u64 = 0;
    // Each round drops one entry or steps over it, and what a cut leaves meets the range no more.
    while index < node.ranges.items.count limit none {
        let held := node.ranges[index];
        if held.handle != handle or not held.meets(start, end) {
            index += 1;
            continue;
        }
        _ = node.ranges.remove_swap(index);
        if held.start < start {
            worlds.kept(node.ranges.push(.{ handle, start = held.start, end = start, sharing = held.sharing }));
        }
        if held.end > end {
            worlds.kept(node.ranges.push(.{ handle, start = end, end = held.end, sharing = held.sharing }));
        }
    }
};

const Disk.range_take := fn(
    disk: *mut Disk,
    opened: *file.File,
    range: file.ByteRange,
    sharing: file.Sharing,
) -> Result(b8, s32) {
    let handle := disk.handle_of(opened)!;
    let is_allowed := switch sharing {
        case .shared: { handle.options.access != .write };
        case .exclusive: { handle.options.access != .read };
    };
    if not is_allowed {
        return .error(code.BAD_DESCRIPTOR);
    }
    let own := convert.exact(u64, opened.handle);
    let end := math.add_saturate(range.start, range.count);
    for held in handle.node.ranges.items {
        let conflicts := held.sharing == .exclusive or sharing == .exclusive;
        if held.handle != own and conflicts and held.meets(range.start, end) {
            return false;
        }
    }
    handle.node.range_release(own, range.start, end);
    worlds.kept(handle.node.ranges.push(.{ handle = own, start = range.start, end, sharing }));
    return true;
};

/// The key of the threads that may wait for its locks, `.none` where nothing was open.
const Disk.close := fn(disk: *mut Disk, opened: *mut file.File, fault: ?faults.Fault) -> ?u64 {
    let .value(handle) := disk.handle_of(opened) else {
        let place := convert.checked(u64, opened.handle - convert.exact(s64, HANDLE_FIRST)).or(u64.maximum);
        if place >= disk.handles.items.count or not disk.handles[place].is_lost {
            disk.world.misused(
                f"{opened.path} is closed twice, and the second time shuts whatever has its number by then",
            );
        }
        opened.handle = -1;
        return .none;
    };
    if handle.path != opened.path {
        disk.world.misused(f"{opened.path} is closed a second time, which shut {handle.path}");
    }
    let node := handle.node;
    // One that was only read has nothing to lose, and what others wrote is theirs to flush.
    if fault == .some(.close_fails) and handle.options.access != .read {
        disk.writeback_fail(node);
    }
    disk.handle_shut(convert.exact(u64, opened.handle));
    opened.handle = -1;
    return .some(meta.address(node));
};

/// Takes a handle's locks and its hold on the file.
const Disk.handle_shut := fn(disk: *mut Disk, own: u64) {
    let handle := &mut disk.handles[own - HANDLE_FIRST];
    let node := handle.node;
    handle.is_open = false;
    if node.locked_by == .some(own) {
        node.locked_by = .none;
    }
    node.range_release(own, 0, u64.maximum);
    node.handles -= 1;
    disk.node_leave(node);
};

// Names.

const Node.information := fn(node: *Node) -> file.Information {
    return .{
        kind = node.kind,
        identity = .{ device = DEVICE, inode = node.number },
        size_bytes = node.bytes.items.count,
        permissions = node.permissions,
        is_owned = node.owner.user == PROGRAM_OWNER.user,
        owner = .some(node.owner),
        modified = node.modified,
        accessed = node.accessed,
        created = .some(node.created),
    };
};

/// The path of a node from the root, written once into a string of its own size.
const Disk.path_of := fn(disk: *mut Disk, node: *mut Node) -> String {
    let memory := &mut disk.world.memory;
    let mut total: u64 = 0;
    let mut at := node;
    while let .some(above) := at.parent limit none {
        if let .some(name) := above.name_of(at) {
            total += paths.SEPARATOR.count + name.count;
        }
        at = above;
    }
    if total == 0 {
        return paths.SEPARATOR;
    }
    let bytes := worlds.kept(memory.push_uninitialized(u8, total));
    let mut start := total;
    at = node;
    while let .some(above) := at.parent limit none {
        if let .some(name) := above.name_of(at) {
            start -= name.count;
            storage.copy(bytes[start .. start + name.count], name.bytes());
            start -= paths.SEPARATOR.count;
            storage.copy(bytes[start .. start + paths.SEPARATOR.count], paths.SEPARATOR.bytes());
        }
        at = above;
    }
    return text.from_utf8(bytes).or(paths.SEPARATOR);
};

/// The name that `directory` gives `child`.
const Node.name_of := fn(directory: *Node, child: *Node) -> ?String {
    for entry in directory.entries.items {
        if meta.same(entry.node, child) {
            return .some(entry.name);
        }
    }
    return .none;
};

const Disk.rename := fn(disk: *mut Disk, source: String, destination: String) -> Result(void, s32) {
    let (from, node) := disk.find_there(source, false)!;
    let to := disk.find(destination, false)!;
    if let .some(replaced) := to.node {
        if meta.same(replaced, node) {
            return .value(.{});
        }
        if replaced.kind == .directory and node.kind != .directory {
            return .error(code.IS_DIRECTORY);
        }
        if replaced.kind != .directory and node.kind == .directory {
            return .error(code.NOT_DIRECTORY);
        }
        if replaced.entries.items.count > 0 {
            return .error(code.NOT_EMPTY);
        }
    }
    let mut above: ?*mut Node = .some(to.directory);
    while let .some(directory) := above limit none {
        if meta.same(directory, node) {
            return .error(code.INVALID);
        }
        above = directory.parent;
    }
    // The moved one keeps its old name until it has the new, so its bytes are never free in between.
    if let .some(index) := to.directory.find(to.name) {
        let replaced := to.directory.entries.remove(index).node;
        replaced.names -= 1;
        disk.node_leave(replaced);
    }
    disk.entry_add(to.directory, to.name, node);
    disk.entry_remove(from.directory, from.name, true);
};

const Disk.entry_remove := fn(disk: *mut Disk, directory: *mut Node, name: String, is_joined: b8 = false) {
    let .some(index) := directory.find(name) else {
        return;
    };
    let removed := directory.entries.remove(index);
    worlds.kept(disk.name_changes.push(.{ directory, name = removed.name, node = .none, is_joined }));
    disk.name_lose(removed.node);
    directory.modified = disk.world.wall();
};

/// One name of `node` is gone, and with its last one those of all that is in it.
const Disk.name_lose := fn(disk: *mut Disk, node: *mut Node) {
    node.names -= 1;
    disk.node_leave(node);
    if node.names == 0 {
        for entry in node.entries.items {
            disk.name_lose(entry.node);
        }
    }
};

const Disk.remove := fn(disk: *mut Disk, path: String, is_tree: b8) -> Result(void, s32) {
    let (found, node) := disk.find_there(path, false)!;
    if meta.same(node, disk.root) or found.name == ".." or found.name == "." {
        return .error(code.BUSY);
    }
    if node.entries.items.count > 0 and not is_tree {
        return .error(code.NOT_EMPTY);
    }
    disk.entry_remove(found.directory, found.name);
};

const Disk.make := fn(
    disk: *mut Disk,
    path: String,
    kind: file.Kind,
    permissions: u16,
    target: String,
) -> Result(void, s32) {
    let found := disk.find(path, false)!;
    if found.node is .some(_) {
        return .error(code.EXISTS);
    }
    let made := node_create(disk.world, kind, disk.permissions_of(permissions), .some(found.directory));
    worlds.kept(made.bytes.append(target.bytes()));
    disk.entry_add(found.directory, found.name, made);
};

// What it shows.

/// A file, directory or link of the disk with its path.
pub const Shown := struct {
    path: String;
    node: *Node;
    /// Contents or names that a power loss would take.
    is_flushed: b8;
};

/// Everything on the disk, each directory before what is in it. The list stands in `memory`.
pub const Disk.walk := fn(disk: *Disk, memory: *mut arena.Arena) -> Result(Slice(*Shown), arena.OutOfMemory) {
    let mut shown: Shown[] = .create(memory);
    node_show(disk.root, "", &mut shown, memory)!;
    return shown.items;
};

const node_show := fn(
    node: *Node,
    path: String,
    shown: *mut Shown[],
    memory: *mut arena.Arena,
) -> Result(void, arena.OutOfMemory) {
    // Where a link points is kept with its name.
    let is_flushed := (node.kind == .link or node.bytes.items == node.flushed.items)
        and entries_equal(node.entries.items, node.entries_flushed.items);
    shown.push(.{ path = if path.count == 0 { paths.SEPARATOR } else { path }, node, is_flushed })!;
    for entry in node.entries.items {
        node_show(entry.node, arena.print(memory, f"{path}/{entry.name}")!, shown, memory)!;
    }
};

const entries_equal := fn(left: Slice(*Entry), right: Slice(*Entry)) -> b8 {
    if left.count != right.count {
        return false;
    }
    for entry in left {
        let mut is_there := false;
        for other in right {
            is_there = is_there or (entry.name == other.name and meta.same(entry.node, other.node));
        }
        if not is_there {
            return false;
        }
    }
    return true;
};

// The table.

pub const table_of := fn(disk: *mut Disk) -> file.Table {
    return .{
        open = disk_open,
        close = disk_close,
        read = disk_read,
        write = disk_write,
        read_at = disk_read_at,
        write_at = disk_write_at,
        seek = disk_seek,
        truncate = disk_truncate,
        lock = disk_lock,
        unlock = disk_unlock,
        range_lock = disk_range_lock,
        range_unlock = disk_range_unlock,
        flush = disk_flush,
        file_information = disk_file_information,
        file_permissions_set = disk_file_permissions_set,
        file_owner_set = disk_file_owner_set,
        information = disk_information,
        permissions_set = disk_permissions_set,
        modified_set = disk_modified_set,
        absolute = disk_absolute,
        rename = disk_rename,
        remove = disk_remove,
        remove_tree = disk_remove_tree,
        link_read = disk_link_read,
        link_create = disk_link_create,
        directory_create = disk_directory_create,
        directory_flush = disk_directory_flush,
        list = disk_list,
        state = .some(meta.any(disk)),
    };
};

const disk_of := fn(table: *mut file.Table) -> *mut Disk {
    return worlds.state_of(Disk, table.state);
};

/// The number an injected fault fails a call with, `.none` for one that only changes what the call does.
const fault_code := fn(fault: ?faults.Fault) -> ?s32 {
    return switch fault {
        case .some(.interrupted): { .some(code.INTERRUPTED) };
        case .some(.no_space): { .some(code.NO_SPACE) };
        case .some(.open_fails), .some(.rename_fails), .some(.remove_fails), .some(.change_fails): .some(code.DENIED);
        case .some(.truncate_fails), .some(.information_fails): { .some(code.INPUT_OUTPUT) };
        case .some(.directory_create_fails), .some(.list_fails): { .some(code.DENIED) };
        case _: { .none };
    };
};

/// One call: the fault first, then `body` in one piece unless the fault is all there is to it.
const Disk.call := fn(
    disk: *mut Disk,
    crossed: faults.Operation,
    path: String,
    operation: file.Operation,
    $body: fn(fault: ?faults.Fault) -> Result($T, s32),
) -> Result(T, file.Error) {
    let fault := disk.world.cross(crossed, path);
    // A flush looks at every fault itself, since it may have written something.
    if crossed != .file_flush and let .some(number) := fault_code(fault) {
        return answer(.error(number), path, operation);
    }
    return answer(disk.world.quietly(fn[fault]() body(fault)), path, operation);
};

const disk_open := fn(
    table: *mut file.Table,
    path: String,
    options: file.OpenOptions,
) -> Result(file.File, file.Error) {
    let disk := disk_of(table);
    // A full disk stops a new file and not the opening of an old one, so `open` itself looks at the fault.
    let fault := disk.world.cross(.file_open, path);
    let handle := answer(
        disk.world.quietly(fn[disk, path, options, fault]() disk.open(path, options, fault)),
        path,
        .open,
    )!;
    return .{ path, handle };
};

const disk_close := fn(table: *mut file.Table, opened: *mut file.File) -> Result(void, file.Error) {
    let disk := disk_of(table);
    let fault := disk.world.cross(.file_close, opened.path);
    // It is closed also where the close fails, as on Linux.
    if let .some(key) := disk.world.quietly(fn[disk, opened, fault]() disk.close(opened, fault)) {
        disk.world.schedule.wake(key, u32.maximum);
    }
    if fault == .some(.close_fails) {
        return answer(.error(code.INPUT_OUTPUT), opened.path, .close);
    }
};

const disk_read := fn(table: *mut file.Table, opened: *mut file.File, into: Slice(*mut u8)) -> Result(u64, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .file_read,
        opened.path,
        .read,
        fn[disk, opened, into](fault) {
            let handle := disk.handle_of(opened)!;
            let count := disk.read_at(handle, into, handle.position, fault)!;
            handle.position += count;
            return .value(count);
        },
    );
};

const disk_read_at := fn(
    table: *mut file.Table,
    opened: *mut file.File,
    into: Slice(*mut u8),
    offset: u64,
) -> Result(u64, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .file_read,
        opened.path,
        .read,
        fn[disk, opened, into, offset](fault) disk.read_at(disk.handle_of(opened)!, into, offset, fault),
    );
};

const disk_write := fn(table: *mut file.Table, opened: *mut file.File, bytes: Slice(*u8)) -> Result(u64, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .file_write,
        opened.path,
        .write,
        fn[disk, opened, bytes](fault) {
            let handle := disk.handle_of(opened)!;
            let count := disk.write_at(handle, bytes, handle.position, fault)!;
            handle.position = if handle.options.appends { handle.node.bytes.items.count } else { handle.position + count };
            return .value(count);
        },
    );
};

const disk_write_at := fn(
    table: *mut file.Table,
    opened: *mut file.File,
    bytes: Slice(*u8),
    offset: u64,
) -> Result(u64, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .file_write,
        opened.path,
        .write,
        fn[disk, opened, bytes, offset](fault) disk.write_at(disk.handle_of(opened)!, bytes, offset, fault),
    );
};

const disk_seek := fn(
    table: *mut file.Table,
    opened: *mut file.File,
    offset: s64,
    origin: file.Origin,
) -> Result(u64, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .file_seek,
        opened.path,
        .seek,
        fn[disk, opened, offset, origin](_) {
            let handle := disk.handle_of(opened)!;
            let base := switch origin {
                case .start: { 0 };
                case .current: { handle.position };
                case .end: { handle.node.bytes.items.count };
            };
            let .some(position) := convert.checked(u64, s128.(base) + offset) else {
                return .error(code.INVALID);
            };
            handle.position = position;
            return .value(position);
        },
    );
};

const disk_truncate := fn(table: *mut file.Table, opened: *mut file.File, size_bytes: u64) -> Result(void, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .file_truncate,
        opened.path,
        .truncate,
        fn[disk, opened, size_bytes](_) {
            let handle := disk.handle_of(opened)!;
            if handle.options.access == .read {
                return .error(code.INVALID);
            }
            return disk.truncate(handle.node, size_bytes);
        },
    );
};

/// Tries `take` until it answers true or once when the caller does not wait.
const Disk.lock_wait := fn(
    disk: *mut Disk,
    opened: *mut file.File,
    waits: b8,
    $take: fn() -> Result(b8, s32),
) -> Result(b8, file.Error) {
    let fault := disk.world.cross(.file_lock, opened.path);
    if fault == .some(.lock_busy) and not waits {
        return false;
    }
    if fault == .some(.interrupted) and waits {
        return answer(.error(code.INTERRUPTED), opened.path, .lock);
    }
    loop limit none {
        if answer(disk.world.quietly(take), opened.path, .lock)! {
            return true;
        }
        if not waits {
            return false;
        }
        let key := meta.address(answer(disk.handle_of(opened), opened.path, .lock)!.node);
        _ = disk.world.schedule.block(key, .none);
    }
};

const disk_lock := fn(table: *mut file.Table, opened: *mut file.File, waits: b8) -> Result(b8, file.Error) {
    let disk := disk_of(table);
    return disk.lock_wait(opened, waits, fn[disk, opened]() disk.lock_take(opened));
};

const disk_range_lock := fn(
    table: *mut file.Table,
    opened: *mut file.File,
    range: file.ByteRange,
    sharing: file.Sharing,
    waits: b8,
) -> Result(b8, file.Error) {
    let disk := disk_of(table);
    return disk.lock_wait(opened, waits, fn[disk, opened, range, sharing]() disk.range_take(opened, range, sharing));
};

/// Runs `release` on the open file and wakes who waits for a lock of it.
const Disk.lock_release := fn(
    disk: *mut Disk,
    opened: *mut file.File,
    $release: fn(handle: *mut Handle),
) -> Result(void, file.Error) {
    disk.world.schedule.step();
    let node := answer(
        disk.world.quietly(
            fn[disk, opened]() {
                let handle := disk.handle_of(opened)!;
                release(handle);
                return .value(handle.node);
            },
        ),
        opened.path,
        .lock,
    )!;
    disk.world.schedule.wake(meta.address(node), u32.maximum);
};

const disk_unlock := fn(table: *mut file.Table, opened: *mut file.File) -> Result(void, file.Error) {
    let own := opened.handle;
    return disk_of(table).lock_release(
        opened,
        fn[own](handle) {
            if handle.node.locked_by == .some(convert.exact(u64, own)) {
                handle.node.locked_by = .none;
            }
        },
    );
};

const disk_range_unlock := fn(
    table: *mut file.Table,
    opened: *mut file.File,
    range: file.ByteRange,
) -> Result(void, file.Error) {
    let own := opened.handle;
    return disk_of(table).lock_release(
        opened,
        fn[own, range](handle) {
            let end := math.add_saturate(range.start, range.count);
            handle.node.range_release(convert.exact(u64, own), range.start, end);
        },
    );
};

const disk_flush := fn(table: *mut file.Table, opened: *mut file.File) -> Result(void, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .file_flush,
        opened.path,
        .flush,
        fn[disk, opened](fault) {
            let node := disk.handle_of(opened)!.node;
            if fault == .some(.flush_fails) or fault == .some(.no_space) {
                disk.writeback_fail(node);
                return .error(if fault == .some(.no_space) { code.NO_SPACE } else { code.INPUT_OUTPUT });
            }
            if fault == .some(.interrupted) {
                return .error(code.INTERRUPTED);
            }
            node.flush();
            return .value(.{});
        },
    );
};

const disk_file_information := fn(
    table: *mut file.Table,
    opened: *mut file.File,
) -> Result(file.Information, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .file_information,
        opened.path,
        .information,
        fn[disk, opened](_) .value(disk.handle_of(opened)!.node.information()),
    );
};

const disk_information := fn(
    table: *mut file.Table,
    path: String,
    options: file.InformationOptions,
) -> Result(file.Information, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .file_information,
        path,
        .information,
        fn[disk, path, options](_) {
            let (_, node) := disk.find_there(path, options.follows_links)!;
            return .value(node.information());
        },
    );
};

const disk_file_permissions_set := fn(
    table: *mut file.Table,
    opened: *mut file.File,
    permissions: u16,
) -> Result(void, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .file_change,
        opened.path,
        .permissions_set,
        fn[disk, opened, permissions](_) {
            disk.permissions_change(disk.handle_of(opened)!.node, permissions);
            return .value(.{});
        },
    );
};

const disk_file_owner_set := fn(
    table: *mut file.Table,
    opened: *mut file.File,
    owner: file.Owner,
) -> Result(void, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .file_change,
        opened.path,
        .owner_set,
        fn[disk, opened, owner](_) {
            let node := disk.handle_of(opened)!.node;
            if owner.user != node.owner.user {
                return .error(code.NOT_PERMITTED);
            }
            node.owner = owner;
            return .value(.{});
        },
    );
};

const disk_permissions_set := fn(table: *mut file.Table, path: String, permissions: u16) -> Result(void, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .file_change,
        path,
        .permissions_set,
        fn[disk, path, permissions](_) {
            let (_, node) := disk.find_there(path, true)!;
            disk.permissions_change(node, permissions);
            return .value(.{});
        },
    );
};

const disk_modified_set := fn(
    table: *mut file.Table,
    path: String,
    modified: time.Instant,
) -> Result(void, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .file_change,
        path,
        .modified_set,
        fn[disk, path, modified](_) {
            let (_, node) := disk.find_there(path, true)!;
            node.modified = modified;
            return .value(.{});
        },
    );
};

/// A text the simulation keeps, copied to where the caller wants it.
const handed_out := fn(
    kept: String,
    memory: *mut arena.Arena,
    path: String,
    operation: file.Operation,
) -> Result(String, file.Error) {
    return switch kept.copy(memory) {
        case .value(copied): { .value(copied) };
        case .error(.out_of_memory): { answer(.error(code.NO_MEMORY), path, operation) };
    };
};

const disk_absolute := fn(
    table: *mut file.Table,
    path: String,
    memory: *mut arena.Arena,
) -> Result(String, file.Error) {
    let disk := disk_of(table);
    let whole := disk.call(
        .file_information,
        path,
        .absolute,
        fn[disk, path](_) {
            let (_, node) := disk.find_there(path, true)!;
            return .value(disk.path_of(node));
        },
    )!;
    return handed_out(whole, memory, path, .absolute);
};

const disk_rename := fn(table: *mut file.Table, source: String, destination: String) -> Result(void, file.Error) {
    let disk := disk_of(table);
    return disk.call(.file_rename, source, .rename, fn[disk, source, destination](_) disk.rename(source, destination));
};

const disk_remove := fn(table: *mut file.Table, path: String) -> Result(void, file.Error) {
    let disk := disk_of(table);
    return disk.call(.file_remove, path, .remove, fn[disk, path](_) disk.remove(path, false));
};

const disk_remove_tree := fn(table: *mut file.Table, path: String) -> Result(void, file.Error) {
    let disk := disk_of(table);
    return disk.call(.file_remove, path, .remove, fn[disk, path](_) disk.remove(path, true));
};

const disk_link_read := fn(
    table: *mut file.Table,
    path: String,
    memory: *mut arena.Arena,
) -> Result(String, file.Error) {
    let disk := disk_of(table);
    let target := disk.call(
        .file_link,
        path,
        .link_read,
        fn[disk, path](_) {
            let (_, node) := disk.find_there(path, false)!;
            if node.kind != .link {
                return .error(code.INVALID);
            }
            return .value(text.from_utf8(node.bytes.items).or(""));
        },
    )!;
    return handed_out(target, memory, path, .link_read);
};

const disk_link_create := fn(table: *mut file.Table, path: String, target: String) -> Result(void, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .file_link,
        path,
        .link_create,
        fn[disk, path, target](_) disk.make(path, .link, PERMISSIONS_LINK, target),
    );
};

const disk_directory_create := fn(table: *mut file.Table, path: String, permissions: u16) -> Result(void, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .directory_create,
        path,
        .directory_create,
        fn[disk, path, permissions](_) disk.make(path, .directory, permissions, ""),
    );
};

const disk_directory_flush := fn(table: *mut file.Table, path: String) -> Result(void, file.Error) {
    let disk := disk_of(table);
    return disk.call(
        .directory_flush,
        path,
        .flush,
        fn[disk, path](fault) {
            let (_, node) := disk.find_there(path, true)!;
            if fault == .some(.flush_fails) {
                return .error(code.INPUT_OUTPUT);
            }
            disk.names_flush(node);
            return .value(.{});
        },
    );
};

const disk_list := fn(
    table: *mut file.Table,
    path: String,
    memory: *mut arena.Arena,
) -> Result(Slice(*Slice(*u8)), file.Error) {
    let disk := disk_of(table);
    let entries := disk.call(
        .directory_list,
        path,
        .list,
        fn[disk, path](_) {
            let (_, node) := disk.find_there(path, true)!;
            if node.kind != .directory {
                return .error(code.NOT_DIRECTORY);
            }
            // A copy, since another thread may change the directory while the names are handed out. A real one gives
            // them in no order, so a program that relies on one is found.
            let copied := worlds.kept(disk.world.memory.copy(node.entries.items));
            disk.world.jitter.shuffle(copied);
            return .value(copied);
        },
    )!;
    let mut names := list.DynamicArray(Slice(*u8)).create(memory);
    if names.reserve(entries.count) is .error(_) {
        return answer(.error(code.NO_MEMORY), path, .list);
    }
    for entry in entries {
        let is_kept := if let .value(name) := memory.copy(entry.name.bytes()) { names.push(name) is .value(
            _,
        ) } else { false };
        if not is_kept {
            return answer(.error(code.NO_MEMORY), path, .list);
        }
    }
    return names.items;
};
